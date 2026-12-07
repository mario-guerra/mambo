//! End-to-end tests for the `mambo plan` SALSA-3-11 lint-refusal path:
//! real binary, real exit codes, real streams, against a single-request
//! mock intake. A structured `ticket_lint` refusal renders every
//! violation in the canonical `mambo ticket lint` line format and exits
//! nonzero; any other refusal body keeps the pre-existing opaque
//! rendering.

use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Output},
    thread,
};

/// Spawns a mock intake that accepts exactly one HTTP/1.1 request and
/// answers it with `status_line` + the JSON `body`, then returns the
/// request's first line for sanity checks.
fn mock_intake(
    status_line: &'static str,
    body: &'static str,
) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock intake");
    let url = format!("http://{}", listener.local_addr().expect("mock address"));
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept submission");
        let mut buffer = Vec::new();
        let mut chunk = [0_u8; 4096];
        let (request_line, content_length) = loop {
            let read = stream.read(&mut chunk).expect("read request");
            assert!(read > 0, "client closed before headers");
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&buffer[..end]).into_owned();
                let request_line = headers.lines().next().unwrap_or_default().to_owned();
                let content_length: usize = headers
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse().expect("content length"))
                    })
                    .unwrap_or(0);
                buffer.drain(..end + 4);
                break (request_line, content_length);
            }
        };
        while buffer.len() < content_length {
            let read = stream.read(&mut chunk).expect("read body");
            assert!(read > 0, "client closed mid-body");
            buffer.extend_from_slice(&chunk[..read]);
        }
        let response = format!(
            "{status_line}\r\ncontent-type: application/json\r\n\
             content-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(response.as_bytes())
            .expect("write response");
        request_line
    });
    (url, handle)
}

/// A one-shot stub ingress whose `EndpointIdentity/identity` handler
/// answers with a revision equal to this test binary's compiled-in
/// wire-compat revision, so the MAMBO-5-05 skew guard passes and the plan
/// submission proceeds to the mock intake under test.
fn mock_identity_ingress() -> (String, thread::JoinHandle<String>) {
    let body: &'static str = Box::leak(
        format!(
            r#"{{"build_sha":"stub","wire_compat_revision":{}}}"#,
            orchestration::build_identity::WIRE_COMPAT_REVISION
        )
        .into_boxed_str(),
    );
    mock_intake("HTTP/1.1 200 OK", body)
}

/// A git repository containing one committed ticket file; returns the
/// ticket's absolute path.
fn ticket_in_repository(test: &str) -> PathBuf {
    ticket_with_content(test, "# SALSA-9-99 — Test ticket\n\nBody.\n")
}

/// [`ticket_in_repository`] with caller-chosen ticket content.
fn ticket_with_content(test: &str, content: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("docs/tickets")).expect("create fixture repo");
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Plan Test"]);
    git(&["config", "user.email", "plan-test@example.invalid"]);
    let ticket = dir.join("docs/tickets/SALSA-9-99-test.md");
    fs::write(&ticket, content).expect("write ticket");
    git(&["add", "."]);
    git(&["commit", "-qm", "fixture"]);
    ticket
}

fn run_plan(ticket: &Path, intake_url: &str) -> Output {
    // The skew guard (MAMBO-5-05) runs before the intake submission; a
    // revision-equal stub identity lets it proceed.
    let (ingress_url, identity_handle) = mock_identity_ingress();
    let output = Command::new(env!("CARGO_BIN_EXE_mambo"))
        .arg("plan")
        .arg(ticket)
        .args(["--budget-usd", "1.0", "--no-watch"])
        .env("MAMBO_INTAKE_URL", intake_url)
        .env("MAMBO_RESTATE_INGRESS_URL", &ingress_url)
        .env("MAMBO_OPERATOR_PRINCIPAL", "operator")
        .env("MAMBO_OPERATOR_TOKEN", "secret")
        // MAMBO-6-07: deterministic advisory recording path — without a
        // writer database the CLI warns and still succeeds.
        .env_remove("FACTORY_WRITER_DATABASE_URL")
        .output()
        .expect("run mambo plan");
    let identity_request = identity_handle.join().expect("identity stub thread");
    assert!(
        identity_request.starts_with("POST /EndpointIdentity/identity "),
        "{identity_request}"
    );
    output
}

#[test]
fn lint_refusal_renders_every_violation_canonically_and_exits_nonzero() {
    let refusal = r#"{"kind":"ticket_lint","violations":[
        {"path":"docs/tickets/SALSA-9-99-test.md","line":3,"column":1,
         "rule":"TKT002","message":"missing metadata line","remedy":"add it"},
        {"path":"docs/tickets/SALSA-9-99-test.md","line":9,"column":1,
         "rule":"TKT009","message":"empty section","remedy":"fill it"}]}"#;
    let (url, handle) = mock_intake("HTTP/1.1 422 Unprocessable Entity", refusal);
    let ticket = ticket_in_repository("lint-refusal");
    let output = run_plan(&ticket, &url);

    let request_line = handle.join().expect("mock intake thread");
    assert!(
        request_line.starts_with("POST /requests "),
        "{request_line}"
    );
    assert!(!output.status.success(), "refusal must exit nonzero");
    assert!(output.stdout.is_empty(), "diagnostics go to stderr");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "plan refused: the ticket failed the normative template lint",
            "docs/tickets/SALSA-9-99-test.md:3:1: TKT002: missing metadata line (fix: add it)",
            "docs/tickets/SALSA-9-99-test.md:9:1: TKT009: empty section (fix: fill it)",
        ],
        "canonical `mambo ticket lint` line format, complete and in order"
    );
}

#[test]
fn non_lint_422_bodies_keep_the_opaque_rendering() {
    let (url, handle) = mock_intake(
        "HTTP/1.1 422 Unprocessable Entity",
        r#"{"errors":[{"pointer":"/id","message":"not a UUIDv7"}]}"#,
    );
    let ticket = ticket_in_repository("opaque-refusal");
    let output = run_plan(&ticket, &url);

    handle.join().expect("mock intake thread");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.starts_with("plan failed: intake returned HTTP 422"),
        "pre-existing opaque rendering preserved: {stderr}"
    );
    assert!(!stderr.contains("normative template lint"), "{stderr}");
}

/// MAMBO-6-07: a successful submission prints the advisory ticket-shape
/// recommendation and its fired signals directly after the admission
/// facts, and an unavailable measures database only warns — the
/// submission still exits 0 (the advisory never blocks, delays, or
/// re-routes admission).
#[test]
fn successful_submission_prints_the_advisory_shape_after_the_admission_facts() {
    let (url, handle) = mock_intake(
        "HTTP/1.1 202 Accepted",
        r#"{"invocation_id":"inv-0607","risk_tier":"T0"}"#,
    );
    let ticket = ticket_with_content(
        "shape-advisory",
        "# SALSA-9-99 — Test ticket\n\nBuild everything under `products/widget/` from \
         nothing.\n",
    );
    let output = run_plan(&ticket, &url);

    let request_line = handle.join().expect("mock intake thread");
    assert!(
        request_line.starts_with("POST /requests "),
        "{request_line}"
    );
    assert!(
        output.status.success(),
        "the advisory never fails a submission: {output:?}"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        5,
        "admission facts then the advisory: {stdout}"
    );
    assert!(lines[0].starts_with("request id:    "), "{stdout}");
    assert_eq!(lines[1], "invocation id: inv-0607");
    assert_eq!(lines[2], "risk tier:     T0");
    assert_eq!(
        lines[3],
        "ticket shape:  program-fleet (advisory: the operator decides; admission was not \
         affected)"
    );
    assert!(
        lines[4].starts_with("  shape signal: greenfield-product:products/widget — "),
        "{stdout}"
    );
    // Recording is observability, not admission: without a writer
    // database URL the CLI warns on stderr and the exit code stays 0.
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("warning: ticket-shape measures not recorded"),
        "{stderr}"
    );
}
