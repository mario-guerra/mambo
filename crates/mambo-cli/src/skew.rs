//! Version-skew guard (MAMBO-5-05, gap #76).
//!
//! Before any ingress submission whose request shape is versioned (`submit`,
//! `execute`, and the escalation-resolve resumes), the CLI reads the serving
//! endpoint's build identity — the `EndpointIdentity/identity` handler the
//! orchestration crate binds alongside the workflow services — and refuses,
//! fail-closed, when this CLI's wire-compat revision is NEWER than the
//! serving one. Equal revisions proceed regardless of SHA; an OLDER CLI
//! also proceeds (request types keep additive `#[serde(default)]` fields).
//! An unreachable identity handler refuses with its own distinct message:
//! the operator must know whether the guard could not run versus failed.

use std::time::Duration;

use orchestration::build_identity::{
    BuildIdentity, IDENTITY_HANDLER, IDENTITY_SERVICE, WIRE_COMPAT_REVISION,
};

use crate::CommandFailure;

/// Bounded identity read: the guard is a tiny local call and must never
/// stall a submission indefinitely.
const IDENTITY_TIMEOUT: Duration = Duration::from_secs(10);

/// The restart procedure every refusal names as the remedy.
pub(crate) const RESTART_PROCEDURE: &str =
    "the endpoint restart procedure in infra/compose/README.md";

/// This CLI's own build identity: the SHA injected by the CLI build script
/// and the wire-compat revision compiled in from the orchestration crate —
/// both resolved at this binary's build time.
#[must_use]
pub(crate) fn cli_identity() -> BuildIdentity {
    BuildIdentity {
        build_sha: option_env!("MAMBO_BUILD_GIT_SHA")
            .filter(|sha| !sha.trim().is_empty())
            .unwrap_or("unknown")
            .to_owned(),
        wire_compat_revision: WIRE_COMPAT_REVISION,
    }
}

/// Pure skew verdict. Refuses only when the CLI is wire-newer than the
/// serving build; the refusal names both revisions, both SHAs, and the
/// remedy.
pub(crate) fn evaluate(cli: &BuildIdentity, serving: &BuildIdentity) -> Result<(), String> {
    if cli.wire_compat_revision > serving.wire_compat_revision {
        return Err(format!(
            "version skew: this CLI's wire-compat revision {} (build {}) is newer than the \
             serving endpoint's revision {} (build {}); the endpoint would refuse or \
             misinterpret the submission. Run {RESTART_PROCEDURE}, then retry",
            cli.wire_compat_revision,
            cli.build_sha,
            serving.wire_compat_revision,
            serving.build_sha,
        ));
    }
    Ok(())
}

/// Reads the serving endpoint's build identity through the Restate ingress
/// (`POST {ingress}/EndpointIdentity/identity`). Every failure mode —
/// transport error, non-success status (a pre-identity serving build
/// returns 404), or an unparseable body — is returned as a plain string
/// for the caller's distinct guard-could-not-run refusal.
pub(crate) async fn fetch_serving_identity(ingress_url: &str) -> Result<BuildIdentity, String> {
    let url = format!(
        "{}/{IDENTITY_SERVICE}/{IDENTITY_HANDLER}",
        ingress_url.trim_end_matches('/')
    );
    let client = reqwest::Client::builder()
        .timeout(IDENTITY_TIMEOUT)
        .build()
        .map_err(|error| format!("cannot build HTTP client: {error}"))?;
    let response = client
        .post(&url)
        .send()
        .await
        .map_err(|error| format!("identity request failed: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "identity handler returned HTTP {status}; the serving build likely predates the \
             identity handler"
        ));
    }
    let body = response
        .text()
        .await
        .map_err(|error| format!("identity response unreadable: {error}"))?;
    serde_json::from_str::<BuildIdentity>(&body)
        .map_err(|error| format!("identity response is not a build identity: {error}"))
}

/// The submit preflight: fail-closed on skew AND on an unverifiable
/// serving identity, each with its own distinct, legible message.
pub(crate) async fn preflight(ingress_url: &str) -> Result<(), CommandFailure> {
    let serving = match fetch_serving_identity(ingress_url).await {
        Ok(serving) => serving,
        Err(detail) => {
            return Err(CommandFailure::new(format!(
                "version-skew guard could not run: {detail}; refusing to submit because the \
                 serving build cannot be verified. Run {RESTART_PROCEDURE} (it registers the \
                 identity handler) and retry"
            )));
        }
    };
    evaluate(&cli_identity(), &serving).map_err(CommandFailure::new)
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    use super::*;

    fn identity(revision: u32, sha: &str) -> BuildIdentity {
        BuildIdentity {
            build_sha: sha.to_owned(),
            wire_compat_revision: revision,
        }
    }

    /// One-shot HTTP stub returning a canned status and body; records the
    /// request head for assertion.
    fn one_shot_server(status: u16, body: String) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buffer = [0_u8; 4096];
            let read = stream.read(&mut buffer).expect("read");
            let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
            let response = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n\
                 content-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).expect("write");
            request
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    fn a_newer_cli_refuses_naming_both_builds_and_the_remedy() {
        let error = evaluate(&identity(3, "cli-sha"), &identity(2, "serving-sha")).unwrap_err();
        assert!(error.contains("revision 3"), "{error}");
        assert!(error.contains("revision 2"), "{error}");
        assert!(error.contains("cli-sha"), "{error}");
        assert!(error.contains("serving-sha"), "{error}");
        assert!(error.contains("infra/compose/README.md"), "{error}");
    }

    #[test]
    fn equal_revisions_proceed_regardless_of_sha() {
        assert_eq!(evaluate(&identity(2, "aaa"), &identity(2, "bbb")), Ok(()));
    }

    #[test]
    fn an_older_cli_proceeds() {
        assert_eq!(evaluate(&identity(1, "old"), &identity(2, "new")), Ok(()));
    }

    #[test]
    fn preflight_passes_against_an_equal_serving_build() {
        let serving = identity(WIRE_COMPAT_REVISION, "deadbeef");
        let (url, handle) = one_shot_server(200, serde_json::to_string(&serving).expect("encode"));
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(preflight(&url)).expect("equal proceeds");
        let request = handle.join().expect("server");
        assert!(
            request.starts_with("POST /EndpointIdentity/identity HTTP/1.1"),
            "{request}"
        );
    }

    #[test]
    fn preflight_refuses_a_wire_older_serving_build_as_skew() {
        // A serving build whose revision predates this CLI's: the skew
        // refusal, not the guard-could-not-run refusal.
        let serving = identity(WIRE_COMPAT_REVISION - 1, "stale-sha");
        let (url, _handle) = one_shot_server(200, serde_json::to_string(&serving).expect("encode"));
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let failure = runtime.block_on(preflight(&url)).unwrap_err();
        assert!(
            failure.message.contains("version skew"),
            "{}",
            failure.message
        );
        assert!(failure.message.contains("stale-sha"), "{}", failure.message);
        assert!(
            !failure.message.contains("could not run"),
            "skew must be reported as skew, not as a guard failure: {}",
            failure.message
        );
    }

    #[test]
    fn an_http_error_from_the_identity_handler_is_a_distinct_guard_refusal() {
        // A pre-identity serving build: Restate answers 404 for the
        // unknown service.
        let (url, _handle) = one_shot_server(404, "{\"message\":\"service not found\"}".to_owned());
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let failure = runtime.block_on(preflight(&url)).unwrap_err();
        assert!(
            failure.message.contains("version-skew guard could not run"),
            "{}",
            failure.message
        );
        assert!(failure.message.contains("404"), "{}", failure.message);
        assert!(
            failure.message.contains("infra/compose/README.md"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn an_unreachable_identity_handler_is_a_distinct_guard_refusal() {
        // Nothing listens on this port (bound then dropped).
        let url = {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            format!("http://{}", listener.local_addr().expect("addr"))
        };
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let failure = runtime.block_on(preflight(&url)).unwrap_err();
        assert!(
            failure.message.contains("version-skew guard could not run"),
            "{}",
            failure.message
        );
        assert!(
            !failure.message.contains("version skew:"),
            "guard-could-not-run must be distinct from the skew refusal: {}",
            failure.message
        );
    }

    #[test]
    fn a_garbage_identity_body_is_a_distinct_guard_refusal() {
        let (url, _handle) = one_shot_server(200, "not json".to_owned());
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let failure = runtime.block_on(preflight(&url)).unwrap_err();
        assert!(
            failure.message.contains("version-skew guard could not run"),
            "{}",
            failure.message
        );
    }

    #[test]
    fn the_cli_identity_embeds_the_orchestration_wire_revision() {
        let identity = cli_identity();
        assert_eq!(identity.wire_compat_revision, WIRE_COMPAT_REVISION);
        assert!(!identity.build_sha.is_empty());
    }
}
