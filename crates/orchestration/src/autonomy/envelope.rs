//! Version-dispatched evidence-envelope reasoning shared by the server-side
//! autonomy driver and the CLI verbs (SALSA-2-14, moved here by MAMBO-5-03
//! so both enforcement points reuse one implementation).

use chrono::{DateTime, Utc};
use contracts::{
    AcceptanceBasis, DispositionResolutionV2, EVIDENCE_SCHEMA_VERSION, EVIDENCE_SCHEMA_VERSION_V1,
    EVIDENCE_SCHEMA_VERSION_V2, EVIDENCE_SCHEMA_VERSION_V3, EvidenceApprovalV1, EvidenceEnvelope,
    EvidenceEnvelopeV1, EvidenceEnvelopeV2, EvidenceEnvelopeV3, EvidenceOutcomeV1,
    EvidenceOutcomeV3, EvidenceRequestTypeV1, EvidenceSchemaVersionProbe, OutcomeStatus,
    PROGRAM_EVIDENCE_SCHEMA_VERSION, ProgramEvidenceEnvelope, RiskTier, StageName, StageNameV1,
    StageRecordV1,
};
use evidence::EvidenceRecord;

use super::PLAN_APPROVAL_GATE;

/// The latest evidence envelope for a request, dispatched by its declared
/// schema version only — never by guessing.
pub enum LatestEnvelope {
    V0(Box<EvidenceEnvelope>),
    V1(Box<EvidenceEnvelopeV1>),
    V2(Box<EvidenceEnvelopeV2>),
    /// A program-layer terminal (`program-evidence.v0`): the PM phase of a
    /// program run records its escalations here, and the operator verbs
    /// (escalation list/resolve) must read them like any other terminal.
    Program(Box<ProgramEvidenceEnvelope>),
}

impl LatestEnvelope {
    pub fn parse(envelope_bytes: &[u8]) -> Result<Self, String> {
        let probe: EvidenceSchemaVersionProbe = serde_json::from_slice(envelope_bytes)
            .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
        if probe.schema_version == EVIDENCE_SCHEMA_VERSION {
            let envelope: EvidenceEnvelope = serde_json::from_slice(envelope_bytes)
                .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
            Ok(Self::V0(Box::new(envelope)))
        } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V1 {
            let envelope: EvidenceEnvelopeV1 = serde_json::from_slice(envelope_bytes)
                .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
            Ok(Self::V1(Box::new(envelope)))
        } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V2
            || probe.schema_version == EVIDENCE_SCHEMA_VERSION_V3
        {
            // MAMBO-8-03: v3 is v2 plus `outcome.disposition.summary`, so
            // both decode into the one typed view; the record keeps its
            // own declared `schema_version` string either way.
            let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(envelope_bytes)
                .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
            Ok(Self::V2(Box::new(envelope)))
        } else if probe.schema_version == PROGRAM_EVIDENCE_SCHEMA_VERSION {
            let envelope: ProgramEvidenceEnvelope = serde_json::from_slice(envelope_bytes)
                .map_err(|error| format!("latest evidence envelope is invalid: {error}"))?;
            Ok(Self::Program(Box::new(envelope)))
        } else {
            Err(format!(
                "latest evidence envelope declares unsupported schema_version {:?}",
                probe.schema_version
            ))
        }
    }

    pub fn outcome_status(&self) -> OutcomeStatus {
        match self {
            Self::V0(envelope) => envelope.outcome.status,
            Self::V1(envelope) => envelope.outcome.status,
            Self::V2(envelope) => envelope.outcome.status,
            Self::Program(envelope) => envelope.outcome.status,
        }
    }

    /// The record's policy risk tier. Every schema version carries the same
    /// `policy.risk_tier` structure, and consumption narrations preserve the
    /// latest record's policy block, so the latest record always reflects a
    /// mid-flight tier raise (tiers are never lowered).
    pub fn risk_tier(&self) -> RiskTier {
        match self {
            Self::V0(envelope) => envelope.policy.risk_tier,
            Self::V1(envelope) => envelope.policy.risk_tier,
            Self::V2(envelope) => envelope.policy.risk_tier,
            Self::Program(envelope) => envelope.policy.risk_tier,
        }
    }

    /// The v2 disposition-resolution linkage, present only on a declared-v2
    /// accepted/rejected resolution record. v0/v1 records never carry one.
    pub fn disposition(&self) -> Option<&DispositionResolutionV2> {
        match self {
            Self::V0(_) | Self::V1(_) | Self::Program(_) => None,
            Self::V2(envelope) => envelope.outcome.disposition.as_ref(),
        }
    }

    /// The record's economics block. Every schema version carries the same
    /// required `economics` structure; the budget-class re-arm (gap #93)
    /// reads the spend at death and the recorded utilization from here.
    pub fn economics(&self) -> &contracts::Economics {
        match self {
            Self::V0(envelope) => &envelope.economics,
            Self::V1(envelope) => &envelope.economics,
            Self::V2(envelope) => &envelope.economics,
            Self::Program(envelope) => &envelope.economics,
        }
    }

    /// The escalation diagnosis (gate, iterations, defects) carried by an
    /// escalated outcome, when present.
    pub fn escalation_diagnosis(&self) -> Option<(&str, u32, &[String])> {
        match self {
            Self::V0(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|record| (record.gate.as_str(), record.iterations, &record.defects[..])),
            Self::V1(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|record| (record.gate.as_str(), record.iterations, &record.defects[..])),
            Self::V2(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|record| (record.gate.as_str(), record.iterations, &record.defects[..])),
            Self::Program(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|record| (record.gate.as_str(), record.iterations, &record.defects[..])),
        }
    }

    /// The top-level digest-bound approval entries (v0 has none).
    pub fn approvals(&self) -> &[EvidenceApprovalV1] {
        match self {
            Self::V0(_) => &[],
            Self::V1(envelope) => envelope.approvals.as_deref().unwrap_or_default(),
            Self::V2(envelope) => envelope.approvals.as_deref().unwrap_or_default(),
            Self::Program(envelope) => envelope.approvals.as_deref().unwrap_or_default(),
        }
    }

    /// Whether any stage of this record is plan-producing (architect or
    /// revise) — the E2-17 boundary scan distinguishes "this record carries
    /// no plan" (keep scanning) from "this record's plan stage is malformed"
    /// (fail closed in `plan_digest`).
    pub fn has_plan_producing_stage(&self) -> bool {
        match self {
            Self::V0(envelope) => envelope
                .stages
                .iter()
                .any(|stage| matches!(stage.name, StageName::Architect | StageName::Revise)),
            Self::V1(envelope) => has_plan_producing_stage_v1(&envelope.stages),
            Self::V2(envelope) => has_plan_producing_stage_v1(&envelope.stages),
            // Program stage vocabulary (pm, prd-lint, …) never produces a
            // plan; the boundary scan keeps scanning past these records.
            Self::Program(_) => false,
        }
    }

    /// The record's `outcome.measures`, empty when absent. Every schema
    /// version carries the same optional structure.
    pub fn measures(&self) -> &[String] {
        match self {
            Self::V0(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
            Self::V1(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
            Self::V2(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
            Self::Program(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
        }
    }

    /// Whether this record asserts its request's terminal outcome, as
    /// opposed to an annex record appended behind one: a disposition
    /// resolution, a merge verdict/record (the merge engine stamps those
    /// with `merge.event=` measures), or a pending narration (grants,
    /// resume markers, consumption narrations). Stage count is NOT the
    /// discriminator — a take that escalates before completing any stage
    /// (e.g. an admission refusal) records an honest empty stage list, and
    /// that record is still the chain's live terminal. Program-layer
    /// records never terminate a planning/execution request.
    pub fn is_terminal_assertion(&self) -> bool {
        if matches!(self, Self::Program(_)) {
            return false;
        }
        if self.disposition().is_some() {
            return false;
        }
        if self.outcome_status() == contracts::OutcomeStatus::Pending {
            return false;
        }
        !self
            .measures()
            .iter()
            .any(|measure| measure.starts_with("merge.event="))
    }

    /// Whether this record carries a `tickets` stage — the mark of the
    /// plan-producing terminal that published a verified decomposition.
    /// For a straight-through run that is the request's first record
    /// (`append_idempotent` invariant); an answer-clarifications resume
    /// (gap #74) appends the converged terminal after the escalation and
    /// disposition records, so callers must scan, not assume position.
    pub fn has_tickets_stage(&self) -> bool {
        match self {
            Self::V0(envelope) => envelope
                .stages
                .iter()
                .any(|stage| matches!(stage.name, StageName::Tickets)),
            Self::V1(envelope) => has_tickets_stage_v1(&envelope.stages),
            Self::V2(envelope) => has_tickets_stage_v1(&envelope.stages),
            Self::Program(_) => false,
        }
    }

    /// Locates the gated plan digest: the single `artifacts` entry of the
    /// last plan-producing stage (`architect` or `revise`). The happy-gate
    /// record carries the gate's own verdict output, not the plan, so it is
    /// never used. Fails closed when no plan-producing stage exists or its
    /// artifacts are not exactly one digest.
    pub fn plan_digest(&self) -> Result<String, String> {
        let (name, artifacts) = match self {
            Self::V0(envelope) => envelope
                .stages
                .iter()
                .rfind(|stage| matches!(stage.name, StageName::Architect | StageName::Revise))
                .map(|stage| (stage.name.as_str(), stage.artifacts.as_deref()))
                .ok_or_else(|| {
                    "latest evidence envelope has no plan-producing stage (architect or revise)"
                        .to_owned()
                })?,
            Self::V1(envelope) => last_plan_producing_stage_v1(&envelope.stages)?,
            Self::V2(envelope) => last_plan_producing_stage_v1(&envelope.stages)?,
            Self::Program(_) => {
                return Err(
                    "latest evidence envelope is a program-layer record and carries no plan"
                        .to_owned(),
                );
            }
        };
        let artifacts = artifacts.unwrap_or_default();
        let [digest] = artifacts else {
            return Err(format!(
                "plan-producing stage {name} must carry exactly one artifacts entry, found {}",
                artifacts.len()
            ));
        };
        if !approvals::is_digest(digest) {
            return Err(format!(
                "plan-producing stage {name} artifact is not a sha256 digest reference: {digest}"
            ));
        }
        Ok(digest.clone())
    }

    /// The accountable principal of the last plan-producing stage, when
    /// recorded (SALSA-2-06 producer-self-approval rule). v0 stage records
    /// carry no actor, so a v0 plan has no reconstructible producer. All
    /// identity rules bind on `actor.accountable`, never on `performer`.
    pub fn plan_producer_accountable(&self) -> Option<String> {
        match self {
            Self::V0(_) | Self::Program(_) => None,
            Self::V1(envelope) => plan_producer_accountable_v1(&envelope.stages),
            Self::V2(envelope) => plan_producer_accountable_v1(&envelope.stages),
        }
    }

    /// Builds a v1 evidence envelope for the same request carrying forward
    /// provenance, policy, and economics. v0 stage records cannot be
    /// re-asserted in v1 (no recorded actor), so `stages` is empty: the
    /// record narrates the approval event; the state-machine row stays
    /// authoritative for consumption (N4/N5).
    pub fn derived_v1(&self, outcome: EvidenceOutcomeV1) -> EvidenceEnvelopeV1 {
        let (request_id, provenance, policy, economics) = match self {
            Self::V0(envelope) => (
                envelope.request_id,
                envelope.provenance.clone(),
                envelope.policy.clone(),
                envelope.economics.clone(),
            ),
            Self::V1(envelope) => (
                envelope.request_id,
                envelope.provenance.clone(),
                envelope.policy.clone(),
                envelope.economics.clone(),
            ),
            Self::V2(envelope) => (
                envelope.request_id,
                envelope.provenance.clone(),
                envelope.policy.clone(),
                envelope.economics.clone(),
            ),
            Self::Program(envelope) => (
                envelope.request_id,
                envelope.provenance.clone(),
                envelope.policy.clone(),
                envelope.economics.clone(),
            ),
        };
        EvidenceEnvelopeV1 {
            schema_version: EVIDENCE_SCHEMA_VERSION_V1.to_owned(),
            request_id,
            request_type: EvidenceRequestTypeV1::Plan,
            provenance,
            stages: Vec::new(),
            compensations: None,
            checks: None,
            policy,
            economics,
            decisions: None,
            approvals: None,
            pull_request: None,
            release: None,
            outcome,
        }
    }

    /// Builds the v3 disposition-resolution envelope for the same request,
    /// mirroring `derived_v1`: provenance, policy, and economics carry
    /// forward; `stages` is empty (the record narrates the human disposition,
    /// never re-asserts planning stages); the resolved escalation is
    /// identified only by the explicit linkage fields in `outcome`.
    ///
    /// MAMBO-8-03: new resolutions declare `evidence-envelope.v3`, whose
    /// disposition carries the author's one-line summary. Historical v2
    /// resolutions stay exactly as they were written.
    pub fn derived_v3(&self, outcome: EvidenceOutcomeV3) -> EvidenceEnvelopeV3 {
        let base = self.derived_v1(EvidenceOutcomeV1 {
            status: outcome.status,
            acceptance_basis: None,
            measures: None,
            escalation: None,
        });
        EvidenceEnvelopeV3 {
            schema_version: EVIDENCE_SCHEMA_VERSION_V3.to_owned(),
            request_id: base.request_id,
            request_type: base.request_type,
            provenance: base.provenance,
            stages: Vec::new(),
            compensations: None,
            checks: None,
            policy: base.policy,
            economics: base.economics,
            decisions: None,
            approvals: None,
            consumptions: None,
            pull_request: None,
            release: None,
            outcome,
        }
    }
}

/// Whether a v1/v2 stage list contains a plan-producing stage.
fn has_plan_producing_stage_v1(stages: &[StageRecordV1]) -> bool {
    stages
        .iter()
        .any(|stage| matches!(stage.name, StageNameV1::Architect | StageNameV1::Revise))
}

/// Whether a v1/v2 stage list carries a `tickets` stage.
fn has_tickets_stage_v1(stages: &[StageRecordV1]) -> bool {
    stages
        .iter()
        .any(|stage| matches!(stage.name, StageNameV1::Tickets))
}

/// The last plan-producing stage of a v1/v2 stage list: its name and
/// artifacts, or an error when none exists.
fn last_plan_producing_stage_v1(
    stages: &[StageRecordV1],
) -> Result<(&str, Option<&[String]>), String> {
    stages
        .iter()
        .rfind(|stage| matches!(stage.name, StageNameV1::Architect | StageNameV1::Revise))
        .map(|stage| (stage.name.as_str(), stage.artifacts.as_deref()))
        .ok_or_else(|| {
            "latest evidence envelope has no plan-producing stage (architect or revise)".to_owned()
        })
}

/// The accountable actor of the last plan-producing stage of a v1/v2 stage
/// list, when the stage records one.
fn plan_producer_accountable_v1(stages: &[StageRecordV1]) -> Option<String> {
    stages
        .iter()
        .rfind(|stage| matches!(stage.name, StageNameV1::Architect | StageNameV1::Revise))
        .and_then(|stage| stage.actor.as_ref())
        .map(|actor| actor.accountable.clone())
}

/// The producer counterpart of `plan_digest_at_or_before`: the accountable
/// actor of the plan-producing stage whose digest an escalation-resolving
/// approval binds (same E2-17 boundary scan).
pub fn plan_producer_accountable_at_or_before(
    history: &[RequestRecord],
    boundary_index: usize,
) -> Option<String> {
    history[..=boundary_index]
        .iter()
        .rfind(|record| record.envelope.has_plan_producing_stage())
        .and_then(|record| record.envelope.plan_producer_accountable())
}

/// N3's `--digest` assertion for scripted use: the located digest must match
/// the asserted one exactly; a mismatch fails closed.
pub fn assert_located_digest(located: &str, asserted: Option<&str>) -> Result<(), String> {
    match asserted {
        Some(asserted) if asserted != located => Err(format!(
            "located plan digest {located} does not match asserted --digest {asserted}"
        )),
        _ => Ok(()),
    }
}

/// One evidence record of a single request with its envelope parsed by
/// declared version — the unit of history-aware approval, escalation, and
/// consistency reasoning (SALSA-2-14).
pub struct RequestRecord {
    pub seq: i64,
    pub record_hash: String,
    pub envelope: LatestEnvelope,
}

/// Parses every record of one request's ordered history by declared schema
/// version only; any malformed or unsupported record fails the whole read.
pub fn parse_request_records(records: &[EvidenceRecord]) -> Result<Vec<RequestRecord>, String> {
    records
        .iter()
        .map(|record| {
            let envelope = LatestEnvelope::parse(&record.envelope)
                .map_err(|error| format!("evidence seq {}: {error}", record.seq))?;
            Ok(RequestRecord {
                seq: record.seq,
                record_hash: record.record_hash.clone(),
                envelope,
            })
        })
        .collect()
}

/// The index of a request chain's live terminal: the NEWEST record that
/// asserts a terminal outcome (see `is_terminal_assertion`). For a
/// straight-through run that is the first record (`append_idempotent`
/// invariant), but a resume — answer-clarifications (gap #74) on a plan
/// chain, or a review-loop grant (gap #73) on an execution chain —
/// appends the converged terminal AFTER the escalated one, so readers
/// must scan backward, never assume position.
#[must_use]
pub fn live_terminal_index(history: &[RequestRecord]) -> Option<usize> {
    history
        .iter()
        .rposition(|record| record.envelope.is_terminal_assertion())
}

/// The §4.3 fail-closed linkage algorithm for the disposition-resolution
/// record at `resolution_index` of one request's seq-ordered history,
/// returning the index of the escalated record it resolves. The history is
/// already scoped to a single request, which discharges the same-request
/// step; every other mismatch — missing record, hash mismatch,
/// non-escalated source, intervening record, malformed verdict shape — is
/// invalid or ambiguous linkage and fails closed.
pub fn validate_disposition_linkage(
    history: &[RequestRecord],
    resolution_index: usize,
) -> Result<usize, String> {
    let resolution = &history[resolution_index];
    let Some(disposition) = resolution.envelope.disposition() else {
        return Err(format!(
            "evidence seq {} is not a disposition-resolution record",
            resolution.seq
        ));
    };
    // The resolution itself must be a well-formed human verdict: accepted on
    // a human-verdict basis, or rejected without claiming one.
    let status = resolution.envelope.outcome_status();
    let claims_human_verdict = match &resolution.envelope {
        LatestEnvelope::V2(envelope) => envelope
            .outcome
            .acceptance_basis
            .as_ref()
            .is_some_and(|basis| basis.contains(&AcceptanceBasis::HumanVerdict)),
        LatestEnvelope::V0(_) | LatestEnvelope::V1(_) | LatestEnvelope::Program(_) => false,
    };
    match status {
        OutcomeStatus::Accepted if !claims_human_verdict => {
            return Err(format!(
                "accepted disposition resolution at seq {} does not rest on a human verdict",
                resolution.seq
            ));
        }
        OutcomeStatus::Rejected if claims_human_verdict => {
            return Err(format!(
                "rejected disposition resolution at seq {} claims a human-verdict acceptance",
                resolution.seq
            ));
        }
        OutcomeStatus::Accepted | OutcomeStatus::Rejected => {}
        other => {
            return Err(format!(
                "disposition resolution at seq {} has outcome {}, expected accepted or rejected",
                resolution.seq,
                other.as_str()
            ));
        }
    }
    // (1) The resolved record must exist in this request's history.
    let Ok(resolves_seq) = i64::try_from(disposition.resolves_evidence_seq) else {
        return Err(format!(
            "disposition resolution at seq {} names an out-of-range resolves_evidence_seq",
            resolution.seq
        ));
    };
    let Some(resolved_index) = history.iter().position(|record| record.seq == resolves_seq) else {
        return Err(format!(
            "disposition resolution at seq {} resolves seq {resolves_seq}, which is not a \
             record of this request",
            resolution.seq
        ));
    };
    // (2) Its record hash must match the linkage exactly.
    if history[resolved_index].record_hash != disposition.resolves_record_hash {
        return Err(format!(
            "disposition resolution at seq {} names record hash {} but seq {resolves_seq} has \
             record hash {}",
            resolution.seq, disposition.resolves_record_hash, history[resolved_index].record_hash
        ));
    }
    // (4) The resolved record must be an escalation.
    if history[resolved_index].envelope.outcome_status() != OutcomeStatus::Escalated {
        return Err(format!(
            "disposition resolution at seq {} resolves seq {resolves_seq}, whose outcome is {} \
             rather than escalated",
            resolution.seq,
            history[resolved_index].envelope.outcome_status().as_str()
        ));
    }
    // (5)+(6) It must immediately precede the resolution: any intervening
    // record makes the disposition stale or ambiguous.
    if resolved_index + 1 != resolution_index {
        return Err(format!(
            "disposition resolution at seq {} does not immediately follow the escalation at \
             seq {resolves_seq}; the linkage is stale or ambiguous",
            resolution.seq
        ));
    }
    Ok(resolved_index)
}

/// E2-17 historical boundary: the digest an approval binds comes from the
/// last plan-producing (`architect` or `revise`) record of this request's
/// own history at or before the boundary — the resolved escalation for an
/// escalation-resolving approval, the latest record for an ordinary pending
/// grant. That record's last plan-producing stage must carry exactly one
/// canonical digest. A digest appearing only after the boundary, or only in
/// another request, never qualifies; no qualifying stage fails closed.
pub fn plan_digest_at_or_before(
    history: &[RequestRecord],
    boundary_index: usize,
) -> Result<String, String> {
    history[..=boundary_index]
        .iter()
        .rfind(|record| record.envelope.has_plan_producing_stage())
        .ok_or_else(|| {
            "no plan-producing stage (architect or revise) exists in the request history at or \
             before the approval boundary"
                .to_owned()
        })?
        .envelope
        .plan_digest()
}

/// Where an approval's plan digest must be located.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalPath {
    /// The latest record is the pending plan itself.
    Pending,
    /// The latest record is an accepted disposition resolution; the digest
    /// comes from the planning history at or before the resolved escalation.
    ResolvedEscalation { escalation_index: usize },
}

/// History-aware replacement for the pre-2-14 status-only precondition: a
/// pending plan approves as before; an escalated plan approves only through
/// an accepted, validly linked disposition resolution plus
/// `--resolve-escalation`; a rejected disposition stays unapprovable; every
/// other terminal, malformed, or ambiguous state fails closed.
pub fn approval_eligibility(
    request_id: &str,
    history: &[RequestRecord],
    resolve_escalation: bool,
) -> Result<ApprovalPath, String> {
    let latest = history
        .last()
        .ok_or_else(|| "request has no evidence records".to_owned())?;
    let status = latest.envelope.outcome_status();
    if status == OutcomeStatus::Pending {
        return Ok(ApprovalPath::Pending);
    }
    if status == OutcomeStatus::Escalated {
        return Err(if resolve_escalation {
            format!(
                "escalated plan has no accepted disposition resolution; run: mambo escalation \
                 resolve {request_id} --decision accept --approver <principal> \
                 --disposition-file <path>"
            )
        } else {
            format!(
                "latest evidence outcome is {}, expected pending",
                status.as_str()
            )
        });
    }
    if latest.envelope.disposition().is_some() {
        let escalation_index = validate_disposition_linkage(history, history.len() - 1)?;
        if status == OutcomeStatus::Rejected {
            return Err(
                "latest disposition resolution is rejected; the request is not approvable \
                 through --resolve-escalation"
                    .to_owned(),
            );
        }
        if !resolve_escalation {
            return Err(
                "latest evidence record is an accepted disposition resolution; pass \
                 --resolve-escalation to approve the resolved plan"
                    .to_owned(),
            );
        }
        return Ok(ApprovalPath::ResolvedEscalation { escalation_index });
    }
    let expected = if resolve_escalation {
        "pending or an accepted disposition resolution"
    } else {
        "pending"
    };
    Err(format!(
        "latest evidence outcome is {}, expected {expected}",
        status.as_str()
    ))
}

/// The v1 grant evidence record: top-level digest-bound `approvals[]` entry
/// plus the accepted outcome on a human verdict.
pub fn plan_grant_envelope(
    latest: &LatestEnvelope,
    approver: &str,
    approved_digest: &str,
    granted_at: DateTime<Utc>,
) -> Result<Vec<u8>, String> {
    let mut envelope = latest.derived_v1(EvidenceOutcomeV1 {
        status: OutcomeStatus::Accepted,
        acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
        measures: None,
        escalation: None,
    });
    envelope.approvals = Some(vec![EvidenceApprovalV1 {
        gate: PLAN_APPROVAL_GATE.to_owned(),
        approver: approver.to_owned(),
        approved_digest: approved_digest.to_owned(),
        granted_at,
    }]);
    serde_json::to_vec(&envelope)
        .map_err(|error| format!("grant evidence envelope could not be encoded: {error}"))
}
