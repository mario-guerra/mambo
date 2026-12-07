//! Execution workflow (SALSA-2-11): durable `code → review → fix → test`
//! composition over the merged stage runner, with digest-after-verify.
//!
//! Submodules, in pipeline order:
//! - [`admission`] — approved-ticket admission gate (E-SALSA-2-11-03):
//!   blessed consumption of the approved plan, planning-evidence
//!   convergence + digest binding, N7a decomposition member selection,
//!   deterministic test-command resolution, sole-target binding.
//! - [`tickets`] — the N7a decomposition grammar (fail-closed parser) and
//!   the SALSA-3-24 fail-closed member gate grammar.
//! - [`closure`] — the pure plan-closure sequencer (SALSA-3-24 T1).
//! - [`test_commands`] — the `test-commands.v2` registry (E-04, SALSA-3-43).
//! - [`transformer`] — deterministic test-FAIL → review-findings bridge
//!   (E-06).
//! - [`persistence`] — durable execution-operation state and immutable
//!   idempotency claims (E-05).
//! - [`machine`] — the pure stage-routing state machine plus the evidence
//!   assembly that the Restate workflow drives.
//! - [`engine`] — the port-driven run loop composing all of the above
//!   (crash-safe dispatch boundaries, claims, terminal evidence).

pub mod admission;
pub mod closure;
pub mod dispatch;
pub mod engine;
pub mod harness;
pub mod lineage;
pub mod machine;
pub mod persistence;
pub mod resume;
pub mod test_commands;
pub mod tickets;
pub mod transcripts;
pub mod transformer;
pub mod wiring;

use uuid::Uuid;

/// The durable execution request (E-SALSA-2-11-03). Everything admission
/// needs is carried explicitly; no field is ever inferred from mutable
/// state. `request_id` is the execution workflow's own identity (the
/// Restate workflow key), minted by the dispatching caller as UUIDv7 and
/// stable across replays.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionRequest {
    /// Execution request id — the durable workflow identity.
    pub request_id: Uuid,
    /// The planning request whose approved plan this execution consumes.
    pub planning_request_id: Uuid,
    /// The approval row id covering the plan artifact.
    pub approval_id: String,
    /// Caller-asserted digest of the approved plan artifact. Verified by
    /// the blessed consumption path; never trusted bare.
    pub asserted_plan_digest: String,
    /// Digest of the decomposition artifact (the ticket-set markdown).
    /// Must appear in the planning terminal evidence.
    pub decomposition_digest: String,
    /// Zero-based index selecting one member ticket of the decomposition.
    pub ticket_index: u32,
    /// Parent ticket id (e.g. `SALSA-2`) used by the N7a grammar. The
    /// decomposition preamble is the authority: a mismatch fails closed.
    pub parent_ticket_id: String,
    /// Execution targets as `repository@pinned-ref`. Exactly one entry is
    /// admitted (FR1.8); its repository key selects the test command.
    pub target_refs: Vec<String>,
    /// Retry lineage (gaps #62/#77/#93): the dead execution request this
    /// dispatch supersedes, set only by `execute --retry` after an
    /// accountable REJECT disposition of an environment-, quality-, or
    /// budget-class escalation. Recorded in terminal evidence as the
    /// free-form outcome measure `execution.retry_of=<dead-request-id>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<Uuid>,
    /// Budget-class re-arm raise facts (gap #93): free-form outcome
    /// measures the re-arming caller verified at disposition time (old
    /// ceiling, spend at death, new ceiling). The engine binds them into
    /// every terminal envelope it writes, alongside `execution.retry_of`,
    /// using the existing free-form measure grammar — no schema change.
    /// Empty on every non-budget dispatch.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub retry_measures: Vec<String>,
}

impl ExecutionRequest {
    /// The consumer key for the blessed plan consumption — fully
    /// deterministic from durable request fields (E-SALSA-2-11-03), so a
    /// replay reproduces the identical key and the approval CAS replays
    /// instead of double-consuming.
    #[must_use]
    pub fn consumer_key(&self) -> String {
        format!(
            "execution:{}:{}:{}:{}",
            self.request_id, self.planning_request_id, self.ticket_index, self.asserted_plan_digest
        )
    }
}

/// `sha256:` + 64 lowercase hex — the canonical CAS digest shape.
#[must_use]
pub fn is_sha256_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}
