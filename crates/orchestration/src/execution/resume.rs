//! Test-stage resume for HumanVerdict accepts of pre-test escalations
//! (SALSA-3-39), plus the fix-stage resume for operator-granted
//! review-loop extensions (gap #73).
//!
//! When an execution request escalates BEFORE its deterministic test stage
//! ran (gate `code`, `review`, or `fix`) and the operator accepts the
//! escalation, the candidate patch exists but was never tested — and the
//! factory refuses to publish untested bytes. This module resumes the
//! workflow at the test stage ONLY: the human verdict stands as the review
//! verdict (recorded by the disposition record and the resume-basis
//! narration), the recorded patch is re-dispatched to the deterministic
//! test runner, and a pass mints the `request:result-tree:v1` claim through
//! [`super::engine::completion_claims`] — the exact rule the normal path
//! uses — so `salsa publish` admits the candidate with no admission-rule
//! changes.
//!
//! Fail-closed boundaries:
//! - Only pre-test gates are resumable ([`RESUMABLE_GATES`]). A test-gate
//!   escalation already ran its test; accepting it records the disposition
//!   and nothing else. An admission-gate escalation admitted nothing.
//! - A FAILING resumed test terminates with a fresh escalation at the
//!   `test` gate. That gate is not resumable, so accept/resume cannot loop.
//! - Every fact the resume dispatches is durable: the patch digest comes
//!   from completed operation rows, the test command is re-derived from the
//!   committed registry exactly like admission (E-04), and the terminal
//!   envelope is rebuilt from the escalated terminal's bytes plus durable
//!   operation rows — replays converge on identical bytes.
//!
//! The fix-stage resume (gap #73) extends the same machinery: when a
//! review-hold-exhaustion escalation is accepted WITH a review-loop grant,
//! the workflow resumes the SAME take at the fix stage under
//! `review_max_loops` extended by the grant, dispatching fix against the
//! latest held findings and driving the full loop (fix → review → … →
//! test) through [`super::engine`]'s shared stage loop. Its fail-closed
//! boundaries:
//! - The grant applies ONLY to escalated execute terminals at the `review`
//!   gate whose defects carry the `review-hold-exhaustion` marker
//!   ([`grantable_review_exhaustion`]); N is bounded to 1..=3.
//! - One grant per request: the resume workflow is keyed by the request id
//!   (at most one resume instance ever), the facts assembly refuses when
//!   the chain already carries a grant measure citing a different
//!   disposition, and the CLI refuses any further accept once a grant was
//!   consumed. A fresh exhaustion under the extended budget escalates
//!   through the standard defect grammar and is NOT grantable again.

use contracts::{
    AcceptanceBasis, EscalationRecordV1, EvidenceEnvelopeV2, EvidenceOutcomeV2,
    EvidenceRequestTypeV1, ExceptionKind, OutcomeStatus, PolicyException, StageNameV1,
    StageVerdict,
};
use stage_runner::execution::{RESULT_TREE_ARTIFACT, TEST_REPORT_ARTIFACT};

/// Re-exported for resolve-path callers that pre-check the durable
/// findings artifact without depending on the stage runner directly.
pub use stage_runner::execution::REVIEW_FINDINGS_ARTIFACT;
use uuid::Uuid;

use super::{
    engine::{
        BlobPort, DriverFailure, EngineError, EvidencePort, ExecutionTerminal, StageDriver,
        StatePort, completion_claims, drive_machine, parse_verdict,
    },
    machine::{
        CompletedStageRecord, ExecStage, ExecutionMachine, FixResumePriors, LoopLimits,
        MachineError, NamedDigest, StageDispatch, TerminalOutcome, stage_record,
    },
    persistence::{CompletionDisposition, DispatchState, OperationOutput},
};

/// Escalation gates raised BEFORE the test stage ran. Only these resume:
/// `test` already ran its test, and `admission` admitted nothing.
pub const RESUMABLE_GATES: [&str; 3] = ["code", "review", "fix"];

/// The exact narration-measure grammar the ticket freezes:
/// `resume-basis: HumanVerdict <disposition digest>`.
pub const RESUME_BASIS_PREFIX: &str = "resume-basis: HumanVerdict ";

/// The resume-basis measure citing the accepted disposition document.
#[must_use]
pub fn resume_basis_measure(disposition_digest: &str) -> String {
    format!("{RESUME_BASIS_PREFIX}{disposition_digest}")
}

/// The exact grant-measure grammar (gap #73):
/// `granted-review-loops: <N>`.
pub const GRANTED_REVIEW_LOOPS_PREFIX: &str = "granted-review-loops: ";

/// The defect marker a review-hold-exhaustion escalation carries (the
/// machine's standard grammar: `review-hold-exhaustion: review held N
/// times; latest findings <digest>`).
pub const REVIEW_HOLD_EXHAUSTION_MARKER: &str = "review-hold-exhaustion:";

/// The largest review-loop extension an operator may grant.
pub const MAX_GRANTED_REVIEW_LOOPS: u32 = 3;

/// The granted-review-loops measure recording the operator's extension.
#[must_use]
pub fn granted_review_loops_measure(granted: u32) -> String {
    format!("{GRANTED_REVIEW_LOOPS_PREFIX}{granted}")
}

/// Fail-closed bound on the grant: 1..=[`MAX_GRANTED_REVIEW_LOOPS`].
pub fn validate_granted_review_loops(granted: u32) -> Result<(), String> {
    if granted == 0 || granted > MAX_GRANTED_REVIEW_LOOPS {
        return Err(format!(
            "granted review loops must be between 1 and {MAX_GRANTED_REVIEW_LOOPS}, \
             got {granted}"
        ));
    }
    Ok(())
}

/// The durable resume request `salsa escalation resolve` submits to the
/// `ExecutionResumeWorkflow` after appending an accepted disposition.
/// `deny_unknown_fields` stays on deliberately: both sender and receiver
/// live in this repository and ship together, and the new optional field
/// is `#[serde(default)]`, so a payload from an older sender (field
/// absent) still deserializes — only misspelled or foreign fields refuse.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionResumeRequest {
    /// The execution request whose escalation was accepted.
    pub request_id: Uuid,
    /// CAS digest of the accepted disposition document — the resume basis.
    pub disposition_digest: String,
    /// Review-loop extension (gap #73): when set, the workflow resumes the
    /// take at the FIX stage under `review_max_loops` extended by this
    /// grant instead of dispatching the test stage. Absent for the plain
    /// SALSA-3-39 test-stage resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granted_review_loops: Option<u32>,
}

/// The pre-test gate of a resumable escalated execution terminal, or
/// `None` when the envelope is not an escalated execute terminal at a
/// resumable gate. Fail-closed: anything unexpected is not resumable.
#[must_use]
pub fn resumable_gate(envelope: &EvidenceEnvelopeV2) -> Option<&str> {
    if envelope.request_type != EvidenceRequestTypeV1::Execute
        || envelope.outcome.status != OutcomeStatus::Escalated
    {
        return None;
    }
    let gate = envelope.outcome.escalation.as_ref()?.gate.as_str();
    RESUMABLE_GATES.contains(&gate).then_some(gate)
}

/// True when the envelope is an escalated execute terminal at the `review`
/// gate carrying a `review-hold-exhaustion` defect — the ONLY escalation a
/// review-loop grant applies to. Fail-closed: anything else refuses.
#[must_use]
pub fn grantable_review_exhaustion(envelope: &EvidenceEnvelopeV2) -> bool {
    resumable_gate(envelope) == Some("review")
        && envelope
            .outcome
            .escalation
            .as_ref()
            .is_some_and(|escalation| {
                escalation
                    .defects
                    .iter()
                    .any(|defect| defect.starts_with(REVIEW_HOLD_EXHAUSTION_MARKER))
            })
}

/// True when the envelope's outcome measures carry a granted-review-loops
/// measure — the one-grant-per-request guard's detection predicate.
#[must_use]
pub fn carries_review_loop_grant(envelope: &EvidenceEnvelopeV2) -> bool {
    envelope.outcome.measures.as_ref().is_some_and(|measures| {
        measures
            .iter()
            .any(|measure| measure.starts_with(GRANTED_REVIEW_LOOPS_PREFIX))
    })
}

/// The grant durably recorded on an envelope's outcome measures, when one
/// parses — crash-window recovery re-submits with this value rather than
/// trusting a re-run's flag.
#[must_use]
pub fn recorded_review_loop_grant(envelope: &EvidenceEnvelopeV2) -> Option<u32> {
    envelope
        .outcome
        .measures
        .as_ref()?
        .iter()
        .find_map(|measure| {
            measure
                .strip_prefix(GRANTED_REVIEW_LOOPS_PREFIX)?
                .parse()
                .ok()
        })
}

/// The disposition digest a grant-carrying record cites: a resolution
/// record cites it directly, while grant narrations and resumed terminals
/// cite it through their resume-basis measure.
#[must_use]
pub fn cited_disposition_digest(envelope: &EvidenceEnvelopeV2) -> Option<String> {
    if let Some(disposition) = &envelope.outcome.disposition {
        return Some(disposition.artifact_digest.clone());
    }
    envelope
        .outcome
        .measures
        .as_ref()?
        .iter()
        .find_map(|measure| measure.strip_prefix(RESUME_BASIS_PREFIX).map(str::to_owned))
}

/// The admission binding measure prefix carrying the admitted ticket
/// digest (E-03) on every execution terminal.
const TICKET_DIGEST_MEASURE_PREFIX: &str = "admission.ticket_digest=";

/// The admitted ticket digest from the escalated terminal's binding
/// measures — the durable source the resumed fix/review dispatches consume.
pub fn admitted_ticket_digest(escalated: &EvidenceEnvelopeV2) -> Result<String, String> {
    escalated
        .outcome
        .measures
        .as_ref()
        .and_then(|measures| {
            measures
                .iter()
                .find_map(|measure| measure.strip_prefix(TICKET_DIGEST_MEASURE_PREFIX))
        })
        .map(str::to_owned)
        .ok_or_else(|| {
            format!("escalated terminal carries no {TICKET_DIGEST_MEASURE_PREFIX} measure")
        })
}

/// The attempt number of the latest held review — the completed operation
/// row whose `findings.json` output the resumed fix consumes.
pub fn latest_held_review_attempt(escalated: &EvidenceEnvelopeV2) -> Result<u32, String> {
    let highest = escalated
        .stages
        .iter()
        .filter(|stage| stage.name == StageNameV1::Review && stage.verdict == StageVerdict::Hold)
        .map(|stage| stage.attempts)
        .max()
        .ok_or_else(|| "escalated terminal records no held review stage".to_owned())?;
    u32::try_from(highest).map_err(|_| format!("review attempt {highest} is out of range"))
}

/// Durable prior-take progress from the escalated terminal's stage
/// records: per-stage attempt counts are the highest recorded attempts,
/// review holds count the hold-verdict reviews, and test fails count the
/// fail-verdict tests — exactly the counters the machine carried when it
/// escalated, so the resumed dispatch keys continue the sequence.
pub fn fix_resume_priors(escalated: &EvidenceEnvelopeV2) -> Result<FixResumePriors, String> {
    let highest_attempt = |name: StageNameV1| -> Result<u32, String> {
        let highest = escalated
            .stages
            .iter()
            .filter(|stage| stage.name == name)
            .map(|stage| stage.attempts)
            .max()
            .unwrap_or(0);
        u32::try_from(highest).map_err(|_| format!("stage attempt {highest} is out of range"))
    };
    let verdict_count = |name: StageNameV1, verdict: StageVerdict| -> Result<u32, String> {
        let count = escalated
            .stages
            .iter()
            .filter(|stage| stage.name == name && stage.verdict == verdict)
            .count();
        u32::try_from(count).map_err(|_| format!("stage count {count} is out of range"))
    };
    Ok(FixResumePriors {
        review_holds: verdict_count(StageNameV1::Review, StageVerdict::Hold)?,
        test_fails: verdict_count(StageNameV1::Test, StageVerdict::Fail)?,
        code_attempts: highest_attempt(StageNameV1::Code)?,
        review_attempts: highest_attempt(StageNameV1::Review)?,
        fix_attempts: highest_attempt(StageNameV1::Fix)?,
        test_attempts: highest_attempt(StageNameV1::Test)?,
    })
}

/// The attempt number for the resumed test dispatch: one past the highest
/// test attempt the escalated terminal records (prior test-FAIL loops may
/// have dispatched the test stage before a later pre-test escalation).
#[must_use]
pub fn next_test_attempt(escalated: &EvidenceEnvelopeV2) -> u32 {
    let highest = escalated
        .stages
        .iter()
        .filter(|stage| stage.name == StageNameV1::Test)
        .map(|stage| stage.attempts)
        .max()
        .unwrap_or(0);
    u32::try_from(highest).map_or(u32::MAX, |attempt| attempt.saturating_add(1))
}

/// Everything a resume dispatch needs, all durable: the escalated terminal
/// (from the evidence chain), the accepted disposition digest, the
/// recovered patch digest (completed operation rows), the re-derived test
/// command digest (committed registry, CAS-idempotent), and the attempt.
#[derive(Debug, Clone, PartialEq)]
pub struct ResumeFacts {
    pub escalated: EvidenceEnvelopeV2,
    pub disposition_digest: String,
    pub patch_digest: String,
    pub test_command_digest: String,
    pub attempt: u32,
}

/// The resume-basis narration record: appended between the disposition
/// record and the resumed terminal, it narrates that a HumanVerdict accept
/// resumed the workflow at the test stage. Shape mirrors the evidence
/// store's consumption narration: provenance, policy, economics, and
/// request type carry forward; stages are empty; the outcome is `pending`
/// because the narration neither concludes nor re-adjudicates the request.
#[must_use]
pub fn resume_narration_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
) -> EvidenceEnvelopeV2 {
    let mut envelope = escalated.clone();
    envelope.stages = Vec::new();
    envelope.compensations = None;
    envelope.checks = None;
    envelope.decisions = None;
    envelope.approvals = None;
    envelope.consumptions = None;
    envelope.pull_request = None;
    envelope.release = None;
    envelope.outcome = EvidenceOutcomeV2 {
        status: OutcomeStatus::Pending,
        acceptance_basis: None,
        measures: Some(vec![resume_basis_measure(disposition_digest)]),
        escalation: None,
        disposition: None,
    };
    envelope
}

/// The resumed terminal envelope: the escalated terminal's durable facts
/// (provenance, stages, policy, economics, consumptions, binding measures)
/// plus the resumed test stage record and the new outcome. Pure function
/// of chain bytes and durable operation rows — replays serialize
/// identically. The test stage is deterministic and adds no model cost,
/// so economics carry forward unchanged.
///
/// A pass is accepted under BOTH bases: `acceptance-tests` (the
/// deterministic test passed) and `human-verdict` (the review verdict is
/// the operator's accept, cited by the resume-basis measure). A fail (or a
/// driver failure / in-doubt dispatch, which carry no stage record)
/// escalates fresh at the non-resumable `test` gate.
#[must_use]
pub fn resumed_terminal_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
    test_stage: Option<&CompletedStageRecord>,
    outcome: &TerminalOutcome,
) -> EvidenceEnvelopeV2 {
    let mut envelope = escalated.clone();
    if let Some(stage) = test_stage {
        envelope.stages.push(stage_record(stage));
    }
    let mut measures = escalated.outcome.measures.clone().unwrap_or_default();
    measures.push(resume_basis_measure(disposition_digest));
    envelope.outcome = match outcome {
        TerminalOutcome::Converged { result_tree_digest } => {
            measures.push(format!("result-tree.v1={result_tree_digest}"));
            EvidenceOutcomeV2 {
                status: OutcomeStatus::Accepted,
                acceptance_basis: Some(vec![
                    AcceptanceBasis::AcceptanceTests,
                    AcceptanceBasis::HumanVerdict,
                ]),
                measures: Some(measures),
                escalation: None,
                disposition: None,
            }
        }
        TerminalOutcome::Escalated {
            gate,
            iterations,
            defects,
        } => EvidenceOutcomeV2 {
            status: OutcomeStatus::Escalated,
            acceptance_basis: None,
            measures: Some(measures),
            escalation: Some(EscalationRecordV1 {
                gate: gate.clone(),
                iterations: (*iterations).max(1),
                defects: if defects.is_empty() {
                    vec![format!("escalation-without-named-defects: {gate}")]
                } else {
                    defects.clone()
                },
                disposition: None,
            }),
            disposition: None,
        },
    };
    envelope
}

/// Drives one resumed test dispatch to the resumed terminal envelope,
/// under the engine's crash-safety protocol (E-SALSA-2-11-05): dispatch
/// row before the runner, completion + claims in one transaction, terminal
/// rebuilt from durable rows only. The narration record is appended before
/// the dispatch so the chain reads disposition → narration → terminal.
pub async fn run_test_resume<D, S, E>(
    facts: &ResumeFacts,
    driver: &mut D,
    state: &S,
    evidence: &E,
) -> Result<ExecutionTerminal, EngineError>
where
    D: StageDriver,
    S: StatePort,
    E: EvidencePort,
{
    let request_id = facts.escalated.request_id;
    let narration = resume_narration_envelope(&facts.escalated, &facts.disposition_digest);
    let narration_bytes = serde_json::to_vec(&narration)
        .map_err(|error| EngineError::Protocol(format!("narration serialization: {error}")))?;
    evidence
        .append_narration_once(request_id, &narration_bytes)
        .await
        .map_err(EngineError::Evidence)?;

    let dispatch = StageDispatch {
        stage: ExecStage::Test,
        attempt: facts.attempt,
        inputs: vec![
            NamedDigest::new("patch", &facts.patch_digest),
            NamedDigest::new("test-command", &facts.test_command_digest),
        ],
    };
    let (terminal_outcome, test_stage) =
        resumed_test_operation(facts, &dispatch, driver, state).await?;

    let envelope = resumed_terminal_envelope(
        &facts.escalated,
        &facts.disposition_digest,
        test_stage.as_ref(),
        &terminal_outcome,
    );
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| EngineError::Protocol(format!("envelope serialization: {error}")))?;
    let (evidence_seq, evidence_hash) = evidence
        .append_latest_idempotent(request_id, &bytes)
        .await
        .map_err(EngineError::Evidence)?;
    Ok(ExecutionTerminal {
        outcome: terminal_outcome,
        envelope: bytes,
        evidence_seq,
        evidence_hash,
    })
}

/// Everything a fix-stage resume (gap #73) dispatches, all durable: the
/// escalated terminal (evidence chain), the accepted disposition digest,
/// the validated grant, the UNEXTENDED contract limits and budget (trusted
/// engine configuration), the admitted ticket digest (binding measures),
/// the recovered patch (completed operation rows), the latest held
/// findings (the completed review operation row), the re-derived test
/// command (committed registry), and the prior-take counters (stage
/// records).
#[derive(Debug, Clone, PartialEq)]
pub struct FixResumeFacts {
    pub escalated: EvidenceEnvelopeV2,
    pub disposition_digest: String,
    pub granted_review_loops: u32,
    /// Loop limits from the frozen stage contracts — the resume applies
    /// the grant on top of `review_max_loops`.
    pub limits: LoopLimits,
    pub budget_usd: f64,
    pub ticket_digest: String,
    pub test_command_digest: String,
    pub patch_digest: String,
    pub findings_digest: String,
    pub priors: FixResumePriors,
}

/// The fix-resume narration record: the test-resume narration shape plus
/// the granted-review-loops measure, so the chain records BOTH the resume
/// basis and the exact extension before any resumed stage dispatches.
#[must_use]
pub fn fix_resume_narration_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
    granted: u32,
) -> EvidenceEnvelopeV2 {
    let mut envelope = resume_narration_envelope(escalated, disposition_digest);
    if let Some(measures) = envelope.outcome.measures.as_mut() {
        measures.push(granted_review_loops_measure(granted));
    }
    envelope
}

/// The fix-resumed terminal envelope: the escalated terminal's durable
/// facts plus the resumed stage records and the new outcome. Pure function
/// of chain bytes and durable operation rows — replays serialize
/// identically.
///
/// Unlike the deterministic test-only resume, the resumed loop re-runs
/// probabilistic stages, so economics do NOT carry forward unchanged: the
/// new stage records' metered costs add to the prior spend (both durable),
/// and an overshoot past the budget line records the standard
/// budget-overshoot exception exactly like the normal terminal builder.
///
/// A converged resume is accepted under `acceptance-tests` ONLY: the model
/// review issued its own Go under the extended budget and the
/// deterministic test passed, so no human verdict stands in for a stage —
/// the grant itself is narrated by the resume-basis and
/// granted-review-loops measures.
#[must_use]
pub fn fix_resumed_terminal_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
    granted: u32,
    budget_usd: f64,
    stages: &[CompletedStageRecord],
    outcome: &TerminalOutcome,
) -> EvidenceEnvelopeV2 {
    let mut envelope = escalated.clone();
    for stage in stages {
        envelope.stages.push(stage_record(stage));
    }
    let added_cost: f64 = stages
        .iter()
        .flat_map(|stage| stage.invocations.iter())
        .filter_map(|invocation| invocation.cost_usd)
        .sum();
    let model_cost_usd = escalated.economics.model_cost_usd + added_cost;
    let budget_utilization = if budget_usd > 0.0 {
        model_cost_usd / budget_usd
    } else {
        0.0
    };
    envelope.economics.model_cost_usd = model_cost_usd;
    envelope.economics.budget_utilization = budget_utilization;
    let already_recorded = envelope
        .policy
        .exceptions
        .as_ref()
        .is_some_and(|exceptions| {
            exceptions
                .iter()
                .any(|exception| exception.kind == ExceptionKind::BudgetOvershoot)
        });
    if budget_utilization > 1.0 && !already_recorded {
        let at = stages
            .iter()
            .map(|stage| stage.ended_at)
            .max()
            .unwrap_or_default();
        envelope
            .policy
            .exceptions
            .get_or_insert_with(Vec::new)
            .push(PolicyException {
                kind: ExceptionKind::BudgetOvershoot,
                detail: format!(
                    "model spend ${model_cost_usd:.2} exceeded budget ${budget_usd:.2} \
                     (utilization {budget_utilization:.4}); final call completed past \
                     the admission check"
                ),
                at,
            });
    }
    let mut measures = escalated.outcome.measures.clone().unwrap_or_default();
    measures.push(resume_basis_measure(disposition_digest));
    measures.push(granted_review_loops_measure(granted));
    envelope.outcome = match outcome {
        TerminalOutcome::Converged { result_tree_digest } => {
            measures.push(format!("result-tree.v1={result_tree_digest}"));
            EvidenceOutcomeV2 {
                status: OutcomeStatus::Accepted,
                acceptance_basis: Some(vec![AcceptanceBasis::AcceptanceTests]),
                measures: Some(measures),
                escalation: None,
                disposition: None,
            }
        }
        TerminalOutcome::Escalated {
            gate,
            iterations,
            defects,
        } => EvidenceOutcomeV2 {
            status: OutcomeStatus::Escalated,
            acceptance_basis: None,
            measures: Some(measures),
            escalation: Some(EscalationRecordV1 {
                gate: gate.clone(),
                iterations: (*iterations).max(1),
                defects: if defects.is_empty() {
                    vec![format!("escalation-without-named-defects: {gate}")]
                } else {
                    defects.clone()
                },
                disposition: None,
            }),
            disposition: None,
        },
    };
    envelope
}

/// Drives one fix-stage resume (gap #73) to its terminal envelope: the
/// grant narration is appended once, the machine resumes at fix under the
/// EXTENDED review budget with the durable priors restored, and the full
/// loop (fix → review → … → test) runs through the engine's shared stage
/// loop — identical crash-safety boundaries, claims, and publish-admission
/// rules as the normal path. The terminal lands via the latest-keyed
/// idempotent append, so replays converge on identical bytes.
pub async fn run_fix_resume<D, S, B, E>(
    facts: &FixResumeFacts,
    driver: &mut D,
    state: &S,
    blobs: &B,
    evidence: &E,
) -> Result<ExecutionTerminal, EngineError>
where
    D: StageDriver,
    S: StatePort,
    B: BlobPort,
    E: EvidencePort,
{
    let request_id = facts.escalated.request_id;
    let narration = fix_resume_narration_envelope(
        &facts.escalated,
        &facts.disposition_digest,
        facts.granted_review_loops,
    );
    let narration_bytes = serde_json::to_vec(&narration)
        .map_err(|error| EngineError::Protocol(format!("narration serialization: {error}")))?;
    evidence
        .append_narration_once(request_id, &narration_bytes)
        .await
        .map_err(EngineError::Evidence)?;

    let limits = LoopLimits {
        review_max_loops: facts
            .limits
            .review_max_loops
            .saturating_add(facts.granted_review_loops),
        test_max_loops: facts.limits.test_max_loops,
    };
    let (mut machine, directive) = ExecutionMachine::resume_at_fix(
        limits,
        &facts.ticket_digest,
        &facts.test_command_digest,
        &facts.patch_digest,
        &facts.findings_digest,
        facts.priors,
    );
    let mut records: Vec<CompletedStageRecord> = Vec::new();
    let terminal_outcome = drive_machine(
        request_id,
        &mut machine,
        directive,
        &mut records,
        driver,
        state,
        blobs,
    )
    .await?;

    let envelope = fix_resumed_terminal_envelope(
        &facts.escalated,
        &facts.disposition_digest,
        facts.granted_review_loops,
        facts.budget_usd,
        &records,
        &terminal_outcome,
    );
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| EngineError::Protocol(format!("envelope serialization: {error}")))?;
    let (evidence_seq, evidence_hash) = evidence
        .append_latest_idempotent(request_id, &bytes)
        .await
        .map_err(EngineError::Evidence)?;
    Ok(ExecutionTerminal {
        outcome: terminal_outcome,
        envelope: bytes,
        evidence_seq,
        evidence_hash,
    })
}

/// One resumed test dispatch under the engine's exactly-once protocol,
/// mirroring [`super::engine::run_execution`]'s dispatch arm: driver
/// failures and in-doubt rows escalate at the `test` gate with no stage
/// record; completions (including cleanup-failed ones, E-05) carry the
/// durable stage record.
async fn resumed_test_operation<D, S>(
    facts: &ResumeFacts,
    dispatch: &StageDispatch,
    driver: &mut D,
    state: &S,
) -> Result<(TerminalOutcome, Option<CompletedStageRecord>), EngineError>
where
    D: StageDriver,
    S: StatePort,
{
    let request_id = facts.escalated.request_id;
    let input_digests: Vec<String> = dispatch
        .inputs
        .iter()
        .map(|input| input.digest.clone())
        .collect();
    let minted = Uuid::now_v7();
    let dispatched = state
        .insert_dispatched(
            request_id,
            dispatch.stage.as_str(),
            dispatch.attempt as i32,
            minted,
            &input_digests,
        )
        .await?;
    let operation = match dispatched {
        DispatchState::Dispatched { stage_id } => {
            match driver.run_stage(dispatch, stage_id).await {
                Ok(outcome) => {
                    let disposition = if outcome.cleanup_failed {
                        CompletionDisposition::CleanupFailed
                    } else {
                        CompletionDisposition::Completed
                    };
                    let outputs: Vec<OperationOutput> = outcome
                        .artifacts
                        .iter()
                        .map(|artifact| OperationOutput {
                            name: artifact.name.clone(),
                            digest: artifact.digest.clone(),
                        })
                        .collect();
                    let claims = completion_claims(dispatch, &outcome);
                    state
                        .complete_operation(
                            request_id,
                            dispatch.stage.as_str(),
                            dispatch.attempt as i32,
                            outcome.verdict.as_str(),
                            disposition,
                            &outputs,
                            &claims,
                        )
                        .await?;
                    state
                        .completed_operation(
                            request_id,
                            dispatch.stage.as_str(),
                            dispatch.attempt as i32,
                        )
                        .await?
                        .ok_or_else(|| {
                            EngineError::Protocol(
                                "completed operation not readable after completion".to_owned(),
                            )
                        })?
                }
                Err(failure) => {
                    // The row stays dispatched: a replay sees in-doubt and
                    // escalates identically.
                    return Ok((escalated_without_record(dispatch, &failure), None));
                }
            }
        }
        DispatchState::AlreadyCompleted(operation) => operation,
        DispatchState::InDoubt { stage_id } => {
            return Ok((
                TerminalOutcome::Escalated {
                    gate: dispatch.stage.as_str().to_owned(),
                    iterations: dispatch.attempt,
                    defects: vec![format!(
                        "in-doubt-operation: {} attempt {} (stage_id {stage_id}) was \
                         dispatched but never completed; refusing to redispatch",
                        dispatch.stage.as_str(),
                        dispatch.attempt
                    )],
                },
                None,
            ));
        }
    };

    let accounting = driver
        .stage_accounting(dispatch.stage, operation.stage_id)
        .await
        .map_err(|failure| {
            EngineError::Protocol(format!(
                "stage accounting failed: {}: {}",
                failure.taxonomy, failure.detail
            ))
        })?;
    let verdict = parse_verdict(&operation.verdict)?;
    let artifacts: Vec<NamedDigest> = operation
        .outputs
        .iter()
        .map(|output| NamedDigest::new(&output.name, &output.digest))
        .collect();
    let record = CompletedStageRecord {
        stage: dispatch.stage,
        stage_id: operation.stage_id,
        attempt: dispatch.attempt,
        verdict,
        started_at: operation.dispatched_at,
        ended_at: operation.completed_at,
        inputs: dispatch.inputs.clone(),
        artifacts: artifacts.clone(),
        invocations: accounting.invocations,
        performer: accounting.performer,
    };

    if operation.disposition == CompletionDisposition::CleanupFailed {
        // Primary work is persisted and claimed; the request still
        // terminates escalated (E-05).
        return Ok((
            TerminalOutcome::Escalated {
                gate: dispatch.stage.as_str().to_owned(),
                iterations: dispatch.attempt,
                defects: vec![format!(
                    "cleanup-failed: {} attempt {} completed its primary work but \
                     workspace cleanup failed; artifacts are persisted and claimed",
                    dispatch.stage.as_str(),
                    dispatch.attempt
                )],
            },
            Some(record),
        ));
    }

    let outcome = match verdict {
        StageVerdict::Pass => {
            let result_tree = require(&artifacts, RESULT_TREE_ARTIFACT)?;
            TerminalOutcome::Converged {
                result_tree_digest: result_tree,
            }
        }
        StageVerdict::Fail => {
            let report = require(&artifacts, TEST_REPORT_ARTIFACT)?;
            TerminalOutcome::Escalated {
                gate: dispatch.stage.as_str().to_owned(),
                iterations: dispatch.attempt,
                defects: vec![format!(
                    "resumed-test-failure: test attempt {} failed after a HumanVerdict \
                     accept; report {report}",
                    dispatch.attempt
                )],
            }
        }
        other => {
            return Err(EngineError::Machine(MachineError::UnexpectedEvent(
                format!("resumed test completed with verdict {}", other.as_str()),
            )));
        }
    };
    Ok((outcome, Some(record)))
}

fn escalated_without_record(dispatch: &StageDispatch, failure: &DriverFailure) -> TerminalOutcome {
    TerminalOutcome::Escalated {
        gate: dispatch.stage.as_str().to_owned(),
        iterations: dispatch.attempt,
        defects: vec![format!(
            "stage-failure ({}): {}",
            failure.taxonomy, failure.detail
        )],
    }
}

fn require(artifacts: &[NamedDigest], name: &str) -> Result<String, EngineError> {
    artifacts
        .iter()
        .find(|artifact| artifact.name == name)
        .map(|artifact| artifact.digest.clone())
        .ok_or_else(|| {
            EngineError::Machine(MachineError::MissingArtifact {
                stage: "test",
                name: name.to_owned(),
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execution::engine::{DriverStageOutcome, StageAccounting};
    use crate::execution::machine::RESULT_TREE_CLAIM_KEY;
    use crate::execution::persistence::{CompletedOperation, ExecutionStateError, PendingClaim};
    use contracts::{Economics, PolicyRecord, Provenance, RiskTier};
    use std::collections::HashMap;
    use std::sync::Mutex;

    fn digest_of(byte: u8) -> String {
        format!("sha256:{}", format!("{byte:02x}").repeat(32))
    }

    fn escalated_fixture(gate: &str) -> EvidenceEnvelopeV2 {
        EvidenceEnvelopeV2 {
            schema_version: contracts::EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
            request_id: Uuid::now_v7(),
            request_type: EvidenceRequestTypeV1::Execute,
            provenance: Provenance {
                workflow_version: "execution-workflow.v1".to_owned(),
                policy_version: "policy.v1".to_owned(),
                skill_versions: None,
                context_sources: None,
                target_refs: Some(vec![format!("mario-guerra/salsa@{}", "a".repeat(40))]),
            },
            stages: vec![],
            compensations: None,
            checks: None,
            policy: PolicyRecord {
                risk_tier: RiskTier::T2,
                tier_raised: None,
                decisions: vec![],
                exceptions: None,
            },
            economics: Economics {
                model_cost_usd: 0.5,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization: 0.05,
            },
            decisions: None,
            approvals: None,
            consumptions: None,
            pull_request: None,
            release: None,
            outcome: EvidenceOutcomeV2 {
                status: OutcomeStatus::Escalated,
                acceptance_basis: None,
                measures: Some(vec![format!("admission.ticket_digest={}", digest_of(0xb0))]),
                escalation: Some(EscalationRecordV1 {
                    gate: gate.to_owned(),
                    iterations: 1,
                    defects: vec!["review-no-go: unaddressed defect".to_owned()],
                    disposition: None,
                }),
                disposition: None,
            },
        }
    }

    fn facts(gate: &str) -> ResumeFacts {
        ResumeFacts {
            escalated: escalated_fixture(gate),
            disposition_digest: digest_of(0xd0),
            patch_digest: digest_of(0x10),
            test_command_digest: digest_of(0x20),
            attempt: 1,
        }
    }

    // ---------------- eligibility ----------------

    #[test]
    fn pre_test_gates_are_resumable_and_nothing_else_is() {
        for gate in RESUMABLE_GATES {
            assert_eq!(resumable_gate(&escalated_fixture(gate)), Some(gate));
        }
        // Post-test and admission gates never resume.
        assert_eq!(resumable_gate(&escalated_fixture("test")), None);
        assert_eq!(resumable_gate(&escalated_fixture("admission")), None);
        // Non-execute requests never resume.
        let mut plan = escalated_fixture("review");
        plan.request_type = EvidenceRequestTypeV1::Plan;
        assert_eq!(resumable_gate(&plan), None);
        // Non-escalated outcomes never resume.
        let mut accepted = escalated_fixture("review");
        accepted.outcome.status = OutcomeStatus::Accepted;
        assert_eq!(resumable_gate(&accepted), None);
        // Escalated without a diagnosis never resumes.
        let mut bare = escalated_fixture("review");
        bare.outcome.escalation = None;
        assert_eq!(resumable_gate(&bare), None);
    }

    #[test]
    fn next_attempt_is_one_without_prior_tests() {
        assert_eq!(next_test_attempt(&escalated_fixture("review")), 1);
    }

    // ---------------- envelope builders ----------------

    #[test]
    fn narration_carries_the_exact_resume_basis_measure_and_validates() {
        let escalated = escalated_fixture("review");
        let narration = resume_narration_envelope(&escalated, &digest_of(0xd0));
        assert_eq!(narration.outcome.status, OutcomeStatus::Pending);
        assert!(narration.stages.is_empty());
        assert_eq!(narration.request_type, EvidenceRequestTypeV1::Execute);
        assert_eq!(
            narration.outcome.measures,
            Some(vec![format!(
                "resume-basis: HumanVerdict {}",
                digest_of(0xd0)
            )])
        );
        let bytes = serde_json::to_vec(&narration).unwrap();
        evidence::validate_declared(&bytes).expect("narration passes the declared validator");
    }

    fn fixed_time(offset: i64) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::from_timestamp_micros(1_770_000_000_000_000 + offset).unwrap()
    }

    fn test_stage_record(attempt: u32, verdict: StageVerdict) -> CompletedStageRecord {
        CompletedStageRecord {
            stage: ExecStage::Test,
            stage_id: Uuid::now_v7(),
            attempt,
            verdict,
            started_at: fixed_time(0),
            ended_at: fixed_time(1),
            inputs: vec![
                NamedDigest::new("patch", &digest_of(0x10)),
                NamedDigest::new("test-command", &digest_of(0x20)),
            ],
            artifacts: vec![
                NamedDigest::new(TEST_REPORT_ARTIFACT, &digest_of(0x13)),
                NamedDigest::new(RESULT_TREE_ARTIFACT, &digest_of(0x14)),
            ],
            invocations: vec![],
            performer: None,
        }
    }

    #[test]
    fn next_attempt_is_one_past_the_highest_prior_test_attempt() {
        let mut escalated = escalated_fixture("fix");
        escalated
            .stages
            .push(stage_record(&test_stage_record(1, StageVerdict::Fail)));
        escalated
            .stages
            .push(stage_record(&test_stage_record(2, StageVerdict::Fail)));
        assert_eq!(next_test_attempt(&escalated), 3);
    }

    #[test]
    fn resumed_pass_terminal_is_accepted_under_both_bases_and_validates() {
        let escalated = escalated_fixture("review");
        let stage = test_stage_record(1, StageVerdict::Pass);
        let outcome = TerminalOutcome::Converged {
            result_tree_digest: digest_of(0x14),
        };
        let terminal =
            resumed_terminal_envelope(&escalated, &digest_of(0xd0), Some(&stage), &outcome);
        assert_eq!(terminal.outcome.status, OutcomeStatus::Accepted);
        assert_eq!(
            terminal.outcome.acceptance_basis,
            Some(vec![
                AcceptanceBasis::AcceptanceTests,
                AcceptanceBasis::HumanVerdict
            ])
        );
        // Binding measures carry forward, then the resume basis, then the
        // result tree — so publish admission reads the same measures the
        // normal converged path would record.
        assert_eq!(
            terminal.outcome.measures,
            Some(vec![
                format!("admission.ticket_digest={}", digest_of(0xb0)),
                resume_basis_measure(&digest_of(0xd0)),
                format!("result-tree.v1={}", digest_of(0x14)),
            ])
        );
        assert_eq!(terminal.stages.len(), 1);
        let bytes = serde_json::to_vec(&terminal).unwrap();
        evidence::validate_declared(&bytes).expect("accepted terminal passes the validator");
    }

    #[test]
    fn resumed_fail_terminal_escalates_at_the_test_gate_and_validates() {
        let escalated = escalated_fixture("review");
        let stage = test_stage_record(1, StageVerdict::Fail);
        let outcome = TerminalOutcome::Escalated {
            gate: "test".to_owned(),
            iterations: 1,
            defects: vec![format!(
                "resumed-test-failure: test attempt 1 failed after a HumanVerdict accept; \
                 report {}",
                digest_of(0x13)
            )],
        };
        let terminal =
            resumed_terminal_envelope(&escalated, &digest_of(0xd0), Some(&stage), &outcome);
        assert_eq!(terminal.outcome.status, OutcomeStatus::Escalated);
        assert!(terminal.outcome.acceptance_basis.is_none());
        let escalation = terminal.outcome.escalation.as_ref().unwrap();
        assert_eq!(escalation.gate, "test");
        // The test gate is not in RESUMABLE_GATES, so a later accept of
        // this fresh escalation cannot resume again: no loop.
        assert_eq!(resumable_gate(&terminal), None);
        let bytes = serde_json::to_vec(&terminal).unwrap();
        evidence::validate_declared(&bytes).expect("escalated terminal passes the validator");
    }

    // ---------------- protocol fakes ----------------

    #[derive(Default)]
    struct FakeState {
        operations: Mutex<HashMap<(String, i32), FakeOperation>>,
        claims: Mutex<HashMap<String, String>>,
    }

    #[derive(Clone)]
    struct FakeOperation {
        stage_id: Uuid,
        completed: Option<CompletedOperation>,
    }

    impl FakeState {
        fn claim_inner(
            claims: &mut HashMap<String, String>,
            key: &str,
            digest: &str,
        ) -> Result<(), ExecutionStateError> {
            if let Some(existing) = claims.get(key) {
                if existing == digest {
                    return Ok(());
                }
                return Err(ExecutionStateError::Claim(
                    crate::execution::persistence::ClaimError::DigestMismatch {
                        key: key.to_owned(),
                        existing_digest: existing.clone(),
                        attempted_digest: digest.to_owned(),
                    },
                ));
            }
            claims.insert(key.to_owned(), digest.to_owned());
            Ok(())
        }

        fn seed_completed(&self, attempt: i32, verdict: &str, outputs: &[(&str, u8)]) {
            self.operations.lock().unwrap().insert(
                ("test".to_owned(), attempt),
                FakeOperation {
                    stage_id: Uuid::now_v7(),
                    completed: Some(CompletedOperation {
                        stage_id: Uuid::now_v7(),
                        verdict: verdict.to_owned(),
                        disposition: CompletionDisposition::Completed,
                        outputs: outputs
                            .iter()
                            .map(|(name, byte)| OperationOutput {
                                name: (*name).to_owned(),
                                digest: digest_of(*byte),
                            })
                            .collect(),
                        dispatched_at: fixed_time(0),
                        completed_at: fixed_time(1),
                    }),
                },
            );
        }
    }

    impl crate::execution::engine::StatePort for FakeState {
        async fn insert_dispatched(
            &self,
            _request_id: Uuid,
            stage_name: &str,
            attempt: i32,
            stage_id: Uuid,
            _input_digests: &[String],
        ) -> Result<DispatchState, ExecutionStateError> {
            let mut operations = self.operations.lock().unwrap();
            if let Some(existing) = operations.get(&(stage_name.to_owned(), attempt)) {
                return Ok(match &existing.completed {
                    Some(op) => DispatchState::AlreadyCompleted(op.clone()),
                    None => DispatchState::InDoubt {
                        stage_id: existing.stage_id,
                    },
                });
            }
            operations.insert(
                (stage_name.to_owned(), attempt),
                FakeOperation {
                    stage_id,
                    completed: None,
                },
            );
            Ok(DispatchState::Dispatched { stage_id })
        }

        async fn complete_operation(
            &self,
            _request_id: Uuid,
            stage_name: &str,
            attempt: i32,
            verdict: &str,
            disposition: CompletionDisposition,
            outputs: &[OperationOutput],
            claims: &[PendingClaim],
        ) -> Result<(), ExecutionStateError> {
            let mut claim_map = self.claims.lock().unwrap();
            let mut scratch = claim_map.clone();
            for claim in claims {
                Self::claim_inner(&mut scratch, &claim.key, &claim.digest)?;
            }
            *claim_map = scratch;
            drop(claim_map);
            let mut operations = self.operations.lock().unwrap();
            let entry = operations
                .get_mut(&(stage_name.to_owned(), attempt))
                .expect("completion of a dispatched operation");
            entry.completed = Some(CompletedOperation {
                stage_id: entry.stage_id,
                verdict: verdict.to_owned(),
                disposition,
                outputs: outputs.to_vec(),
                dispatched_at: fixed_time(0),
                completed_at: fixed_time(1),
            });
            Ok(())
        }

        async fn completed_operation(
            &self,
            _request_id: Uuid,
            stage_name: &str,
            attempt: i32,
        ) -> Result<Option<CompletedOperation>, ExecutionStateError> {
            Ok(self
                .operations
                .lock()
                .unwrap()
                .get(&(stage_name.to_owned(), attempt))
                .and_then(|operation| operation.completed.clone()))
        }

        async fn claim(
            &self,
            _request_id: Uuid,
            key: &str,
            digest: &str,
        ) -> Result<(), ExecutionStateError> {
            Self::claim_inner(&mut self.claims.lock().unwrap(), key, digest)
        }
    }

    /// Validates every append with the production declared validator,
    /// dedupes narrations byte-identically, and keeps the first terminal.
    #[derive(Default)]
    struct FakeEvidence {
        narrations: Mutex<Vec<Vec<u8>>>,
        terminal: Mutex<Option<Vec<u8>>>,
    }

    impl EvidencePort for FakeEvidence {
        async fn append_idempotent(
            &self,
            _request_id: Uuid,
            _envelope: &[u8],
        ) -> Result<(i64, String), String> {
            unreachable!("the resume path never uses the first-record-keyed append");
        }

        async fn append_latest_idempotent(
            &self,
            _request_id: Uuid,
            envelope: &[u8],
        ) -> Result<(i64, String), String> {
            evidence::validate_declared(envelope).map_err(|error| error.to_string())?;
            let mut slot = self.terminal.lock().unwrap();
            if let Some(existing) = slot.as_ref() {
                if existing != envelope {
                    return Err("latest record differs".to_owned());
                }
            } else {
                *slot = Some(envelope.to_vec());
            }
            Ok((3, "hash".to_owned()))
        }

        async fn append_narration_once(
            &self,
            _request_id: Uuid,
            envelope: &[u8],
        ) -> Result<(), String> {
            evidence::validate_declared(envelope).map_err(|error| error.to_string())?;
            let mut narrations = self.narrations.lock().unwrap();
            if !narrations.iter().any(|existing| existing == envelope) {
                narrations.push(envelope.to_vec());
            }
            Ok(())
        }
    }

    struct ScriptedDriver {
        script: Vec<Result<DriverStageOutcome, DriverFailure>>,
        log: Vec<(ExecStage, u32)>,
    }

    impl ScriptedDriver {
        fn new(script: Vec<Result<DriverStageOutcome, DriverFailure>>) -> Self {
            Self {
                script,
                log: Vec::new(),
            }
        }
    }

    fn ok_outcome(
        verdict: StageVerdict,
        artifacts: &[(&str, u8)],
    ) -> Result<DriverStageOutcome, DriverFailure> {
        Ok(DriverStageOutcome {
            verdict,
            artifacts: artifacts
                .iter()
                .map(|(name, byte)| NamedDigest::new(name, &digest_of(*byte)))
                .collect(),
            cleanup_failed: false,
        })
    }

    impl StageDriver for ScriptedDriver {
        async fn run_stage(
            &mut self,
            dispatch: &StageDispatch,
            _stage_id: Uuid,
        ) -> Result<DriverStageOutcome, DriverFailure> {
            self.log.push((dispatch.stage, dispatch.attempt));
            if self.script.is_empty() {
                panic!("driver invoked beyond its script: {:?}", dispatch.stage);
            }
            self.script.remove(0)
        }

        async fn stage_accounting(
            &mut self,
            stage: ExecStage,
            _stage_id: Uuid,
        ) -> Result<StageAccounting, DriverFailure> {
            // Deterministic test stages carry no invocations; probabilistic
            // stages (resumed fix/review) must record one to validate.
            if stage == ExecStage::Test {
                return Ok(StageAccounting::default());
            }
            Ok(StageAccounting {
                performer: Some("route:standard".to_owned()),
                invocations: vec![model_invocation(0.25)],
            })
        }
    }

    // ---------------- resume protocol ----------------

    #[tokio::test]
    async fn resumed_pass_mints_the_result_tree_claim_and_converges() {
        let facts = facts("review");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![ok_outcome(
            StageVerdict::Pass,
            &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
        )]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        assert_eq!(driver.log, vec![(ExecStage::Test, 1)]);
        // The standard completion rule minted the publish-admission claim.
        let claims = state.claims.lock().unwrap();
        assert_eq!(claims.get(RESULT_TREE_CLAIM_KEY), Some(&digest_of(0x14)));
        // The narration landed before the terminal.
        assert_eq!(evidence_port.narrations.lock().unwrap().len(), 1);
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
    }

    #[tokio::test]
    async fn resumed_fail_escalates_at_the_test_gate_without_a_claim() {
        let facts = facts("code");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![ok_outcome(
            StageVerdict::Fail,
            &[(TEST_REPORT_ARTIFACT, 0x13)],
        )]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        let TerminalOutcome::Escalated { gate, defects, .. } = &terminal.outcome else {
            panic!("expected escalation, got {:?}", terminal.outcome);
        };
        assert_eq!(gate, "test");
        assert!(
            defects[0].starts_with("resumed-test-failure:"),
            "{defects:?}"
        );
        assert!(
            !state
                .claims
                .lock()
                .unwrap()
                .contains_key(RESULT_TREE_CLAIM_KEY),
            "a failing resumed test must not mint the publish claim"
        );
    }

    #[tokio::test]
    async fn replay_converges_from_the_completed_operation_without_the_driver() {
        let facts = facts("review");
        let state = FakeState::default();
        state.seed_completed(
            1,
            "pass",
            &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
        );
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        assert!(driver.log.is_empty(), "replay must not redispatch");
    }

    #[tokio::test]
    async fn in_doubt_dispatch_escalates_without_redispatching() {
        let facts = facts("review");
        let state = FakeState::default();
        // A dispatched-but-never-completed row from a crashed prior run.
        state.operations.lock().unwrap().insert(
            ("test".to_owned(), 1),
            FakeOperation {
                stage_id: Uuid::now_v7(),
                completed: None,
            },
        );
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        let TerminalOutcome::Escalated { gate, defects, .. } = &terminal.outcome else {
            panic!("expected escalation, got {:?}", terminal.outcome);
        };
        assert_eq!(gate, "test");
        assert!(defects[0].starts_with("in-doubt-operation:"), "{defects:?}");
        assert!(driver.log.is_empty());
    }

    #[tokio::test]
    async fn driver_failure_escalates_at_the_test_gate_without_a_stage_record() {
        let facts = facts("fix");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![Err(DriverFailure {
            taxonomy: "sandbox".to_owned(),
            detail: "container died".to_owned(),
        })]);
        let terminal = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .unwrap();
        let TerminalOutcome::Escalated { gate, defects, .. } = &terminal.outcome else {
            panic!("expected escalation, got {:?}", terminal.outcome);
        };
        assert_eq!(gate, "test");
        assert!(
            defects[0].starts_with("stage-failure (sandbox):"),
            "{defects:?}"
        );
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        assert!(
            envelope.stages.is_empty(),
            "a failed dispatch leaves no completed stage to record"
        );
    }

    #[tokio::test]
    async fn passing_without_a_result_tree_is_a_protocol_error() {
        let facts = facts("review");
        let state = FakeState::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![ok_outcome(
            StageVerdict::Pass,
            &[(TEST_REPORT_ARTIFACT, 0x13)],
        )]);
        let error = run_test_resume(&facts, &mut driver, &state, &evidence_port)
            .await
            .expect_err("a pass without result-tree.v1 must not converge");
        assert!(error.to_string().contains("result-tree.v1"), "{error}");
    }

    // ---------------- fix-stage resume (gap #73) ----------------

    use stage_runner::execution::PATCH_ARTIFACT;

    fn model_invocation(cost: f64) -> contracts::ModelInvocation {
        contracts::ModelInvocation {
            provider: "example".to_owned(),
            model: "m".to_owned(),
            input_tokens: 1,
            cached_input_tokens: None,
            output_tokens: 1,
            cost_usd: Some(cost),
            accounting: contracts::Accounting::GatewayMetered,
            imputation_method: None,
        }
    }

    fn probabilistic_record(
        stage: ExecStage,
        attempt: u32,
        verdict: StageVerdict,
        artifact: (&str, u8),
    ) -> CompletedStageRecord {
        CompletedStageRecord {
            stage,
            stage_id: Uuid::now_v7(),
            attempt,
            verdict,
            started_at: fixed_time(0),
            ended_at: fixed_time(1),
            inputs: vec![NamedDigest::new("ticket", &digest_of(0xb0))],
            artifacts: vec![NamedDigest::new(artifact.0, &digest_of(artifact.1))],
            invocations: vec![model_invocation(0.05)],
            performer: Some("route:standard".to_owned()),
        }
    }

    /// A review-hold-exhaustion escalation after code → (review hold →
    /// fix) × 2 → review hold: three holds, two fixes, latest findings
    /// digest 0x2f.
    fn exhaustion_fixture() -> EvidenceEnvelopeV2 {
        let mut escalated = escalated_fixture("review");
        escalated.outcome.escalation = Some(EscalationRecordV1 {
            gate: "review".to_owned(),
            iterations: 3,
            defects: vec![format!(
                "review-hold-exhaustion: review held 3 times; latest findings {}",
                digest_of(0x2f)
            )],
            disposition: None,
        });
        escalated.stages = vec![
            stage_record(&probabilistic_record(
                ExecStage::Code,
                1,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x10),
            )),
            stage_record(&probabilistic_record(
                ExecStage::Review,
                1,
                StageVerdict::Hold,
                (REVIEW_FINDINGS_ARTIFACT, 0x21),
            )),
            stage_record(&probabilistic_record(
                ExecStage::Fix,
                1,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x30),
            )),
            stage_record(&probabilistic_record(
                ExecStage::Review,
                2,
                StageVerdict::Hold,
                (REVIEW_FINDINGS_ARTIFACT, 0x22),
            )),
            stage_record(&probabilistic_record(
                ExecStage::Fix,
                2,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x31),
            )),
            stage_record(&probabilistic_record(
                ExecStage::Review,
                3,
                StageVerdict::Hold,
                (REVIEW_FINDINGS_ARTIFACT, 0x2f),
            )),
        ];
        escalated
    }

    fn fix_facts(granted: u32) -> FixResumeFacts {
        let escalated = exhaustion_fixture();
        let priors = fix_resume_priors(&escalated).expect("fixture priors derive");
        FixResumeFacts {
            escalated,
            disposition_digest: digest_of(0xd0),
            granted_review_loops: granted,
            limits: LoopLimits {
                review_max_loops: 3,
                test_max_loops: 2,
            },
            budget_usd: 10.0,
            ticket_digest: digest_of(0xb0),
            test_command_digest: digest_of(0x20),
            patch_digest: digest_of(0x31),
            findings_digest: digest_of(0x2f),
            priors,
        }
    }

    /// Insert-only CAS fake for the shared stage loop's blob port.
    #[derive(Default)]
    struct FakeBlobs {
        blobs: Mutex<HashMap<String, Vec<u8>>>,
    }

    impl crate::execution::engine::BlobPort for FakeBlobs {
        async fn get(&self, digest: &str) -> Result<Option<Vec<u8>>, String> {
            Ok(self.blobs.lock().unwrap().get(digest).cloned())
        }

        async fn put(&self, bytes: &[u8], _media_type: &str) -> Result<String, String> {
            let digest = artifact_store::digest(bytes);
            self.blobs
                .lock()
                .unwrap()
                .insert(digest.clone(), bytes.to_vec());
            Ok(digest)
        }
    }

    #[test]
    fn grant_measure_grammar_is_exact() {
        assert_eq!(granted_review_loops_measure(1), "granted-review-loops: 1");
        assert_eq!(granted_review_loops_measure(3), "granted-review-loops: 3");
    }

    #[test]
    fn grant_bounds_refuse_zero_and_above_three() {
        assert!(validate_granted_review_loops(0).is_err());
        assert!(validate_granted_review_loops(4).is_err());
        for granted in 1..=MAX_GRANTED_REVIEW_LOOPS {
            assert!(validate_granted_review_loops(granted).is_ok());
        }
    }

    #[test]
    fn only_review_hold_exhaustion_at_the_review_gate_is_grantable() {
        assert!(grantable_review_exhaustion(&exhaustion_fixture()));
        // A review escalation without the exhaustion marker refuses.
        assert!(!grantable_review_exhaustion(&escalated_fixture("review")));
        // The exhaustion marker at any other gate refuses.
        let mut wrong_gate = exhaustion_fixture();
        wrong_gate.outcome.escalation.as_mut().unwrap().gate = "fix".to_owned();
        assert!(!grantable_review_exhaustion(&wrong_gate));
        // Non-escalated and non-execute envelopes refuse via resumable_gate.
        let mut accepted = exhaustion_fixture();
        accepted.outcome.status = OutcomeStatus::Accepted;
        assert!(!grantable_review_exhaustion(&accepted));
    }

    #[test]
    fn grant_detection_reads_the_recorded_measures() {
        let narration = fix_resume_narration_envelope(&exhaustion_fixture(), &digest_of(0xd0), 2);
        assert!(carries_review_loop_grant(&narration));
        assert_eq!(recorded_review_loop_grant(&narration), Some(2));
        assert_eq!(
            cited_disposition_digest(&narration),
            Some(digest_of(0xd0)),
            "without a disposition record the resume-basis measure cites the digest"
        );
        // A resolution record cites its disposition artifact directly.
        let mut resolution = exhaustion_fixture();
        resolution.outcome.disposition = Some(contracts::DispositionResolutionV2 {
            artifact_digest: digest_of(0xd1),
            author: "operator/mario".to_owned(),
            resolves_evidence_seq: 1,
            resolves_record_hash: "hash".to_owned(),
        });
        assert_eq!(cited_disposition_digest(&resolution), Some(digest_of(0xd1)));
        assert!(!carries_review_loop_grant(&exhaustion_fixture()));
        assert_eq!(recorded_review_loop_grant(&exhaustion_fixture()), None);
    }

    #[test]
    fn resume_request_tolerates_an_absent_grant_and_denies_unknown_fields() {
        let request_id = Uuid::now_v7();
        let bare = format!(
            r#"{{"request_id":"{request_id}","disposition_digest":"{}"}}"#,
            digest_of(0xd0)
        );
        let parsed: ExecutionResumeRequest = serde_json::from_str(&bare).unwrap();
        assert_eq!(parsed.granted_review_loops, None);
        assert!(
            !serde_json::to_string(&parsed)
                .unwrap()
                .contains("granted_review_loops"),
            "an absent grant serializes to the pre-grant request bytes"
        );
        let unknown = format!(
            r#"{{"request_id":"{request_id}","disposition_digest":"{}","surprise":1}}"#,
            digest_of(0xd0)
        );
        assert!(serde_json::from_str::<ExecutionResumeRequest>(&unknown).is_err());
    }

    #[test]
    fn priors_derive_from_the_escalated_stage_records() {
        let escalated = exhaustion_fixture();
        assert_eq!(
            fix_resume_priors(&escalated).unwrap(),
            FixResumePriors {
                review_holds: 3,
                test_fails: 0,
                code_attempts: 1,
                review_attempts: 3,
                fix_attempts: 2,
                test_attempts: 0,
            }
        );
        assert_eq!(latest_held_review_attempt(&escalated).unwrap(), 3);
        assert!(latest_held_review_attempt(&escalated_fixture("code")).is_err());
        assert_eq!(admitted_ticket_digest(&escalated).unwrap(), digest_of(0xb0));
    }

    #[test]
    fn fix_narration_carries_both_measures_exactly_and_validates() {
        let escalated = exhaustion_fixture();
        let narration = fix_resume_narration_envelope(&escalated, &digest_of(0xd0), 2);
        assert_eq!(narration.outcome.status, OutcomeStatus::Pending);
        assert!(narration.stages.is_empty());
        assert_eq!(
            narration.outcome.measures,
            Some(vec![
                format!("resume-basis: HumanVerdict {}", digest_of(0xd0)),
                "granted-review-loops: 2".to_owned(),
            ])
        );
        let bytes = serde_json::to_vec(&narration).unwrap();
        evidence::validate_declared(&bytes).expect("fix narration passes the declared validator");
        // Replay determinism: a second construction serializes identically.
        let again = serde_json::to_vec(&fix_resume_narration_envelope(
            &escalated,
            &digest_of(0xd0),
            2,
        ))
        .unwrap();
        assert_eq!(bytes, again);
    }

    #[test]
    fn fix_resumed_converged_terminal_recomputes_economics_and_validates() {
        let escalated = exhaustion_fixture();
        let stages = vec![
            probabilistic_record(
                ExecStage::Fix,
                3,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x40),
            ),
            probabilistic_record(
                ExecStage::Review,
                4,
                StageVerdict::Go,
                (REVIEW_FINDINGS_ARTIFACT, 0x41),
            ),
            test_stage_record(1, StageVerdict::Pass),
        ];
        let outcome = TerminalOutcome::Converged {
            result_tree_digest: digest_of(0x14),
        };
        let terminal =
            fix_resumed_terminal_envelope(&escalated, &digest_of(0xd0), 1, 10.0, &stages, &outcome);
        assert_eq!(terminal.outcome.status, OutcomeStatus::Accepted);
        // The model review issued its own Go under the extended budget, so
        // acceptance rests on the tests alone — the grant is narrated by
        // the measures, not by a human-verdict basis.
        assert_eq!(
            terminal.outcome.acceptance_basis,
            Some(vec![AcceptanceBasis::AcceptanceTests])
        );
        assert_eq!(
            terminal.outcome.measures,
            Some(vec![
                format!("admission.ticket_digest={}", digest_of(0xb0)),
                resume_basis_measure(&digest_of(0xd0)),
                granted_review_loops_measure(1),
                format!("result-tree.v1={}", digest_of(0x14)),
            ])
        );
        assert_eq!(terminal.stages.len(), escalated.stages.len() + 3);
        // Resumed fix + review each metered 0.05 on top of the prior 0.5.
        assert!((terminal.economics.model_cost_usd - 0.6).abs() < 1e-9);
        assert!((terminal.economics.budget_utilization - 0.06).abs() < 1e-9);
        assert!(terminal.policy.exceptions.is_none());
        let bytes = serde_json::to_vec(&terminal).unwrap();
        evidence::validate_declared(&bytes).expect("converged fix terminal passes the validator");
        // Replay determinism: a second construction serializes identically.
        let again = serde_json::to_vec(&fix_resumed_terminal_envelope(
            &escalated,
            &digest_of(0xd0),
            1,
            10.0,
            &stages,
            &outcome,
        ))
        .unwrap();
        assert_eq!(bytes, again);
    }

    #[test]
    fn fix_resumed_overshoot_records_the_budget_exception() {
        let escalated = exhaustion_fixture();
        let stages = vec![probabilistic_record(
            ExecStage::Fix,
            3,
            StageVerdict::Report,
            (PATCH_ARTIFACT, 0x40),
        )];
        let outcome = TerminalOutcome::Escalated {
            gate: "review".to_owned(),
            iterations: 4,
            defects: vec![format!(
                "review-hold-exhaustion: review held 4 times; latest findings {}",
                digest_of(0x41)
            )],
        };
        // Prior spend 0.5 + 0.05 against a 0.4 budget: utilization 1.375.
        let terminal =
            fix_resumed_terminal_envelope(&escalated, &digest_of(0xd0), 1, 0.4, &stages, &outcome);
        let exceptions = terminal.policy.exceptions.as_ref().unwrap();
        assert_eq!(exceptions.len(), 1);
        assert_eq!(exceptions[0].kind, ExceptionKind::BudgetOvershoot);
        let bytes = serde_json::to_vec(&terminal).unwrap();
        evidence::validate_declared(&bytes).expect("overshoot terminal passes the validator");
    }

    #[tokio::test]
    async fn grant_extends_the_budget_and_reenters_at_fix() {
        let facts = fix_facts(1);
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x40)]),
            ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x41)]),
            ok_outcome(
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
            ),
        ]);
        let terminal = run_fix_resume(&facts, &mut driver, &state, &blobs, &evidence_port)
            .await
            .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        // The take resumes where it stopped: fix attempt 3, review attempt
        // 4 (the granted loop), then the first test attempt.
        assert_eq!(
            driver.log,
            vec![
                (ExecStage::Fix, 3),
                (ExecStage::Review, 4),
                (ExecStage::Test, 1)
            ]
        );
        let claims = state.claims.lock().unwrap();
        assert_eq!(claims.get(RESULT_TREE_CLAIM_KEY), Some(&digest_of(0x14)));
        assert_eq!(evidence_port.narrations.lock().unwrap().len(), 1);
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
        assert_eq!(
            envelope.outcome.acceptance_basis,
            Some(vec![AcceptanceBasis::AcceptanceTests])
        );
    }

    #[tokio::test]
    async fn exhaustion_under_the_extended_budget_escalates_fresh_and_marks_the_grant_spent() {
        let facts = fix_facts(1);
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x40)]),
            ok_outcome(StageVerdict::Hold, &[(REVIEW_FINDINGS_ARTIFACT, 0x41)]),
        ]);
        let terminal = run_fix_resume(&facts, &mut driver, &state, &blobs, &evidence_port)
            .await
            .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Escalated {
                gate: "review".to_owned(),
                iterations: 4,
                defects: vec![format!(
                    "review-hold-exhaustion: review held 4 times; latest findings {}",
                    digest_of(0x41)
                )],
            },
            "the standard defect grammar, escalated fresh under the extended budget"
        );
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        // The fresh exhaustion is shaped like a grantable escalation, but
        // the grant measure it carries marks the one-time grant consumed —
        // the resolve path refuses a second grant on that evidence.
        assert!(grantable_review_exhaustion(&envelope));
        assert!(carries_review_loop_grant(&envelope));
        assert_eq!(recorded_review_loop_grant(&envelope), Some(1));
        assert_eq!(cited_disposition_digest(&envelope), Some(digest_of(0xd0)));
    }

    #[tokio::test]
    async fn fix_resume_replays_converge_on_identical_terminal_bytes() {
        let facts = fix_facts(2);
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let script = || {
            vec![
                ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x40)]),
                ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x41)]),
                ok_outcome(
                    StageVerdict::Pass,
                    &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
                ),
            ]
        };
        let mut driver = ScriptedDriver::new(script());
        let first = run_fix_resume(&facts, &mut driver, &state, &blobs, &evidence_port)
            .await
            .unwrap();
        // The replay re-reads every completed operation row: the driver is
        // never invoked again and the terminal bytes are identical, so the
        // latest-keyed idempotent append accepts them.
        let mut idle_driver = ScriptedDriver::new(vec![]);
        let replay = run_fix_resume(&facts, &mut idle_driver, &state, &blobs, &evidence_port)
            .await
            .unwrap();
        assert!(idle_driver.log.is_empty(), "replay must not redispatch");
        assert_eq!(first.envelope, replay.envelope);
        assert_eq!(evidence_port.narrations.lock().unwrap().len(), 1);
    }
}
