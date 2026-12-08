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
//! - [`verification_profiles`] — the `verification-profiles.v1` registry
//!   feeding the deterministic verify stage (MAMBO-3-49, ADR-0013).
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
pub mod verification_profiles;
pub mod wiring;

use uuid::Uuid;

/// MAMBO-6-04: the budget-stop checkpoint grammar (note format + parse)
/// shared between the stage runner (which writes checkpoint notes into
/// stage-failure details) and the re-arming CLI (which parses them back
/// out of escalation defects).
pub use stage_runner::checkpoint;

/// MAMBO-6-04: free-form retry measure carrying the dead take's
/// budget-stop checkpoint commit a budget re-arm retry resumes over, as
/// `execution.budget_rearm.checkpoint=<40-hex sha>`.
pub const RETRY_MEASURE_CHECKPOINT: &str = "execution.budget_rearm.checkpoint";

/// MAMBO-6-04: free-form retry measure naming the source-repository branch
/// bearing the checkpoint commit (informational; resume fetches by sha).
pub const RETRY_MEASURE_CHECKPOINT_BRANCH: &str = "execution.budget_rearm.checkpoint_branch";

/// MAMBO-3-52 (gap #104): free-form retry measure carrying one
/// review-findings artifact digest sealed by the rejected take this re-arm
/// supersedes, as `execution.rearm.prior_take_finding=<sha256:64-hex>`.
/// Repeated once per forwarded artifact, in the rejected take's stage
/// order. The engine binds the measures into every terminal envelope of
/// the new take, so the forwarded digests stay recoverable from evidence.
pub const RETRY_MEASURE_PRIOR_TAKE_FINDING: &str = "execution.rearm.prior_take_finding";

/// The rejected take's review-findings artifact digests a re-arm dispatch
/// forwards into the retried code stage, parsed from the request's
/// free-form retry measures in order. Fail-open per entry: a malformed
/// digest is skipped (the forwarding is advisory — never a dispatch
/// failure), and no well-formed entries means nothing is forwarded.
#[must_use]
pub fn rearm_prior_take_findings(retry_measures: &[String]) -> Vec<String> {
    retry_measures
        .iter()
        .filter_map(|measure| measure.strip_prefix(RETRY_MEASURE_PRIOR_TAKE_FINDING))
        .filter_map(|rest| rest.strip_prefix('='))
        .filter(|digest| is_sha256_digest(digest))
        .map(str::to_owned)
        .collect()
}

/// The checkpoint commit a budget re-arm dispatch asks the retried code
/// stage to resume over, parsed from the request's free-form retry
/// measures. Fail-closed: anything but exactly one well-formed
/// `execution.budget_rearm.checkpoint=<40-hex>` entry yields `None` (and
/// the retry rebuilds from the fresh base — never a dispatch failure).
#[must_use]
pub fn rearm_resume_checkpoint(retry_measures: &[String]) -> Option<String> {
    let mut values = retry_measures
        .iter()
        .filter_map(|measure| measure.strip_prefix(RETRY_MEASURE_CHECKPOINT))
        .filter_map(|rest| rest.strip_prefix('='));
    let sha = values.next()?;
    if values.next().is_some() {
        return None;
    }
    (sha.len() == 40 && sha.bytes().all(|byte| byte.is_ascii_hexdigit())).then(|| sha.to_owned())
}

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
    /// Re-arm facts carried as free-form outcome measures (gap #93 budget
    /// raise facts; gap #104 forwarded prior-take findings). The engine
    /// binds them into every terminal envelope it writes, alongside
    /// `execution.retry_of`, using the existing free-form measure grammar
    /// — no schema change. Empty on every non-retry dispatch.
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

#[cfg(test)]
mod checkpoint_measure_tests {
    use super::*;

    const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn rearm_resume_checkpoint_parses_exactly_one_wellformed_measure() {
        let measures = vec![
            "execution.budget_rearm.stage=code".to_owned(),
            format!("{RETRY_MEASURE_CHECKPOINT}={SHA}"),
            format!("{RETRY_MEASURE_CHECKPOINT_BRANCH}=checkpoint/abc"),
        ];
        assert_eq!(rearm_resume_checkpoint(&measures), Some(SHA.to_owned()));
    }

    #[test]
    fn rearm_resume_checkpoint_fails_closed_on_malformed_or_ambiguous_input() {
        // Absent, short sha, non-hex, duplicated, and branch-only inputs
        // all resolve to a fresh-base retry — never a dispatch failure.
        let cases: Vec<Vec<String>> = vec![
            vec![],
            vec![format!("{RETRY_MEASURE_CHECKPOINT}=deadbeef")],
            vec![format!("{RETRY_MEASURE_CHECKPOINT}={}", "z".repeat(40))],
            vec![
                format!("{RETRY_MEASURE_CHECKPOINT}={SHA}"),
                format!("{RETRY_MEASURE_CHECKPOINT}={SHA}"),
            ],
            vec![format!("{RETRY_MEASURE_CHECKPOINT_BRANCH}=checkpoint/abc")],
            vec![RETRY_MEASURE_CHECKPOINT.to_owned()],
        ];
        for measures in cases {
            assert_eq!(rearm_resume_checkpoint(&measures), None, "{measures:?}");
        }
    }
}

#[cfg(test)]
mod prior_take_finding_measure_tests {
    use super::*;

    const DIGEST_A: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DIGEST_B: &str =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// MAMBO-3-52: well-formed finding measures parse back out in order,
    /// ignoring unrelated measures interleaved among them.
    #[test]
    fn rearm_prior_take_findings_preserves_measure_order() {
        let measures = vec![
            format!("{RETRY_MEASURE_PRIOR_TAKE_FINDING}={DIGEST_A}"),
            "execution.retry_of=01900000-0000-7000-8000-00000000dead".to_owned(),
            format!("{RETRY_MEASURE_PRIOR_TAKE_FINDING}={DIGEST_B}"),
        ];
        assert_eq!(
            rearm_prior_take_findings(&measures),
            vec![DIGEST_A.to_owned(), DIGEST_B.to_owned()]
        );
    }

    /// MAMBO-3-52: malformed entries are skipped — the forwarding is
    /// advisory, so a bad digest never becomes a dispatch failure.
    #[test]
    fn rearm_prior_take_findings_skips_malformed_entries() {
        let measures = vec![
            format!("{RETRY_MEASURE_PRIOR_TAKE_FINDING}=deadbeef"),
            format!("{RETRY_MEASURE_PRIOR_TAKE_FINDING}={}", "Z".repeat(71)),
            RETRY_MEASURE_PRIOR_TAKE_FINDING.to_owned(),
            format!("{RETRY_MEASURE_PRIOR_TAKE_FINDING}={DIGEST_B}"),
        ];
        assert_eq!(
            rearm_prior_take_findings(&measures),
            vec![DIGEST_B.to_owned()]
        );
        assert!(rearm_prior_take_findings(&[]).is_empty());
    }
}
