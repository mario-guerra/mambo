//! Approved-ticket admission gate (SALSA-2-11, E-SALSA-2-11-03; FR1).
//!
//! Admission is the ONLY path into stage dispatch. It fails closed on every
//! check, in order:
//! 1. Request-shape validation (UUIDv7 identities, canonical digests).
//! 2. Sole-target binding (FR1.8): exactly one `repository@pinned-ref`,
//!    split on the FINAL `@`, 40-hex pinned ref.
//! 3. Blessed consumption of the approved plan via
//!    [`crate::consumption::consume_verified`] with the deterministic
//!    consumer key — proving approval → plan bytes.
//! 4. Planning-lineage validation: the planning request's terminal evidence
//!    must exist, be converged, and bind BOTH the asserted plan digest and
//!    the decomposition digest among its stage artifact digests. The caller
//!    never vouches for lineage; evidence does.
//! 5. Verified CAS read of the decomposition and N7a member selection by
//!    `ticket_index` — the member's digest is derived from decomposition
//!    content, never accepted from the caller.
//! 6. Deterministic test-command resolution for the sole validated
//!    repository key (E-SALSA-2-11-04), and deterministic
//!    verification-profile resolution for the same key (MAMBO-3-49).
//!
//! The admitted bundle (ticket bytes, test-command bytes, verify-command
//! bytes) is CAS-persisted
//! so later stages consume digests, not ambient state, and the binding
//! triple `{decomposition_digest, ticket_index, ticket_digest}` is recorded
//! in terminal evidence by the machine.

use approvals::Approvals;
use artifact_store::{ArtifactStore, Provenance};
use contracts::{EvidenceEnvelope, OutcomeStatus, RiskTier};
use evidence::EvidenceStore;

use crate::consumption::{ConsumptionError, consume_verified};

use super::{
    ExecutionRequest, is_sha256_digest,
    test_commands::{self, TestCommandError},
    tickets::{self, TicketMember, TicketsError},
    verification_profiles::{self, VerifyCommandError},
};

/// The sole validated execution target (FR1.8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetBinding {
    /// Repository key — the substring before the FINAL `@`. The exact-match
    /// key into the test-command registry.
    pub repository: String,
    /// Pinned base ref: a full 40-hex commit id, as the runner requires.
    pub pinned_ref: String,
}

/// Everything a dispatchable execution needs, all digest-addressed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    pub target: TargetBinding,
    /// The selected member ticket (N7a): id, index, bytes, derived digest.
    pub ticket: TicketMember,
    /// CAS digest of the persisted `ticket.v1` member bytes.
    pub ticket_digest: String,
    /// CAS digest of the persisted `test-command.v2` bytes.
    pub test_command_digest: String,
    /// CAS digest of the persisted `verify-command.v1` bytes (MAMBO-3-49).
    pub verify_command_digest: String,
    /// Verified digest of the decomposition the member was selected from.
    pub decomposition_digest: String,
    /// Risk tier inherited from the planning run's terminal evidence — the
    /// classification authority; execution never re-classifies.
    pub risk_tier: RiskTier,
}

impl Admission {
    /// The binding triple recorded in terminal evidence (E-SALSA-2-11-03).
    #[must_use]
    pub fn binding_measures(&self, ticket_index: u32) -> Vec<String> {
        vec![
            format!(
                "admission.decomposition_digest={}",
                self.decomposition_digest
            ),
            format!("admission.ticket_index={ticket_index}"),
            format!("admission.ticket_digest={}", self.ticket_digest),
        ]
    }
}

/// Why admission refused. Every variant is terminal: the workflow appends
/// an escalated envelope naming the failed check and stops.
#[derive(Debug)]
pub enum AdmissionError {
    /// The request shape itself is invalid (ids, digests, index, parent id).
    Request(String),
    /// FR1.8 target binding failed (zero/multiple targets, malformed ref).
    Target(String),
    /// The blessed consumption path refused (missing/corrupt plan bytes,
    /// digest-mismatched or revoked approval, narration failure).
    Consumption(ConsumptionError),
    /// Planning terminal evidence missing, unparseable, not converged, or
    /// not binding the asserted digests.
    PlanningLineage(String),
    /// The decomposition artifact could not be read back at its digest.
    DecompositionUnavailable(String),
    /// The N7a parser refused the decomposition or the index.
    Tickets(TicketsError),
    /// Deterministic test-command resolution failed (E-04).
    TestCommand(TestCommandError),
    /// Deterministic verification-profile resolution failed (MAMBO-3-49).
    VerifyCommand(VerifyCommandError),
    /// CAS persistence of the admitted bundle failed.
    Store(artifact_store::ArtifactStoreError),
    /// Evidence-store read failed while loading planning lineage.
    Evidence(evidence::EvidenceError),
}

impl std::fmt::Display for AdmissionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Request(detail) => write!(formatter, "invalid execution request: {detail}"),
            Self::Target(detail) => write!(formatter, "target binding failed: {detail}"),
            Self::Consumption(error) => write!(formatter, "plan consumption refused: {error}"),
            Self::PlanningLineage(detail) => {
                write!(formatter, "planning lineage check failed: {detail}")
            }
            Self::DecompositionUnavailable(digest) => write!(
                formatter,
                "decomposition artifact {digest} is not readable from the CAS"
            ),
            Self::Tickets(error) => write!(formatter, "decomposition selection failed: {error}"),
            Self::TestCommand(error) => {
                write!(formatter, "test-command resolution failed: {error}")
            }
            Self::VerifyCommand(error) => {
                write!(formatter, "verify-command resolution failed: {error}")
            }
            Self::Store(error) => write!(formatter, "artifact persistence failed: {error}"),
            Self::Evidence(error) => write!(formatter, "evidence read failed: {error}"),
        }
    }
}

impl std::error::Error for AdmissionError {}

/// Validates the durable request shape. Identities must be UUIDv7 (minted
/// by the dispatching caller, stable on replay); digests must be canonical
/// CAS digests; the parent ticket id must be non-empty ASCII without
/// whitespace (the decomposition preamble remains the authority).
pub fn validate_request(request: &ExecutionRequest) -> Result<(), AdmissionError> {
    if request.request_id.get_version_num() != 7 {
        return Err(AdmissionError::Request(format!(
            "request_id {} is not UUIDv7",
            request.request_id
        )));
    }
    if request.planning_request_id.get_version_num() != 7 {
        return Err(AdmissionError::Request(format!(
            "planning_request_id {} is not UUIDv7",
            request.planning_request_id
        )));
    }
    if request.request_id == request.planning_request_id {
        return Err(AdmissionError::Request(
            "execution request id must differ from the planning request id".to_owned(),
        ));
    }
    if request.approval_id.trim().is_empty() {
        return Err(AdmissionError::Request("approval_id is empty".to_owned()));
    }
    for (name, digest) in [
        ("asserted_plan_digest", &request.asserted_plan_digest),
        ("decomposition_digest", &request.decomposition_digest),
    ] {
        if !is_sha256_digest(digest) {
            return Err(AdmissionError::Request(format!(
                "{name} {digest:?} is not a canonical sha256 digest"
            )));
        }
    }
    let parent = &request.parent_ticket_id;
    if parent.is_empty() || !parent.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(AdmissionError::Request(format!(
            "parent_ticket_id {parent:?} must be non-empty printable ASCII"
        )));
    }
    Ok(())
}

/// FR1.8 sole-target binding: every entry must parse as
/// `repository@pinned-ref` (split on the FINAL `@`); zero targets, more
/// than one target, duplicate repository keys, or a non-40-hex pinned ref
/// all fail closed. Exactly one validated target emerges, and its
/// repository key is the authoritative test-command registry key.
pub fn parse_sole_target(target_refs: &[String]) -> Result<TargetBinding, AdmissionError> {
    let mut parsed = Vec::with_capacity(target_refs.len());
    for entry in target_refs {
        let (repository, pinned_ref) = entry
            .rsplit_once('@')
            .ok_or_else(|| AdmissionError::Target(format!("malformed target {entry:?}")))?;
        if repository.is_empty() {
            return Err(AdmissionError::Target(format!(
                "target {entry:?} has an empty repository key"
            )));
        }
        if !is_full_commit_id(pinned_ref) {
            return Err(AdmissionError::Target(format!(
                "target {entry:?} pinned ref is not a full 40-hex commit id"
            )));
        }
        if parsed
            .iter()
            .any(|existing: &TargetBinding| existing.repository == repository)
        {
            return Err(AdmissionError::Target(format!(
                "duplicate repository key {repository:?}"
            )));
        }
        parsed.push(TargetBinding {
            repository: repository.to_owned(),
            pinned_ref: pinned_ref.to_owned(),
        });
    }
    match parsed.len() {
        0 => Err(AdmissionError::Target("no execution target".to_owned())),
        1 => Ok(parsed.remove(0)),
        count => Err(AdmissionError::Target(format!(
            "exactly one execution target is admitted, got {count}"
        ))),
    }
}

fn is_full_commit_id(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Validates planning lineage from the planning request's terminal evidence
/// bytes: the envelope must belong to the planning request, be CONVERGED
/// (v0 outcome status `pending` — the planning workflow's terminal success
/// marker; `escalated`/`abandoned` are not dispatchable), and bind BOTH the
/// asserted plan digest and the decomposition digest among its stage
/// artifact digests. Returns the planning run's risk tier (the
/// classification authority for the execution envelope).
/// Selects the plan-producing terminal from a planning request's ordered
/// evidence history: the latest record whose envelope carries a `tickets`
/// stage. Falls back to the first record when none does, so
/// [`validate_planning_terminal`] reports the original specific failure
/// (escalated, not converged, missing digests) instead of a bare absence.
fn plan_terminal_record(records: &[evidence::EvidenceRecord]) -> Option<&evidence::EvidenceRecord> {
    records
        .iter()
        .rev()
        .find(|record| {
            serde_json::from_slice::<EvidenceEnvelope>(&record.envelope)
                .map(|envelope| {
                    envelope
                        .stages
                        .iter()
                        .any(|stage| matches!(stage.name, contracts::StageName::Tickets))
                })
                .unwrap_or(false)
        })
        .or_else(|| records.first())
}

pub fn validate_planning_terminal(
    request: &ExecutionRequest,
    envelope_bytes: &[u8],
) -> Result<RiskTier, AdmissionError> {
    let envelope: EvidenceEnvelope = serde_json::from_slice(envelope_bytes).map_err(|error| {
        AdmissionError::PlanningLineage(format!(
            "planning terminal evidence is not a v0 envelope: {error}"
        ))
    })?;
    if envelope.request_id != request.planning_request_id {
        return Err(AdmissionError::PlanningLineage(format!(
            "terminal evidence belongs to request {}, not {}",
            envelope.request_id, request.planning_request_id
        )));
    }
    if envelope.outcome.status != OutcomeStatus::Pending {
        return Err(AdmissionError::PlanningLineage(format!(
            "planning request {} did not converge (terminal status {})",
            request.planning_request_id,
            envelope.outcome.status.as_str()
        )));
    }
    let mut artifact_digests = envelope
        .stages
        .iter()
        .flat_map(|stage| stage.artifacts.iter().flatten());
    if !artifact_digests
        .clone()
        .any(|digest| digest == &request.asserted_plan_digest)
    {
        return Err(AdmissionError::PlanningLineage(format!(
            "asserted plan digest {} is not among the planning run's stage artifacts",
            request.asserted_plan_digest
        )));
    }
    if !artifact_digests.any(|digest| digest == &request.decomposition_digest) {
        return Err(AdmissionError::PlanningLineage(format!(
            "decomposition digest {} is not among the planning run's stage artifacts",
            request.decomposition_digest
        )));
    }
    Ok(envelope.policy.risk_tier)
}

/// Runs the full admission gate against live stores. Deterministic given
/// the durable request and store contents; safe to replay (consumption
/// replays idempotently under the same consumer key, CAS puts are
/// insert-only by digest).
pub async fn admit(
    request: &ExecutionRequest,
    approvals: &Approvals,
    artifacts: &ArtifactStore,
    evidence: &EvidenceStore,
    registry_toml: &[u8],
    verify_registry_toml: &[u8],
) -> Result<(Admission, contracts::EvidenceConsumptionV2), AdmissionError> {
    validate_request(request)?;
    let target = parse_sole_target(&request.target_refs)?;

    // (1) Blessed consumption: approval → verified plan bytes. The durable
    // narration entry (append-or-return) is returned for terminal-evidence
    // assembly: its `consumed_at` is replay-stable.
    let consumed = consume_verified(
        approvals,
        artifacts,
        evidence,
        &request.approval_id,
        &request.consumer_key(),
        &request.asserted_plan_digest,
    )
    .await
    .map_err(AdmissionError::Consumption)?;

    // (2) Planning lineage: converged terminal evidence binding BOTH
    // digests. The plan-producing terminal is the LATEST record carrying a
    // `tickets` stage: for a straight-through run that is the first record
    // (append_idempotent invariant), but an answer-clarifications resume
    // (gap #74) appends the converged terminal after the escalation and
    // disposition records.
    let records = evidence
        .get_by_request_id(&request.planning_request_id.to_string())
        .await
        .map_err(AdmissionError::Evidence)?;
    let terminal = plan_terminal_record(&records).ok_or_else(|| {
        AdmissionError::PlanningLineage(format!(
            "planning request {} has no terminal evidence",
            request.planning_request_id
        ))
    })?;
    let risk_tier = validate_planning_terminal(request, &terminal.envelope)?;

    // (3) Verified decomposition read + N7a member selection. The member
    // digest is derived from decomposition content here — a caller-supplied
    // ticket digest is never consulted.
    let decomposition = artifacts
        .get(&request.decomposition_digest)
        .await
        .map_err(AdmissionError::Store)?
        .ok_or_else(|| {
            AdmissionError::DecompositionUnavailable(request.decomposition_digest.clone())
        })?;
    let ticket = tickets::select_member(
        &request.parent_ticket_id,
        &decomposition.content,
        request.ticket_index as usize,
    )
    .map_err(AdmissionError::Tickets)?;

    // (4) Deterministic test-command resolution for the sole validated
    // repository key (E-04): exact-match lookup, no fallbacks. The verify
    // profile resolves identically (MAMBO-3-49): absent or malformed
    // registry entries refuse admission BEFORE any dispatch.
    let test_command_bytes = test_commands::resolve_test_command(registry_toml, &target.repository)
        .map_err(AdmissionError::TestCommand)?;
    let verify_command_bytes =
        verification_profiles::resolve_verify_command(verify_registry_toml, &target.repository)
            .map_err(AdmissionError::VerifyCommand)?;

    // (5) CAS-persist the admitted bundle so stages consume digests.
    let ticket_digest = artifacts
        .put(&ticket.bytes, "text/markdown", Provenance::Factory)
        .await
        .map_err(AdmissionError::Store)?;
    debug_assert_eq!(ticket_digest, ticket.digest);
    let test_command_digest = artifacts
        .put(&test_command_bytes, "application/json", Provenance::Factory)
        .await
        .map_err(AdmissionError::Store)?;
    let verify_command_digest = artifacts
        .put(
            &verify_command_bytes,
            "application/json",
            Provenance::Factory,
        )
        .await
        .map_err(AdmissionError::Store)?;

    Ok((
        Admission {
            target,
            ticket,
            ticket_digest,
            test_command_digest,
            verify_command_digest,
            decomposition_digest: request.decomposition_digest.clone(),
            risk_tier,
        },
        consumed.narration.entry,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::{
        Economics, EvidenceOutcome, PolicyRecord, Provenance as EnvelopeProvenance, RiskTier,
        StageKind, StageName, StageRecord, StageVerdict, VerdictKind,
    };
    use uuid::Uuid;

    const PLAN_DIGEST: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DECOMP_DIGEST: &str =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const PINNED: &str = "0123456789abcdef0123456789abcdef01234567";

    fn request() -> ExecutionRequest {
        ExecutionRequest {
            request_id: Uuid::now_v7(),
            planning_request_id: Uuid::now_v7(),
            approval_id: "approval-1".to_owned(),
            asserted_plan_digest: PLAN_DIGEST.to_owned(),
            decomposition_digest: DECOMP_DIGEST.to_owned(),
            ticket_index: 0,
            parent_ticket_id: "SALSA-2".to_owned(),
            target_refs: vec![format!("mario-guerra/mambo@{PINNED}")],
            retry_of: None,
            retry_measures: Vec::new(),
        }
    }

    fn terminal_envelope(
        request_id: Uuid,
        status: contracts::OutcomeStatus,
        artifacts: Vec<String>,
    ) -> Vec<u8> {
        terminal_envelope_with_stage(request_id, status, artifacts, StageName::Tickets)
    }

    fn terminal_envelope_with_stage(
        request_id: Uuid,
        status: contracts::OutcomeStatus,
        artifacts: Vec<String>,
        stage_name: StageName,
    ) -> Vec<u8> {
        let now = chrono::Utc::now();
        let envelope = EvidenceEnvelope {
            schema_version: "evidence-envelope.v0".to_owned(),
            request_id,
            provenance: EnvelopeProvenance {
                workflow_version: "wf.v1".to_owned(),
                policy_version: "policy.v1".to_owned(),
                skill_versions: None,
                context_sources: None,
                target_refs: None,
            },
            stages: vec![StageRecord {
                stage_id: Uuid::now_v7(),
                name: stage_name,
                kind: StageKind::Probabilistic,
                verdict_kind: VerdictKind::ReportOnly,
                verdict: StageVerdict::Report,
                defects: None,
                started_at: now,
                ended_at: now,
                attempts: 1,
                format_repairs: None,
                execution_plane: None,
                artifacts: Some(artifacts),
                pre_invocation_failure: None,
                model_invocations: None,
            }],
            compensations: None,
            checks: None,
            policy: PolicyRecord {
                risk_tier: RiskTier::T2,
                tier_raised: None,
                decisions: vec![],
                exceptions: None,
            },
            economics: Economics {
                model_cost_usd: 0.1,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization: 0.1,
            },
            decisions: None,
            release: None,
            outcome: EvidenceOutcome {
                status,
                acceptance_basis: None,
                measures: None,
                escalation: None,
            },
        };
        serde_json::to_vec(&envelope).unwrap()
    }

    #[test]
    fn consumer_key_is_deterministic_and_fully_qualified() {
        let request = request();
        let key = request.consumer_key();
        assert_eq!(
            key,
            format!(
                "execution:{}:{}:0:{PLAN_DIGEST}",
                request.request_id, request.planning_request_id
            )
        );
        assert_eq!(key, request.consumer_key());
    }

    #[test]
    fn request_validation_fails_closed() {
        let mut bad = request();
        bad.request_id = Uuid::new_v4();
        assert!(matches!(
            validate_request(&bad),
            Err(AdmissionError::Request(_))
        ));

        let mut bad = request();
        bad.asserted_plan_digest = "sha256:short".to_owned();
        assert!(matches!(
            validate_request(&bad),
            Err(AdmissionError::Request(_))
        ));

        let mut bad = request();
        bad.planning_request_id = bad.request_id;
        assert!(matches!(
            validate_request(&bad),
            Err(AdmissionError::Request(_))
        ));

        let mut bad = request();
        bad.parent_ticket_id = "MAMBO 2".to_owned();
        assert!(matches!(
            validate_request(&bad),
            Err(AdmissionError::Request(_))
        ));

        assert!(validate_request(&request()).is_ok());
    }

    #[test]
    fn sole_target_binding_rejects_everything_but_one_clean_target() {
        assert!(matches!(
            parse_sole_target(&[]),
            Err(AdmissionError::Target(_))
        ));
        assert!(matches!(
            parse_sole_target(&[format!("a/b@{PINNED}"), format!("c/d@{PINNED}")]),
            Err(AdmissionError::Target(_))
        ));
        assert!(matches!(
            parse_sole_target(&["no-ref".to_owned()]),
            Err(AdmissionError::Target(_))
        ));
        assert!(matches!(
            parse_sole_target(&["repo@main".to_owned()]),
            Err(AdmissionError::Target(_))
        ));
        assert!(matches!(
            parse_sole_target(&[format!("@{PINNED}")]),
            Err(AdmissionError::Target(_))
        ));

        // Split on the FINAL `@`: repository keys may themselves contain `@`.
        let target = parse_sole_target(&[format!("org/repo@fork@{PINNED}")]).expect("valid target");
        assert_eq!(target.repository, "org/repo@fork");
        assert_eq!(target.pinned_ref, PINNED);
    }

    #[test]
    fn planning_terminal_must_converge_and_bind_both_digests() {
        let request = request();

        // Converged with both digests: admitted.
        let good = terminal_envelope(
            request.planning_request_id,
            contracts::OutcomeStatus::Pending,
            vec![PLAN_DIGEST.to_owned(), DECOMP_DIGEST.to_owned()],
        );
        assert!(validate_planning_terminal(&request, &good).is_ok());

        // Escalated: not dispatchable.
        let escalated = terminal_envelope(
            request.planning_request_id,
            contracts::OutcomeStatus::Escalated,
            vec![PLAN_DIGEST.to_owned(), DECOMP_DIGEST.to_owned()],
        );
        assert!(matches!(
            validate_planning_terminal(&request, &escalated),
            Err(AdmissionError::PlanningLineage(_))
        ));

        // Missing decomposition digest: refused.
        let missing = terminal_envelope(
            request.planning_request_id,
            contracts::OutcomeStatus::Pending,
            vec![PLAN_DIGEST.to_owned()],
        );
        assert!(matches!(
            validate_planning_terminal(&request, &missing),
            Err(AdmissionError::PlanningLineage(_))
        ));

        // Wrong request id: refused.
        let foreign = terminal_envelope(
            Uuid::now_v7(),
            contracts::OutcomeStatus::Pending,
            vec![PLAN_DIGEST.to_owned(), DECOMP_DIGEST.to_owned()],
        );
        assert!(matches!(
            validate_planning_terminal(&request, &foreign),
            Err(AdmissionError::PlanningLineage(_))
        ));
    }

    fn record(seq: i64, envelope: Vec<u8>) -> evidence::EvidenceRecord {
        evidence::EvidenceRecord {
            seq,
            request_id: "planning".to_owned(),
            prev_record_hash: String::new(),
            record_hash: format!("hash-{seq}"),
            envelope,
        }
    }

    /// Gap #74 resume lineage: the converged terminal with the `tickets`
    /// stage is appended AFTER the escalation and disposition records, so
    /// selection must scan backward instead of assuming the first record.
    #[test]
    fn plan_terminal_selects_latest_tickets_record() {
        let planning = Uuid::now_v7();
        let escalated = terminal_envelope_with_stage(
            planning,
            contracts::OutcomeStatus::Escalated,
            vec![],
            StageName::Revise,
        );
        // Disposition-resolution records are v2 envelopes; a non-v0 body
        // must be skipped, not treated as the terminal.
        let disposition = b"{\"schema_version\":\"evidence-envelope.v2\"}".to_vec();
        let converged = terminal_envelope(
            planning,
            contracts::OutcomeStatus::Pending,
            vec![PLAN_DIGEST.to_owned(), DECOMP_DIGEST.to_owned()],
        );
        let records = vec![
            record(1, escalated),
            record(2, disposition),
            record(3, converged),
        ];
        assert_eq!(plan_terminal_record(&records).unwrap().seq, 3);

        // Straight-through run: the first record is the terminal.
        let only = vec![record(
            1,
            terminal_envelope(
                planning,
                contracts::OutcomeStatus::Pending,
                vec![PLAN_DIGEST.to_owned(), DECOMP_DIGEST.to_owned()],
            ),
        )];
        assert_eq!(plan_terminal_record(&only).unwrap().seq, 1);

        // No tickets stage anywhere: fall back to the first record so the
        // validator reports the specific lineage failure.
        let no_tickets = vec![record(
            1,
            terminal_envelope_with_stage(
                planning,
                contracts::OutcomeStatus::Escalated,
                vec![],
                StageName::Revise,
            ),
        )];
        assert_eq!(plan_terminal_record(&no_tickets).unwrap().seq, 1);
        assert!(plan_terminal_record(&[]).is_none());
    }
}
