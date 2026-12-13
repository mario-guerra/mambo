//! Endpoint build identity (MAMBO-5-05, gap #76).
//!
//! The gap-#76 incident was a registered endpoint whose serving build
//! predated the CLI's wire format: the resume submission was accepted by
//! ingress and failed terminally inside Restate with zero operator-visible
//! signal. This module makes the serving build interrogable instead of
//! inferred: the endpoint process serves its compile-time git SHA and its
//! wire-compat revision through a read-only Restate service handler bound
//! alongside the workflow services in [`crate::serve`].

#[cfg(feature = "restate-endpoint")]
use restate_sdk::prelude::*;
use serde::{Deserialize, Serialize};

/// The monotone wire-compatibility revision of every ingress-submitted
/// request shape this crate defines.
///
/// BUMP DISCIPLINE (MAMBO-5-05): this integer MUST be incremented in the
/// same commit as ANY change to the shape of an ingress-submitted request
/// type — e.g. [`crate::execution::resume::ExecutionResumeRequest`],
/// [`crate::execution::ExecutionRequest`],
/// [`crate::plan_resume::PlanResumeRequest`], or the planning/program
/// request envelopes submitted through intake. The CLI compiled from the
/// same commit embeds the same value; the submit preflight refuses
/// fail-closed when the CLI's revision is NEWER than the serving one.
/// Additive `#[serde(default)]` fields still require a bump: an older
/// serving build would silently drop the new field's semantics (gap #73)
/// or refuse it under `deny_unknown_fields` (gap #76).
pub const WIRE_COMPAT_REVISION: u32 = 2;

/// The git SHA this crate was compiled from, injected by the build script
/// at compile time. `unknown` when the build ran outside a git checkout
/// and no explicit `MAMBO_BUILD_GIT_SHA` build value was provided.
pub const BUILD_GIT_SHA: &str = match option_env!("MAMBO_BUILD_GIT_SHA") {
    Some(sha) => sha,
    None => "unknown",
};

/// The registered Restate service name of the identity handler.
pub const IDENTITY_SERVICE: &str = "EndpointIdentity";
/// The identity handler name (`POST {ingress}/EndpointIdentity/identity`).
pub const IDENTITY_HANDLER: &str = "identity";

/// The endpoint build identity served by the identity handler and embedded
/// by the CLI at its own build time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildIdentity {
    /// Compile-time git SHA of the build (`unknown` outside a checkout).
    pub build_sha: String,
    /// The [`WIRE_COMPAT_REVISION`] compiled into the build.
    pub wire_compat_revision: u32,
}

/// This build's identity: both values resolve at compile time — the SHA
/// via the build-script `rustc-env` injection and the revision via the
/// [`WIRE_COMPAT_REVISION`] constant. Nothing here consults the runtime
/// environment or shells out to git.
#[must_use]
pub fn build_identity() -> BuildIdentity {
    BuildIdentity {
        build_sha: BUILD_GIT_SHA.to_owned(),
        wire_compat_revision: WIRE_COMPAT_REVISION,
    }
}

/// Read-only identity service: one handler, no state, no side effects.
/// Bound in [`crate::serve`] so every serving build — container or host
/// process — answers for itself.
#[cfg(feature = "restate-endpoint")]
pub(crate) struct EndpointIdentity;

#[cfg(feature = "restate-endpoint")]
#[service(name = "EndpointIdentity")]
impl EndpointIdentity {
    #[handler(name = "identity")]
    async fn identity(&self, _ctx: Context<'_>) -> HandlerResult<Json<BuildIdentity>> {
        Ok(Json(build_identity()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The handler body is exactly [`build_identity`]; this proves its
    /// values are the compile-time constants — `option_env!` resolves
    /// during compilation (build-script injection), never at runtime, and
    /// the revision is a `const`. A runtime-guessed value could not match
    /// both constants while also satisfying the SHA shape check below.
    #[test]
    fn identity_values_come_from_build_time_injection() {
        let identity = build_identity();
        assert_eq!(
            identity.build_sha,
            option_env!("MAMBO_BUILD_GIT_SHA").unwrap_or("unknown"),
            "the served SHA must be the build-script-injected compile-time value"
        );
        assert_eq!(identity.build_sha, BUILD_GIT_SHA);
        assert!(
            identity.build_sha == "unknown"
                || (identity.build_sha.len() == 40
                    && identity.build_sha.chars().all(|c| c.is_ascii_hexdigit())),
            "an injected SHA is a full 40-hex git object id, got {}",
            identity.build_sha
        );
        assert_eq!(identity.wire_compat_revision, WIRE_COMPAT_REVISION);
    }

    /// The wire shape the CLI preflight parses: exactly two fields under
    /// stable names.
    #[test]
    fn identity_wire_shape_is_stable() {
        let serialized = serde_json::to_value(build_identity()).expect("serializable");
        let object = serialized.as_object().expect("object");
        assert_eq!(object.len(), 2);
        assert!(object.contains_key("build_sha"));
        assert!(object.contains_key("wire_compat_revision"));
        let back: BuildIdentity = serde_json::from_value(serialized).expect("round trip");
        assert_eq!(back, build_identity());
    }

    /// The revision is monotone: it may only ever grow. This pins today's
    /// floor so an accidental reset to zero fails loudly.
    #[test]
    fn wire_compat_revision_is_at_least_one() {
        assert_eq!(
            build_identity().wire_compat_revision.max(1),
            WIRE_COMPAT_REVISION
        );
    }
}
