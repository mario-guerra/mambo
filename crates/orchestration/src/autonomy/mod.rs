//! The one risk-tiers.v0 plan-autonomy driver (MAMBO-5-03, gap #75).
//!
//! The policy of record, `docs/policies/risk-tiers.md` (cited by envelopes
//! as `risk-tiers.v0`), states that plan approval is Auto for tiers T0, T1,
//! and T2 and human-only for T3, and that no workflow hardcodes a
//! human-in-the-loop step. This module is the single enforcement point:
//! the planning workflow's pending terminal calls
//! [`drive_pending_terminal`] so a converged T0–T2 plan reaches
//! execution-dispatched with no client process attached, and the CLI verbs
//! (`mambo approve plan`, `mambo execute`, the watch observer) call the
//! same functions, so both paths reserve, grant, and dispatch through
//! identical machinery. T3 plans park pending exactly as before, awaiting
//! an accountable human `mambo approve plan`.
//!
//! Race safety: concurrent drivers (the server hook, an attached CLI, a
//! manual verb) serialize the grant-and-dispatch critical section under a
//! per-plan Postgres advisory transaction lock, reconcile existing
//! reserved approvals before minting (the approvals table has no
//! uniqueness over reserved rows), and converge on one deterministic
//! execution request id, so the dispatch-visibility insert (`ON CONFLICT
//! DO NOTHING`), the Restate workflow submission (keyed by request id),
//! and the admission consumption (consumer-key CAS) are all no-ops for
//! the loser.

mod envelope;

pub use envelope::{
    ApprovalPath, LatestEnvelope, RequestRecord, approval_eligibility, assert_located_digest,
    live_terminal_index, parse_request_records, plan_digest_at_or_before, plan_grant_envelope,
    plan_producer_accountable_at_or_before, validate_disposition_linkage,
};

use std::path::Path;

use approvals::{ApprovalRow, ApprovalState, Approvals};
use artifact_store::ArtifactStore;
use chrono::Utc;
use contracts::{EvidenceConsumptionV2, PolicyDecisionValue, RiskTier};
use evidence::EvidenceStore;
use identity::{Action, IdentityPolicy};
use policy::{POLICY_PRINCIPAL, plan_approval_decision};
use run_state::{RunStateStore, WorkflowKind};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::execution::{
    ExecutionRequest,
    admission::parse_sole_target,
    closure::{
        self, ClosureDecision, EscalationDisposition, GateReleaseFact, MemberExecution,
        MemberFacts, MemberOutcome, PlanFacts, PublicationFact, parse_execution_consumer_key,
    },
    dispatch::{persist_request_envelope, record_dispatch},
    tickets,
};

/// The one wired approval gate: the happy gate's plan approval (SALSA-2-05).
pub const PLAN_APPROVAL_GATE: &str = "happy-gate";

/// Where the reviewable identity policy lives relative to the repository
/// root (SALSA-2-06): exactly `config/identity.v1.toml`. Owned by the
/// `delivery` crate (shared with the CLI surfaces), re-exported at its
/// historical path.
pub use delivery::IDENTITY_CONFIG_RELATIVE_PATH;

/// A driver failure: its message plus whether the subject was not found
/// (the CLI maps that flag to its distinct not-found exit code).
#[derive(Debug)]
pub struct DriverFailure {
    pub message: String,
    pub not_found: bool,
}

impl DriverFailure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            not_found: false,
        }
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            not_found: true,
        }
    }
}

impl std::fmt::Display for DriverFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

/// Loads the identity policy from the repository root — the same file the
/// CLI loads via `git rev-parse` (`identity_check::load_repository_policy`);
/// the server side receives the root from its trusted runtime configuration.
pub fn load_identity_policy(repository_root: &Path) -> Result<IdentityPolicy, String> {
    delivery::load_identity_policy(repository_root)
}

/// Durable facts assembled for one converged plan, ready for the pure
/// sequencer plus the dispatch-specific identities dispatch needs.
pub struct PlanClosureContext {
    pub planning_request_id: Uuid,
    pub facts: PlanFacts,
    pub decomposition_digest: String,
    pub parent_ticket_id: String,
}

/// The risk tier of the request's latest evidence record. Consumption
/// narrations preserve the newest policy block, so a mid-flight raise
/// (tiers are never lowered) is always visible here.
pub async fn current_tier(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<RiskTier, DriverFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(DriverFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_request_records(&records).map_err(DriverFailure::new)?;
    let latest = history.last().expect("non-empty history has a last record");
    Ok(latest.envelope.risk_tier())
}

/// Grant flow (N3/N5): locate and display the gated plan digest, reserve the
/// state-machine row first, then append the grant evidence record. If the
/// process dies between the two writes, `mambo check consistency` reports
/// the row-without-evidence gap — detection, not prevention.
pub async fn approve_plan_inner(
    pool: &sqlx::PgPool,
    policy: &IdentityPolicy,
    request_id: &str,
    approver: &str,
    resolve_escalation: bool,
    asserted_digest: Option<&str>,
) -> Result<i64, DriverFailure> {
    if !approvals::is_principal(approver) {
        return Err(DriverFailure::new(format!(
            "approver must be a canonical principal (v1 form): {approver}"
        )));
    }
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(DriverFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_request_records(&records).map_err(DriverFailure::new)?;
    let path = approval_eligibility(request_id, &history, resolve_escalation)
        .map_err(DriverFailure::new)?;
    // N2: the chronology determines the action this grant exercises — an
    // ordinary grant from a pending plan is `approve`; a grant through an
    // accepted disposition resolution is `resolve-escalation`. The policy
    // must grant it before anything else happens.
    let action = match path {
        ApprovalPath::Pending => Action::Approve,
        ApprovalPath::ResolvedEscalation { .. } => Action::ResolveEscalation,
    };
    policy
        .require(approver, action)
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    let latest = &history
        .last()
        .expect("eligibility requires a non-empty history")
        .envelope;
    // E2-17: a resolved escalation binds the plan digest from the request's
    // own history at or before the escalation — never from the disposition
    // record's empty stage list, and never from a later or foreign record.
    // The pending path uses the same backward scan over the whole history:
    // a stage-less narration record (such as the consumption entry a
    // dispatched execution appends) on top of the terminal plan must not
    // make the plan unapprovable for a retry (SALSA-2-15 dogfood glue).
    let digest = match path {
        ApprovalPath::Pending => plan_digest_at_or_before(&history, history.len() - 1),
        ApprovalPath::ResolvedEscalation { escalation_index } => {
            plan_digest_at_or_before(&history, escalation_index)
        }
    }
    .map_err(DriverFailure::new)?;
    assert_located_digest(&digest, asserted_digest).map_err(DriverFailure::new)?;
    // N2: the producer of the gated plan can never approve it, regardless
    // of grants. The producer is the accountable actor of the stage that
    // carries the located digest (v0 stages record no actor).
    let producer = match path {
        ApprovalPath::Pending => {
            plan_producer_accountable_at_or_before(&history, history.len() - 1)
        }
        ApprovalPath::ResolvedEscalation { escalation_index } => {
            plan_producer_accountable_at_or_before(&history, escalation_index)
        }
    };
    if producer.as_deref() == Some(approver) {
        return Err(DriverFailure::new(format!(
            "identity denial: principal={approver} action={action} rule=producer_self_approval \
             (the approver is the accountable producer of the gated plan)"
        )));
    }
    println!("plan digest: {digest}");

    let store = approvals::Approvals::new(pool.clone());
    let approval_id = store
        .reserve(
            policy,
            action,
            request_id,
            PLAN_APPROVAL_GATE,
            &digest,
            approver,
        )
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    println!("approval id: {approval_id}");

    let envelope =
        plan_grant_envelope(latest, approver, &digest, Utc::now()).map_err(DriverFailure::new)?;
    let (seq, _) = evidence.append(&envelope).await.map_err(|error| {
        DriverFailure::new(format!(
            "approval {approval_id} is reserved but its grant evidence append failed \
             (mambo check consistency will report the gap): {error}"
        ))
    })?;
    Ok(seq)
}

/// The exact-match dispatch approval selection: `state == reserved`,
/// dispatch gate, derived plan digest. Zero or multiple matches refuse.
pub fn select_reserved_dispatch_approval(
    rows: &[ApprovalRow],
    gate: &str,
    plan_digest: &str,
) -> Result<String, DriverFailure> {
    let matching: Vec<&ApprovalRow> = rows
        .iter()
        .filter(|row| {
            row.state == ApprovalState::Reserved
                && row.gate == gate
                && row.approved_digest == plan_digest
        })
        .collect();
    match matching.as_slice() {
        [] => Err(DriverFailure::new(format!(
            "no reserved dispatch approval matches gate {gate} and plan digest {plan_digest}; \
             reserve one with `mambo approve plan <planning-request-id> --approver <principal>`"
        ))),
        [row] => Ok(row.approval_id.clone()),
        many => Err(DriverFailure::new(format!(
            "{} reserved dispatch approvals match gate {gate} and plan digest {plan_digest}; \
             ambiguous — revoke the surplus with `mambo approve revoke` before dispatching",
            many.len()
        ))),
    }
}

/// The pinned `repo@sha` targets resolved at first admission — the durable
/// target authority for any dispatch of the same request
/// (`intake_records.target_refs`).
pub async fn planning_target_refs(
    pool: &sqlx::PgPool,
    planning_request_id: &Uuid,
) -> Result<Vec<String>, DriverFailure> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT target_refs::text FROM intake_records WHERE request_id = $1::uuid")
            .bind(planning_request_id.to_string())
            .fetch_optional(pool)
            .await
            .map_err(|error| DriverFailure::new(format!("intake record read failed: {error}")))?;
    let Some((json_text,)) = row else {
        return Err(DriverFailure::not_found(format!(
            "planning request {planning_request_id} has no intake record; its pinned targets \
             cannot be derived"
        )));
    };
    decode_target_refs(&json_text).map_err(DriverFailure::new)
}

/// The performed-merge markers the merge engine stamps on an execution
/// chain (`merge::record` vocabulary; same literals as the program
/// dispatch facts reader).
const MERGE_PERFORMED_MEASURE: &str = "merge.event=performed";
const MERGE_COMMIT_MEASURE_PREFIX: &str = "merge.commit=";

/// The newest performed-merge commit across a lineage's execution chains,
/// if any: the base a multi-ticket plan's NEXT ticket must build atop.
/// Unlike the program-dispatch merge check this does not require every
/// obligation merged — mid-lineage, later tickets are still pending by
/// definition.
async fn newest_lineage_merge_commit(
    pool: &sqlx::PgPool,
    executions: &[MemberExecution],
) -> Result<Option<String>, DriverFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let mut newest: Option<(i64, String)> = None;
    for execution in executions {
        let records = evidence
            .get_by_request_id(&execution.request_id.to_string())
            .await
            .map_err(|error| DriverFailure::new(error.to_string()))?;
        if let Some((seq, commit)) = newest_merge_commit_in(&records)
            && newest
                .as_ref()
                .is_none_or(|(newest_seq, _)| seq > *newest_seq)
        {
            newest = Some((seq, commit));
        }
    }
    Ok(newest.map(|(_, commit)| commit))
}

/// The newest `(seq, commit)` of a performed-merge record in one chain.
fn newest_merge_commit_in(records: &[evidence::EvidenceRecord]) -> Option<(i64, String)> {
    let mut newest: Option<(i64, String)> = None;
    for record in records {
        let Ok(envelope) = LatestEnvelope::parse(&record.envelope) else {
            continue;
        };
        let measures = envelope.measures();
        if !measures
            .iter()
            .any(|measure| measure == MERGE_PERFORMED_MEASURE)
        {
            continue;
        }
        if let Some(commit) = measures
            .iter()
            .find_map(|measure| measure.strip_prefix(MERGE_COMMIT_MEASURE_PREFIX))
            && newest.as_ref().is_none_or(|(seq, _)| record.seq > *seq)
        {
            newest = Some((record.seq, commit.to_owned()));
        }
    }
    newest
}

/// Decodes the `target_refs` JSONB column: a JSON array of strings.
pub fn decode_target_refs(json_text: &str) -> Result<Vec<String>, String> {
    let value: serde_json::Value = serde_json::from_str(json_text)
        .map_err(|error| format!("intake target_refs is not valid JSON: {error}"))?;
    let entries = value
        .as_array()
        .ok_or_else(|| "intake target_refs is not a JSON array".to_owned())?;
    entries
        .iter()
        .map(|entry| {
            entry
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| "intake target_refs contains a non-string entry".to_owned())
        })
        .collect()
}

/// Assembles every durable fact the sequencer needs for one plan: the
/// converged planning terminal, verified decomposition, parsed members and
/// gates, execution lineage from consumption narrations, execution
/// terminals, publication records, and gate-GO releases.
pub async fn assemble_plan_facts(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<PlanClosureContext, DriverFailure> {
    let planning_request_id = Uuid::parse_str(request_id)
        .map_err(|_| DriverFailure::new(format!("invalid request UUID: {request_id}")))?;
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(DriverFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_request_records(&records).map_err(DriverFailure::new)?;
    // The plan-producing terminal is the LATEST record carrying a `tickets`
    // stage: for a straight-through run that is the first record
    // (`append_idempotent` invariant), but an answer-clarifications resume
    // (gap #74) appends the converged terminal after the escalation and
    // disposition records. Narrations and grants follow with empty stage
    // lists, so the backward digest scan over the whole history locates the
    // same plan-producing stage the approval bound.
    let plan_digest =
        plan_digest_at_or_before(&history, history.len() - 1).map_err(DriverFailure::new)?;
    let terminal = history
        .iter()
        .rev()
        .map(|record| &record.envelope)
        .find(|envelope| envelope.has_tickets_stage())
        .unwrap_or(
            &history
                .first()
                .expect("non-empty history has a first record")
                .envelope,
        );
    let decomposition_digest = tickets_stage_digest(terminal).map_err(DriverFailure::new)?;

    let artifacts = ArtifactStore::new(pool.clone());
    let decomposition = artifacts
        .get(&decomposition_digest)
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?
        .ok_or_else(|| {
            DriverFailure::new(format!(
                "decomposition artifact {decomposition_digest} is not in the artifact store"
            ))
        })?;
    let parent_ticket_id = tickets::preamble_parent_id(&decomposition.content)
        .map_err(|error| DriverFailure::new(format!("invalid decomposition: {error}")))?;
    let ticket_members = tickets::members(&parent_ticket_id, &decomposition.content)
        .map_err(|error| DriverFailure::new(format!("invalid decomposition: {error}")))?;
    let mut members = Vec::with_capacity(ticket_members.len());
    for member in &ticket_members {
        let gate = tickets::member_gate(&member.bytes).map_err(|error| {
            DriverFailure::new(format!(
                "invalid gate declaration in member {}: {error}",
                member.id
            ))
        })?;
        members.push(MemberFacts {
            ticket_index: u32::try_from(member.index)
                .map_err(|_| DriverFailure::new("member index exceeds u32".to_owned()))?,
            member_id: member.id.clone(),
            gate,
        });
    }

    // Execution lineage and gate releases both come from the planning
    // chain's consumption narrations — one entry per narration record.
    let mut executions = Vec::new();
    let mut gate_releases = Vec::new();
    for record in &history {
        for entry in consumption_entries(&record.envelope) {
            if let Some(parsed) = parse_execution_consumer_key(&entry.consumer_key) {
                if parsed.planning_request_id != planning_request_id {
                    continue;
                }
                executions.push(MemberExecution {
                    request_id: parsed.execution_request_id,
                    ticket_index: parsed.ticket_index,
                    asserted_plan_digest: parsed.asserted_plan_digest,
                    outcome: None,
                });
            } else if entry.consumer_key.starts_with("gate-go:") {
                gate_releases.push(GateReleaseFact {
                    gate: entry.gate.clone(),
                    approved_digest: entry.approved_digest.clone(),
                    consumer_key: entry.consumer_key.clone(),
                });
            }
        }
    }

    // Publication facts come straight from the gh crate's
    // `publication_records` table; querying it directly keeps the crate
    // dependency direction intact (gh depends on orchestration).
    let mut publications = Vec::new();
    for execution in &mut executions {
        execution.outcome = execution_outcome(&evidence, execution.request_id).await?;
        let row: Option<(String,)> = sqlx::query_as(
            "SELECT result_tree_digest FROM publication_records WHERE request_id = $1::uuid",
        )
        .bind(execution.request_id.to_string())
        .fetch_optional(pool)
        .await
        .map_err(|error| DriverFailure::new(format!("publication ledger read failed: {error}")))?;
        if let Some((result_tree_digest,)) = row {
            publications.push(PublicationFact {
                request_id: execution.request_id,
                result_tree_digest,
            });
        }
    }

    Ok(PlanClosureContext {
        planning_request_id,
        facts: PlanFacts {
            planning_request_id,
            plan_digest,
            members,
            executions,
            publications,
            gate_releases,
        },
        decomposition_digest,
        parent_ticket_id,
    })
}

/// The synthetic gate under which an operator kill reads as a rejected
/// escalation: the kill record is the accountable human rejection of the
/// attempt, so the take is dead (the gap #62 shape) and ordinary
/// retry/park accounting takes over.
pub(crate) const OPERATOR_KILL_GATE: &str = "operator-kill";

/// The durable terminal outcome of one dispatched execution: `None` while
/// no evidence exists yet (in-doubt), `Converged` with the exact accepted
/// result-tree digest, `Escalated` with its gate — including an operator
/// kill, which reads as a rejected escalation at [`OPERATOR_KILL_GATE`].
/// Any other terminal (rejected without escalation) fails closed as an
/// explicit refusal.
async fn execution_outcome(
    evidence: &EvidenceStore,
    execution_request_id: Uuid,
) -> Result<Option<MemberOutcome>, DriverFailure> {
    let records = evidence
        .get_by_request_id(&execution_request_id.to_string())
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Ok(None);
    }
    let history = parse_request_records(&records).map_err(|error| {
        DriverFailure::new(format!("execution {execution_request_id}: {error}"))
    })?;
    // The live terminal is the NEWEST terminal assertion: a review-loop
    // grant (gap #73) resumes the SAME execution request and appends its
    // converged terminal behind the escalated one, so position zero may
    // be superseded history, not the outcome.
    let Some(terminal_index) = live_terminal_index(&history) else {
        // Only annex narrations exist so far: the execution is in-doubt.
        return Ok(None);
    };
    terminal_member_outcome(&history, terminal_index, execution_request_id).map(Some)
}

/// Maps one live terminal to its [`MemberOutcome`] — the pure half of
/// [`execution_outcome`], split out so the status mapping is testable
/// against fixture chains.
fn terminal_member_outcome(
    history: &[RequestRecord],
    terminal_index: usize,
    execution_request_id: Uuid,
) -> Result<MemberOutcome, DriverFailure> {
    let terminal = &history[terminal_index].envelope;
    match terminal.outcome_status() {
        contracts::OutcomeStatus::Accepted => {
            let digest = result_tree_measure(outcome_measures(terminal)).ok_or_else(|| {
                DriverFailure::new(format!(
                    "execution {execution_request_id} is accepted but its terminal carries no \
                     result-tree.v1 measure"
                ))
            })?;
            Ok(MemberOutcome::Converged {
                result_tree_digest: digest,
            })
        }
        contracts::OutcomeStatus::Escalated => {
            let gate = terminal
                .escalation_diagnosis()
                .map_or_else(|| "(unrecorded)".to_owned(), |(gate, _, _)| gate.to_owned());
            // The latest disposition-resolution record AFTER the live
            // terminal carries the accountable human decision: accepted
            // still parks the plan; rejected marks the execution dead and
            // re-armable (gap #62). Dispositions of superseded terminals
            // sit before the live one and never speak for it.
            let disposition = history[terminal_index..]
                .iter()
                .rev()
                .find(|record| record.envelope.disposition().is_some())
                .map_or(EscalationDisposition::Unresolved, |record| {
                    match record.envelope.outcome_status() {
                        contracts::OutcomeStatus::Accepted => EscalationDisposition::Accepted,
                        contracts::OutcomeStatus::Rejected => EscalationDisposition::Rejected,
                        _ => EscalationDisposition::Unresolved,
                    }
                });
            Ok(MemberOutcome::Escalated { gate, disposition })
        }
        // An operator kill appends an abandoned terminal with the recorded
        // reason; the kill IS the accountable human rejection of this
        // attempt. Reading it as a dead take (the gap #62 rejected shape)
        // hands the member back to ordinary retry/park accounting instead
        // of waiting forever on a review verdict that can never arrive.
        contracts::OutcomeStatus::Abandoned => Ok(MemberOutcome::Escalated {
            gate: OPERATOR_KILL_GATE.to_owned(),
            disposition: EscalationDisposition::Rejected,
        }),
        other => Err(DriverFailure::new(format!(
            "execution {execution_request_id} has terminal outcome {}; plan closure cannot \
             proceed past it",
            other.as_str()
        ))),
    }
}

/// The digest of the decomposition artifact: the last `tickets` stage of
/// the planning terminal must carry exactly one canonical digest.
fn tickets_stage_digest(terminal: &LatestEnvelope) -> Result<String, String> {
    let (name, artifacts) = match terminal {
        LatestEnvelope::V0(envelope) => envelope
            .stages
            .iter()
            .rfind(|stage| matches!(stage.name, contracts::StageName::Tickets))
            .map(|stage| (stage.name.as_str(), stage.artifacts.as_deref()))
            .ok_or_else(|| "planning terminal has no tickets stage".to_owned())?,
        LatestEnvelope::V1(envelope) => tickets_stage_v1(&envelope.stages)?,
        LatestEnvelope::V2(envelope) => tickets_stage_v1(&envelope.stages)?,
        LatestEnvelope::Program(_) => {
            return Err("planning terminal is a program-layer record with no tickets stage".into());
        }
    };
    let artifacts = artifacts.unwrap_or_default();
    let [digest] = artifacts else {
        return Err(format!(
            "tickets stage {name} must carry exactly one artifacts entry, found {}",
            artifacts.len()
        ));
    };
    if !approvals::is_digest(digest) {
        return Err(format!(
            "tickets stage {name} artifact is not a sha256 digest reference: {digest}"
        ));
    }
    Ok(digest.clone())
}

fn tickets_stage_v1(
    stages: &[contracts::StageRecordV1],
) -> Result<(&str, Option<&[String]>), String> {
    stages
        .iter()
        .rfind(|stage| matches!(stage.name, contracts::StageNameV1::Tickets))
        .map(|stage| (stage.name.as_str(), stage.artifacts.as_deref()))
        .ok_or_else(|| "planning terminal has no tickets stage".to_owned())
}

/// The consumption narration entries carried by a record (v2 only).
fn consumption_entries(envelope: &LatestEnvelope) -> &[EvidenceConsumptionV2] {
    match envelope {
        LatestEnvelope::V0(_) | LatestEnvelope::V1(_) => &[],
        LatestEnvelope::V2(envelope) => envelope.consumptions.as_deref().unwrap_or_default(),
        LatestEnvelope::Program(envelope) => envelope.consumptions.as_deref().unwrap_or_default(),
    }
}

/// The outcome measures of a terminal envelope, any version.
fn outcome_measures(envelope: &LatestEnvelope) -> &[String] {
    match envelope {
        LatestEnvelope::V0(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
        LatestEnvelope::V1(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
        LatestEnvelope::V2(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
        LatestEnvelope::Program(envelope) => {
            envelope.outcome.measures.as_deref().unwrap_or_default()
        }
    }
}

/// Extracts the accepted result-tree digest from terminal measures
/// (`result-tree.v1=<digest>`, written by the execution engine).
fn result_tree_measure(measures: &[String]) -> Option<String> {
    measures.iter().find_map(|measure| {
        measure
            .strip_prefix("result-tree.v1=")
            .filter(|digest| approvals::is_digest(digest))
            .map(str::to_owned)
    })
}

/// The pure derivation behind [`member_execution_request_id`]: a UUIDv7-
/// shaped function of the planning request, member index, plan digest, and
/// attempt ordinal, so every concurrent driver converges on one Restate
/// workflow key and one dispatch-visibility row.
pub fn derive_member_execution_request_id(
    planning_request_id: Uuid,
    ticket_index: u32,
    plan_digest: &str,
    attempt: u32,
) -> Uuid {
    let mut hasher = Sha256::new();
    hasher.update(b"member-dispatch.v1:");
    hasher.update(planning_request_id.to_string().as_bytes());
    hasher.update(b":");
    hasher.update(ticket_index.to_string().as_bytes());
    hasher.update(b":");
    hasher.update(plan_digest.as_bytes());
    hasher.update(b":");
    hasher.update(attempt.to_string().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // Stamp UUIDv7 version and variant bits so admission's v7 check accepts
    // the derived id (same construction as the gap #62 retry id).
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Caps the dead-attempt walk: a member refused this many times needs an
/// operator, not another derived identity.
const MAX_DISPATCH_ATTEMPTS: u32 = 64;

/// The deterministic execution request id for dispatching one member:
/// walks attempt ordinals past derived identities that already carry
/// evidence (a refused or killed attempt appends a terminal without ever
/// consuming, so the member stays undispatched in lineage) and returns the
/// first identity with no evidence. Every concurrent driver computes the
/// same answer from the same durable records, so a duplicate dispatch is a
/// no-op, while a refused attempt never wedges the member.
pub async fn member_execution_request_id(
    evidence: &EvidenceStore,
    planning_request_id: Uuid,
    ticket_index: u32,
    plan_digest: &str,
) -> Result<Uuid, DriverFailure> {
    for attempt in 0..MAX_DISPATCH_ATTEMPTS {
        let id = derive_member_execution_request_id(
            planning_request_id,
            ticket_index,
            plan_digest,
            attempt,
        );
        let records = evidence
            .get_by_request_id(&id.to_string())
            .await
            .map_err(|error| DriverFailure::new(error.to_string()))?;
        if records.is_empty() {
            return Ok(id);
        }
    }
    Err(DriverFailure::new(format!(
        "member {ticket_index} of plan {planning_request_id} has exhausted \
         {MAX_DISPATCH_ATTEMPTS} dispatch identities; inspect its refusals with \
         `mambo evidence` before dispatching again"
    )))
}

/// Builds the one `ExecutionRequest` for a member dispatch from durable
/// records only — the shared tail of the server driver, `mambo execute`,
/// and `mambo execute --retry`: selects the exact pre-reserved dispatch
/// approval, validates the pinned target, and records dispatch-time
/// visibility (idempotent `ON CONFLICT DO NOTHING`). The caller owns
/// transport: the server submits through its Restate workflow client, the
/// CLI through the ingress URL.
pub async fn prepare_member_dispatch(
    pool: &sqlx::PgPool,
    context: &PlanClosureContext,
    ticket_index: u32,
    execution_request_id: Uuid,
    retry_of: Option<Uuid>,
    retry_measures: Vec<String>,
) -> Result<ExecutionRequest, DriverFailure> {
    let request_id = context.planning_request_id.to_string();
    // Exactly one reserved dispatch approval matching planning request,
    // dispatch gate, and derived plan digest — never chosen by recency
    // (plan T2 §2). The driver itself never consumes — execution admission
    // owns consumption.
    let approvals = Approvals::new(pool.clone());
    let rows = approvals
        .for_request(&request_id)
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    let approval_id =
        select_reserved_dispatch_approval(&rows, PLAN_APPROVAL_GATE, &context.facts.plan_digest)?;

    let mut target_refs = planning_target_refs(pool, &context.planning_request_id).await?;
    let binding = parse_sole_target(&target_refs)
        .map_err(|error| DriverFailure::new(format!("invalid pinned targets: {error}")))?;
    // A later ticket of a multi-ticket plan builds atop its predecessors'
    // MERGED work, not the plan's intake pin — that pin predates those
    // merges, and a workload pinned behind its own dependency tree cannot
    // produce the integration it was dispatched for (it sees a tree
    // without the module it must integrate and honestly commits nothing).
    // Re-pin the sole target to the lineage's newest performed-merge
    // commit; the first ticket has none and keeps the intake pin.
    if let Some(commit) = newest_lineage_merge_commit(pool, &context.facts.executions).await? {
        target_refs = vec![format!("{}@{commit}", binding.repository)];
        parse_sole_target(&target_refs).map_err(|error| {
            DriverFailure::new(format!(
                "lineage merge commit {commit:?} does not form a valid pinned target: {error}"
            ))
        })?;
    }

    let request = ExecutionRequest {
        request_id: execution_request_id,
        planning_request_id: context.planning_request_id,
        approval_id,
        asserted_plan_digest: context.facts.plan_digest.clone(),
        decomposition_digest: context.decomposition_digest.clone(),
        ticket_index,
        parent_ticket_id: context.parent_ticket_id.clone(),
        target_refs,
        retry_of,
        retry_measures,
    };

    // MAMBO-5-07 (gap #78): the kill switch resolves its target through a
    // durable envelope in the CAS, so the prepared request is persisted
    // before ingress submission. Every dispatch path — server driver,
    // `mambo execute`, `mambo execute --retry` — shares this tail. Fail
    // closed: a request that cannot be made durable is not submitted.
    persist_request_envelope(pool, &request)
        .await
        .map_err(DriverFailure::new)?;

    // SALSA-3-33: dispatch-time runs-index visibility before the ingress
    // call — the run is observable (`dispatched-awaiting-evidence`) from
    // the moment it is submitted, not from its first evidence record.
    // Fail closed: a run that cannot be made visible is not submitted.
    record_dispatch(pool, execution_request_id, context.planning_request_id)
        .await
        .map_err(|error| {
            DriverFailure::new(format!("dispatch-visibility write failed: {error}"))
        })?;

    Ok(request)
}

/// One policy step over a pending plan: the tier-driven approval decision
/// plus, on the auto path, the prepared dispatch or parked disposition.
pub enum AutonomyStep {
    /// risk-tiers.v0 requires a human: the plan stays parked pending.
    AwaitingHuman { tier: RiskTier },
    /// The sequencer refuses further dispatch: publication, member gate,
    /// escalation, in-doubt, or completion.
    Parked { decision: ClosureDecision },
    /// The policy principal granted the digest-bound approval (or an
    /// existing reserved grant was reconciled), the next eligible member's
    /// dispatch is recorded, and the prepared request awaits transport.
    Dispatch {
        tier: RiskTier,
        request: ExecutionRequest,
        member_id: String,
        ticket_index: u32,
    },
}

/// What the post-merge plan-advance step did. Only a fresh dispatch
/// enqueues the next slice; every other disposition stops the plan
/// fail-closed without enqueuing anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanAdvance {
    /// The execution was not linked to a planning request (or no plan
    /// member remains eligible).
    NotApplicable,
    /// The next eligible member's dispatch approval was reserved and its
    /// execution request enqueued under its deterministic run key.
    Enqueued {
        request_id: Uuid,
        member_id: String,
        ticket_index: u32,
    },
    /// risk-tiers.v0 requires a human (T3); the plan parks pending and
    /// nothing is enqueued.
    AwaitingHuman { tier: RiskTier },
    /// The sequencer found no further dispatch (complete, publication
    /// parked, gate parked, escalation parked, or in-doubt); nothing is
    /// enqueued.
    Parked,
}

/// Applies one already-computed autonomy step: a fresh T0–T2 dispatch is
/// enqueued onto run-state under the deterministic execution request id,
/// and every human-required or parked disposition enqueues nothing.
///
/// # Errors
///
/// The execution request cannot be serialized or the run-state enqueue
/// fails; the caller fails closed.
pub async fn apply_autonomy_step(
    run_state: &RunStateStore,
    step: AutonomyStep,
) -> Result<PlanAdvance, String> {
    match step {
        AutonomyStep::Dispatch {
            request,
            member_id,
            ticket_index,
            ..
        } => {
            let key = request.request_id.to_string();
            let payload = serde_json::to_value(&request)
                .map_err(|error| format!("execution request is not serializable: {error}"))?;
            run_state
                .enqueue(&key, WorkflowKind::Execution, &payload)
                .await
                .map_err(|error| error.to_string())?;
            Ok(PlanAdvance::Enqueued {
                request_id: request.request_id,
                member_id,
                ticket_index,
            })
        }
        AutonomyStep::AwaitingHuman { tier } => Ok(PlanAdvance::AwaitingHuman { tier }),
        AutonomyStep::Parked { .. } => Ok(PlanAdvance::Parked),
    }
}

/// Advances a converged plan after one member's standalone slice merged
/// and the checkout mirrors refreshed: applies the existing
/// `policy/risk-tiers-v0` plan-approval path (`plan_autonomy_step`, which
/// reserves the next digest-bound dispatch approval and prepares the next
/// eligible member) and enqueues the prepared execution request on
/// run-state. A T3 plan returns [`PlanAdvance::AwaitingHuman`] and no
/// member is enqueued.
///
/// # Errors
///
/// The identity policy cannot be loaded, the plan facts cannot be
/// assembled, or the run-state enqueue fails.
pub async fn advance_plan_after_merge(
    pool: &sqlx::PgPool,
    repository_root: &Path,
    planning_request_id: Uuid,
    run_state: &RunStateStore,
) -> Result<PlanAdvance, String> {
    let identity = delivery::load_identity_policy(repository_root)?;
    let step = plan_autonomy_step(pool, &identity, &planning_request_id.to_string())
        .await
        .map_err(|failure| failure.message)?;
    apply_autonomy_step(run_state, step).await
}

/// The advisory-lock key serializing concurrent drivers of one plan.
fn autonomy_lock_key(request_id: &str) -> i64 {
    let mut hasher = Sha256::new();
    hasher.update(b"plan-autonomy.v1:");
    hasher.update(request_id.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    i64::from_be_bytes(bytes)
}

/// Applies risk-tiers.v0 to one pending plan and, when the decision is
/// Auto, performs exactly one approve-and-prepare-dispatch step through
/// the same machinery a human-driven `mambo approve plan` and `mambo
/// execute` use. The decision reads the latest record's tier, so a raised
/// tier governs.
///
/// Concurrent drivers (the server hook and an attached CLI, or a manual
/// verb) serialize on a per-plan advisory transaction lock: the approvals
/// table has no uniqueness over reserved rows, so the reconcile-then-mint
/// sequence below must not interleave. The loser then reconciles the
/// winner's reserved approval and converges on the same deterministic
/// execution request id, making its dispatch a no-op.
pub async fn plan_autonomy_step(
    pool: &sqlx::PgPool,
    identity: &IdentityPolicy,
    request_id: &str,
) -> Result<AutonomyStep, DriverFailure> {
    let tier = current_tier(pool, request_id).await?;
    if plan_approval_decision(tier) == PolicyDecisionValue::HumanApprovalRequired {
        return Ok(AutonomyStep::AwaitingHuman { tier });
    }

    let mut lock_tx = pool
        .begin()
        .await
        .map_err(|error| DriverFailure::new(format!("advisory lock begin failed: {error}")))?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(autonomy_lock_key(request_id))
        .execute(lock_tx.as_mut())
        .await
        .map_err(|error| DriverFailure::new(format!("advisory lock failed: {error}")))?;
    let result = plan_autonomy_step_locked(pool, identity, request_id, tier).await;
    // The transaction wrote nothing; rolling it back (or dropping it on an
    // early error) releases the lock either way.
    let _ = lock_tx.rollback().await;
    result
}

async fn plan_autonomy_step_locked(
    pool: &sqlx::PgPool,
    identity: &IdentityPolicy,
    request_id: &str,
    tier: RiskTier,
) -> Result<AutonomyStep, DriverFailure> {
    let context = assemble_plan_facts(pool, request_id).await?;
    let (ticket_index, member_id) = match closure::derive(&context.facts) {
        Ok(ClosureDecision::NextMember {
            ticket_index,
            member_id,
        }) => (ticket_index, member_id),
        Ok(decision) => return Ok(AutonomyStep::Parked { decision }),
        Err(refusal) => return Err(DriverFailure::new(format!("invalid lineage: {refusal}"))),
    };

    // Reconcile before granting: a reserved approval already bound to the
    // dispatch gate and this plan digest (from a prior interrupted step or
    // an earlier human grant) is consumed by the dispatch below; minting a
    // second one would make selection ambiguous.
    let rows = Approvals::new(pool.clone())
        .for_request(request_id)
        .await
        .map_err(|error| DriverFailure::new(error.to_string()))?;
    let already_reserved = rows.iter().any(|row| {
        row.state == ApprovalState::Reserved
            && row.gate == PLAN_APPROVAL_GATE
            && row.approved_digest == context.facts.plan_digest
    });
    if !already_reserved {
        approve_plan_inner(pool, identity, request_id, POLICY_PRINCIPAL, false, None).await?;
    }

    let evidence = EvidenceStore::new(pool.clone());
    let execution_request_id = member_execution_request_id(
        &evidence,
        context.planning_request_id,
        ticket_index,
        &context.facts.plan_digest,
    )
    .await?;
    let request = prepare_member_dispatch(
        pool,
        &context,
        ticket_index,
        execution_request_id,
        None,
        Vec::new(),
    )
    .await?;
    Ok(AutonomyStep::Dispatch {
        tier,
        request,
        member_id,
        ticket_index,
    })
}

/// The server-side autonomy entry the planning workflow calls at its
/// pending terminal (MAMBO-5-03, gap #75): applies the risk-tiers.v0
/// plan-approval decision with no client attached. Returns the prepared
/// request for the caller to submit to the `ExecutionWorkflow` (keyed by
/// the deterministic request id, so a duplicate submission attaches
/// instead of double-running), or `None` when the plan parks (T3 awaiting
/// a human, or any sequencer disposition that is not a fresh dispatch —
/// including a concurrent driver having already consumed the approval).
pub async fn drive_pending_terminal(
    repository_root: &Path,
    request_id: &str,
) -> Result<Option<ExecutionRequest>, String> {
    let identity = load_identity_policy(repository_root)?;
    let url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let pool = sqlx::PgPool::connect(&url)
        .await
        .map_err(|error| format!("database connect failed: {error}"))?;
    let result = plan_autonomy_step(&pool, &identity, request_id).await;
    pool.close().await;
    match result {
        Ok(AutonomyStep::AwaitingHuman { tier }) => {
            println!(
                "plan {request_id} parked pending: tier {} requires an accountable human per {}",
                tier.as_str(),
                policy::POLICY_VERSION
            );
            Ok(None)
        }
        Ok(AutonomyStep::Parked { .. }) => {
            // Not a fresh dispatch: a concurrent driver already advanced
            // the plan, or the sequencer parked it for a human verb. The
            // durable records name the state; nothing to submit.
            println!("plan {request_id} needs no server dispatch; durable records govern");
            Ok(None)
        }
        Ok(AutonomyStep::Dispatch {
            tier,
            request,
            member_id,
            ticket_index,
        }) => {
            println!(
                "plan {request_id} auto-approved by {} (tier {}, policy {}); dispatching \
                 member {member_id} (index {ticket_index}) as execution {}",
                POLICY_PRINCIPAL,
                tier.as_str(),
                policy::POLICY_VERSION,
                request.request_id
            );
            Ok(Some(request))
        }
        Err(failure) => Err(failure.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST_A: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DIGEST_B: &str =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn row(id: &str, state: ApprovalState, gate: &str, digest: &str) -> ApprovalRow {
        ApprovalRow {
            approval_id: id.to_owned(),
            request_id: "01900000-0000-7000-8000-00000000aaaa".to_owned(),
            gate: gate.to_owned(),
            approved_digest: digest.to_owned(),
            approver: "user:tester".to_owned(),
            state,
            consumer_key: None,
            state_changed_by: None,
        }
    }

    /// Exactly one reserved row matching gate and digest is selected; a
    /// consumed row, a different gate, and a different digest never match.
    #[test]
    fn dispatch_approval_selection_is_exact_match() {
        let rows = vec![
            row("a1", ApprovalState::Consumed, "happy-gate", DIGEST_A),
            row("a2", ApprovalState::Reserved, "other-gate", DIGEST_A),
            row("a3", ApprovalState::Reserved, "happy-gate", DIGEST_B),
            row("a4", ApprovalState::Reserved, "happy-gate", DIGEST_A),
        ];
        let selected = select_reserved_dispatch_approval(&rows, "happy-gate", DIGEST_A).unwrap();
        assert_eq!(selected, "a4");
    }

    /// Zero matches and multiple matches both refuse — never by recency.
    #[test]
    fn ambiguous_or_absent_dispatch_approval_refuses() {
        let none: Vec<ApprovalRow> = vec![row("a1", ApprovalState::Consumed, "g", DIGEST_A)];
        assert!(select_reserved_dispatch_approval(&none, "g", DIGEST_A).is_err());
        let two = vec![
            row("a1", ApprovalState::Reserved, "g", DIGEST_A),
            row("a2", ApprovalState::Reserved, "g", DIGEST_A),
        ];
        let error = select_reserved_dispatch_approval(&two, "g", DIGEST_A).unwrap_err();
        assert!(error.message.contains("ambiguous"), "{}", error.message);
    }

    #[test]
    fn target_refs_decode_as_a_string_array_only() {
        assert_eq!(
            decode_target_refs(r#"["owner/repo@0123456789012345678901234567890123456789"]"#)
                .unwrap(),
            vec!["owner/repo@0123456789012345678901234567890123456789".to_owned()]
        );
        assert!(decode_target_refs("{}").is_err());
        assert!(decode_target_refs(r#"[42]"#).is_err());
        assert!(decode_target_refs("not json").is_err());
    }

    #[test]
    fn result_tree_measure_requires_the_exact_prefix_and_a_digest() {
        let measures = vec![
            "admission.ticket_index=0".to_owned(),
            format!("result-tree.v1={DIGEST_A}"),
        ];
        assert_eq!(result_tree_measure(&measures), Some(DIGEST_A.to_owned()));
        assert_eq!(
            result_tree_measure(&["result-tree.v1=garbage".to_owned()]),
            None
        );
        assert_eq!(result_tree_measure(&[]), None);
    }

    /// The decomposition digest comes from the LAST tickets stage carrying
    /// exactly one canonical digest; absence and wrong arity fail closed.
    #[test]
    fn tickets_stage_digest_fails_closed() {
        let envelope = |stages: serde_json::Value| -> LatestEnvelope {
            let value = serde_json::json!({
                "schema_version": "evidence-envelope.v0",
                "request_id": "01900000-0000-7000-8000-00000000aaaa",
                "provenance": {"workflow_version": "test", "policy_version": "test"},
                "stages": stages,
                "policy": {"risk_tier": "T0", "decisions": []},
                "economics": {"model_cost_usd": 0.0, "budget_utilization": 0.0},
                "outcome": {"status": "pending"}
            });
            LatestEnvelope::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
        };
        let stage = |name: &str, artifacts: serde_json::Value| {
            serde_json::json!({
                "stage_id": "01900000-0000-7000-8000-000000000002",
                "name": name,
                "kind": "deterministic",
                "verdict_kind": "report-only",
                "verdict": "report",
                "started_at": "2026-11-20T12:00:00Z",
                "ended_at": "2026-11-20T12:00:01Z",
                "attempts": 1,
                "artifacts": artifacts
            })
        };
        let good = envelope(serde_json::json!([
            stage("architect", serde_json::json!([DIGEST_B])),
            stage("tickets", serde_json::json!([DIGEST_A])),
        ]));
        assert_eq!(tickets_stage_digest(&good).unwrap(), DIGEST_A);
        let missing = envelope(serde_json::json!([stage(
            "architect",
            serde_json::json!([DIGEST_B])
        )]));
        assert!(tickets_stage_digest(&missing).is_err());
        let two = envelope(serde_json::json!([stage(
            "tickets",
            serde_json::json!([DIGEST_A, DIGEST_B])
        )]));
        assert!(tickets_stage_digest(&two).is_err());
    }

    /// The live terminal is the NEWEST terminal assertion, skipping annex
    /// records (dispositions, merge verdicts/records, pending narrations).
    /// A review-loop grant (gap #73) resumes the same execution request,
    /// appending an accepted terminal behind the escalated one and its
    /// disposition; the old first-record read misreported the member as
    /// still escalated, which silently re-parked program dispatch after
    /// the member had merged. And a take that escalates before completing
    /// any stage records an honest empty stage list — that record is
    /// still the chain's live terminal (the stage-count heuristic
    /// misread it as a narration and refused dispatch with a phantom
    /// duplicate-lineage conflict).
    #[test]
    fn live_terminal_is_the_newest_terminal_assertion_not_the_first() {
        let record = |seq: i64, status: &str, staged: bool, annex: Option<&str>| {
            let stages = if staged {
                serde_json::json!([{
                    "stage_id": "01900000-0000-7000-8000-000000000002",
                    "name": "test",
                    "kind": "deterministic",
                    "verdict_kind": "pass-fail",
                    "verdict": "pass",
                    "started_at": "2026-11-20T12:00:00Z",
                    "ended_at": "2026-11-20T12:00:01Z",
                    "attempts": 1
                }])
            } else {
                serde_json::json!([])
            };
            let mut outcome = serde_json::json!({"status": status});
            match annex {
                Some("disposition") => {
                    outcome["disposition"] = serde_json::json!({
                        "artifact_digest": format!("sha256:{}", "a".repeat(64)),
                        "author": "operator/test",
                        "resolves_evidence_seq": 630,
                        "resolves_record_hash": "1".repeat(64),
                    });
                }
                Some("merge") => {
                    outcome["measures"] =
                        serde_json::json!(["merge.event=performed", "merge.commit=abc"]);
                }
                _ => {}
            }
            let envelope = serde_json::json!({
                "schema_version": "evidence-envelope.v2",
                "request_id": "01900000-0000-7000-8000-00000000bbbb",
                "request_type": "execute",
                "provenance": {"workflow_version": "test", "policy_version": "test"},
                "stages": stages,
                "policy": {"risk_tier": "T1", "decisions": []},
                "economics": {"model_cost_usd": 0.0, "budget_utilization": 0.0},
                "outcome": outcome
            });
            evidence::EvidenceRecord {
                seq,
                request_id: "01900000-0000-7000-8000-00000000bbbb".to_owned(),
                prev_record_hash: "0".repeat(64),
                record_hash: "1".repeat(64),
                envelope: serde_json::to_vec(&envelope).unwrap(),
            }
        };
        // The real seq 630-637 chain shape: escalated terminal, stage-less
        // disposition and resume narrations, accepted resumed terminal,
        // stage-less merge verdict and merge record.
        let records = vec![
            record(630, "escalated", true, None),
            record(632, "accepted", false, Some("disposition")),
            record(633, "pending", false, None),
            record(634, "accepted", true, None),
            record(636, "escalated", false, Some("merge")),
            record(637, "accepted", false, Some("merge")),
        ];
        let history = parse_request_records(&records).expect("chain parses");
        let index = live_terminal_index(&history).expect("a terminal exists");
        assert_eq!(history[index].seq, 634);
        assert_eq!(
            history[index].envelope.outcome_status(),
            contracts::OutcomeStatus::Accepted
        );
        // The real seq 544-546 chain shape: an admission-phase escalation
        // that completed no stage, then its rejected disposition. The
        // stage-less escalated record IS the live terminal; it must not be
        // skipped, or the dead take reads as in-doubt and dispatch refuses
        // with a phantom duplicate-lineage conflict.
        let pre_stage = vec![
            record(544, "escalated", false, None),
            record(546, "rejected", false, Some("disposition")),
        ];
        let history = parse_request_records(&pre_stage).expect("chain parses");
        let index = live_terminal_index(&history).expect("a terminal exists");
        assert_eq!(history[index].seq, 544);
        assert_eq!(
            history[index].envelope.outcome_status(),
            contracts::OutcomeStatus::Escalated
        );
        // Annex-only histories have no live terminal at all.
        let narrations = parse_request_records(&[record(1, "pending", false, None)]).unwrap();
        assert_eq!(live_terminal_index(&narrations), None);
        // An operator kill (abandoned terminal) reads as a dead take: a
        // rejected escalation at the operator-kill gate — never a closure
        // refusal, which would wedge the member at dispatch-await waiting
        // on a review verdict that can never arrive.
        let killed = vec![
            record(727, "pending", false, None),
            record(728, "abandoned", false, None),
        ];
        let history = parse_request_records(&killed).expect("chain parses");
        let index = live_terminal_index(&history).expect("the kill record is the terminal");
        assert_eq!(history[index].seq, 728);
        let outcome = terminal_member_outcome(
            &history,
            index,
            Uuid::parse_str("01900000-0000-7000-8000-00000000bbbb").expect("fixture"),
        )
        .expect("a killed execution maps to an outcome");
        assert_eq!(
            outcome,
            MemberOutcome::Escalated {
                gate: OPERATOR_KILL_GATE.to_owned(),
                disposition: EscalationDisposition::Rejected,
            }
        );
    }

    /// A multi-ticket plan's next dispatch re-pins atop the lineage's
    /// newest performed-merge commit. Ticket 02-02 of the first
    /// multi-ticket member was dispatched on the plan's intake pin, which
    /// predates ticket 02-01's merge — the workload saw a tree without
    /// the module it was told to integrate and honestly committed nothing.
    #[test]
    fn the_newest_performed_merge_commit_is_read_from_the_chain() {
        let record = |seq: i64, measures: serde_json::Value| {
            let envelope = serde_json::json!({
                "schema_version": "evidence-envelope.v2",
                "request_id": "01900000-0000-7000-8000-00000000dddd",
                "request_type": "execute",
                "provenance": {"workflow_version": "test", "policy_version": "test"},
                "stages": [],
                "policy": {"risk_tier": "T1", "decisions": []},
                "economics": {"model_cost_usd": 0.0, "budget_utilization": 0.0},
                "outcome": {"status": "accepted", "measures": measures}
            });
            evidence::EvidenceRecord {
                seq,
                request_id: "01900000-0000-7000-8000-00000000dddd".to_owned(),
                prev_record_hash: "0".repeat(64),
                record_hash: "1".repeat(64),
                envelope: serde_json::to_vec(&envelope).unwrap(),
            }
        };
        let records = vec![
            // A merge verdict narrates without performing: not a base.
            record(635, serde_json::json!(["merge.event=verdict"])),
            record(
                637,
                serde_json::json!([
                    "merge.event=performed",
                    format!("merge.commit={}", "d".repeat(40)),
                ]),
            ),
        ];
        assert_eq!(
            newest_merge_commit_in(&records),
            Some((637, "d".repeat(40)))
        );
        // No performed merge, no re-pin.
        assert_eq!(newest_merge_commit_in(&records[..1]), None);
    }

    /// A `program-evidence.v0` terminal (a PM-phase escalation, e.g.
    /// prd-lint) is readable by the operator verbs: it parses, exposes its
    /// escalation diagnosis, and derives a v3 disposition resolution that
    /// carries forward the program request's identity, policy, and
    /// economics. Before this, `escalation resolve`/`list` failed with
    /// "unsupported schema_version \"program-evidence.v0\"".
    #[test]
    fn a_program_evidence_terminal_is_readable_and_resolvable() {
        let value = serde_json::json!({
            "schema_version": "program-evidence.v0",
            "request_id": "01900000-0000-7000-8000-00000000cccc",
            "provenance": {"workflow_version": "test", "policy_version": "test"},
            "stages": [{
                "stage_id": "01900000-0000-7000-8000-000000000003",
                "name": "pm",
                "kind": "probabilistic",
                "verdict_kind": "go-hold",
                "verdict": "hold",
                "started_at": "2026-11-20T12:00:00Z",
                "ended_at": "2026-11-20T12:00:01Z",
                "attempts": 1
            }],
            "policy": {"risk_tier": "T0", "decisions": []},
            "economics": {"model_cost_usd": 0.5, "budget_utilization": 0.01},
            "outcome": {"status": "escalated", "escalation": {
                "gate": "prd-lint",
                "iterations": 2,
                "defects": ["D1PRD003: budget envelope mismatch"]
            }}
        });
        let envelope = LatestEnvelope::parse(&serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(matches!(envelope, LatestEnvelope::Program(_)));
        assert_eq!(
            envelope.outcome_status(),
            contracts::OutcomeStatus::Escalated
        );
        let (gate, iterations, defects) = envelope.escalation_diagnosis().unwrap();
        assert_eq!(gate, "prd-lint");
        assert_eq!(iterations, 2);
        assert_eq!(defects.len(), 1);
        // A program record never carries a plan; the boundary scan skips it
        // and the plan accessors fail closed instead of panicking.
        assert!(!envelope.has_plan_producing_stage());
        assert!(!envelope.has_tickets_stage());
        assert!(envelope.plan_digest().is_err());
        assert!(envelope.plan_producer_accountable().is_none());
        let resolution = envelope.derived_v3(contracts::EvidenceOutcomeV3 {
            status: contracts::OutcomeStatus::Rejected,
            acceptance_basis: None,
            measures: None,
            escalation: None,
            disposition: None,
        });
        assert_eq!(
            resolution.request_id.to_string(),
            "01900000-0000-7000-8000-00000000cccc"
        );
        assert_eq!(resolution.policy.risk_tier, contracts::RiskTier::T0);
        assert!((resolution.economics.model_cost_usd - 0.5).abs() < f64::EPSILON);
    }

    /// Criterion 4 underpinning: every driver derives the same UUIDv7-
    /// shaped execution request id for a member attempt, distinct per
    /// member, plan digest, and attempt ordinal, so concurrent dispatches
    /// converge on one Restate workflow key.
    #[test]
    fn member_execution_request_id_is_deterministic_and_v7_shaped() {
        let planning = Uuid::parse_str("01900000-0000-7000-8000-00000000aaaa").unwrap();
        let first = derive_member_execution_request_id(planning, 0, DIGEST_A, 0);
        let second = derive_member_execution_request_id(planning, 0, DIGEST_A, 0);
        assert_eq!(first, second);
        assert_eq!(first.get_version_num(), 7);
        assert_ne!(
            first,
            derive_member_execution_request_id(planning, 1, DIGEST_A, 0)
        );
        assert_ne!(
            first,
            derive_member_execution_request_id(planning, 0, DIGEST_B, 0)
        );
        assert_ne!(
            first,
            derive_member_execution_request_id(planning, 0, DIGEST_A, 1)
        );
        let other_plan = Uuid::parse_str("01900000-0000-7000-8000-00000000bbbb").unwrap();
        assert_ne!(
            first,
            derive_member_execution_request_id(other_plan, 0, DIGEST_A, 0)
        );
    }

    /// The advisory-lock key is a pure function of the planning request id
    /// and distinct across plans, so drivers of different plans never
    /// contend.
    #[test]
    fn autonomy_lock_key_is_deterministic_per_plan() {
        let a = autonomy_lock_key("01900000-0000-7000-8000-00000000aaaa");
        assert_eq!(a, autonomy_lock_key("01900000-0000-7000-8000-00000000aaaa"));
        assert_ne!(a, autonomy_lock_key("01900000-0000-7000-8000-00000000bbbb"));
    }
}
