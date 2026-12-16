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
//! uses — so `mambo publish` admits the candidate with no admission-rule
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
//!
//! Grants are consumed by USE, not by arming (gap #79): the escalated
//! terminal of a grant-carrying resumed run records how many granted
//! loops actually reached a probabilistic invocation
//! ([`exercised_review_loops_measure`], derived purely from durable stage
//! records and the terminal outcome). A grant whose terminal records ZERO
//! exercised loops — provable because every defect names a pre-invocation
//! refusal ([`pre_invocation_defect`]) — was never used: accepting that
//! follow-up escalation re-submits the RECORDED grant to a fresh,
//! deterministically keyed resume instance ([`rearm_resume_workflow_key`])
//! without requiring a new flag. Fail-closed boundaries:
//! - Any terminal whose exercise count is uncertain (no measure — every
//!   pre-existing record — an in-doubt dispatch, or a non-pre-invocation
//!   failure) counts as consumed, exactly as before this measure existed.
//! - Once any granted loop ran, the grant is spent
//!   ([`review_loop_grant_spent`]); a re-arm re-submits the SAME recorded
//!   N — it never increases [`MAX_GRANTED_REVIEW_LOOPS`] and never stacks.
//!
//! The review-budget resume (gap #88) is the third flavor: when a review
//! stage itself died on its own turn or wall-time cap, the work product
//! exists and only the judgment is missing, so an accept WITH a
//! review-budget grant resumes the SAME take at the REVIEW stage over the
//! same pinned artifacts and the same fix output, with the review stage's
//! turn and wall-time caps extended by the fixed, non-configurable
//! [`REVIEW_BUDGET_EXTENSION_LABEL`] factor
//! ([`extended_review_cap`] — the driver's concern; the LOOP budgets are
//! untouched). Its fail-closed boundaries:
//! - The grant applies ONLY to escalated execute terminals at the `review`
//!   gate whose defects carry a review-stage budget-stop taxonomy and NO
//!   review-hold-exhaustion marker ([`grantable_review_budget_exhaustion`]).
//!   Dispatch-time refusals (admission, first-call, daily ceiling) stay
//!   never re-armable, and a code- or fix-stage budget death escalates at
//!   its own gate and refuses here.
//! - One budget grant per request, consumed by ARMING
//!   ([`review_budget_grant_spent`]): if the extended review dies on
//!   budget again, the escalation re-fires and is NOT grantable again.
//!   The cap is INDEPENDENT of the review-loop grant's — a request may
//!   receive at most one of each, and the two refusals fire on their own
//!   evidence.

use contracts::{
    AcceptanceBasis, CheckResultValue, EscalationRecordV1, EvidenceEnvelopeV2, EvidenceOutcomeV2,
    EvidenceRequestTypeV1, ExceptionKind, OutcomeStatus, PolicyException, StageNameV1,
    StageVerdict,
};
use stage_runner::execution::{RESULT_TREE_ARTIFACT, TEST_REPORT_ARTIFACT, VERIFY_REPORT_ARTIFACT};

/// Re-exported for resolve-path callers that pre-check the durable
/// findings artifact without depending on the stage runner directly.
pub use stage_runner::execution::REVIEW_FINDINGS_ARTIFACT;
use uuid::Uuid;

use super::{
    engine::{
        BlobPort, DriverFailure, EngineError, EvidencePort, ExecutionTerminal, StageDriver,
        StatePort, TestBarInputs, VerifyReceipt, completion_claims, drive_machine, measures_claim,
        parse_verdict, recorded_stage_measures,
    },
    machine::{
        CompletedStageRecord, ExecStage, ExecutionMachine, FIX_PROVENANCE_MEASURE_PREFIX,
        FixProvenance, FixResumePriors, LoopLimits, MachineError, NamedDigest,
        PROBE_FIDELITY_RECHECK_CLASS, REVIEW_DISPATCH_CLASS_MEASURE_PREFIX, StageDispatch,
        TerminalOutcome, derived_fix_provenance, extend_runner_measures, fix_provenance_measure,
        probe_fidelity_recheck_measures, stage_record, verify_check,
    },
    persistence::{CompletionDisposition, DispatchState, OperationOutput},
};
use std::collections::{BTreeMap, BTreeSet};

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

/// The defect marker a test-fail-exhaustion escalation carries (the
/// machine's standard grammar: `test-fail-exhaustion: test failed N
/// times; latest report <digest>`).
pub const TEST_FAIL_EXHAUSTION_MARKER: &str = "test-fail-exhaustion:";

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

/// The exact review-budget grant-measure grammar (gap #88):
/// `granted-review-budget: 1.5x` — the same `<name>: <value>` shape as
/// the `granted-review-loops` measure it mirrors.
pub const GRANTED_REVIEW_BUDGET_PREFIX: &str = "granted-review-budget: ";

/// The FIXED, non-configurable review-budget extension factor label (v1):
/// the resumed review stage runs under its contract turn and wall-time
/// caps extended by exactly this factor. Fail-closed: no operator-chosen
/// value exists, so no record can name one.
pub const REVIEW_BUDGET_EXTENSION_LABEL: &str = "1.5x";

/// The granted-review-budget measure recording the operator's extension.
#[must_use]
pub fn granted_review_budget_measure() -> String {
    format!("{GRANTED_REVIEW_BUDGET_PREFIX}{REVIEW_BUDGET_EXTENSION_LABEL}")
}

/// One stage cap extended by the fixed 1.5x review-budget factor, in
/// saturating integer arithmetic (`cap + cap / 2` — exact for even caps,
/// floor otherwise, never overflowing).
#[must_use]
pub const fn extended_review_cap(cap: u64) -> u64 {
    cap.saturating_add(cap / 2)
}

/// The durable resume request `mambo escalation resolve` submits to the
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
    /// Review-budget extension (gap #88): when true, the workflow resumes
    /// the take at the REVIEW stage with the review contract's turn and
    /// wall-time caps extended by the fixed
    /// [`REVIEW_BUDGET_EXTENSION_LABEL`] factor instead of dispatching the
    /// test stage. Absent (false) for every other resume flavor; mutually
    /// exclusive with `granted_review_loops`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub granted_review_budget: bool,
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

/// Failure taxonomies a review-budget grant (gap #88) applies to: the
/// review stage itself died on its own turn or wall-time cap, so the work
/// product exists and only the judgment is missing. Dispatch-time
/// refusals (admission, first-call, daily ceiling) stay never re-armable
/// — they are a different subject entirely — and every other taxonomy is
/// not a budget death at all.
const REVIEW_BUDGET_STOP_TAXONOMIES: [stage_runner::FailureTaxonomy; 2] = [
    stage_runner::FailureTaxonomy::BudgetTurnCap,
    stage_runner::FailureTaxonomy::BudgetWallTimeCap,
];

/// True when a defect names a stage failure whose taxonomy is a
/// review-budget-grantable budget stop (`BudgetTurnCap` or
/// `BudgetWallTimeCap`), compared case-insensitively against the Debug
/// tokens the engine renders. Fail-closed: admission refusals, the daily
/// ceiling, tooling failures, in-doubt markers, and free text all refuse.
#[must_use]
pub fn review_budget_stop_defect(defect: &str) -> bool {
    let Some(rest) = defect.strip_prefix(STAGE_FAILURE_PREFIX) else {
        return false;
    };
    let Some((token, _)) = rest.split_once(')') else {
        return false;
    };
    REVIEW_BUDGET_STOP_TAXONOMIES
        .iter()
        .any(|class| token.eq_ignore_ascii_case(&format!("{class:?}")))
}

/// True when the envelope is an escalated execute terminal at the `review`
/// gate whose defects carry a review-stage budget-stop taxonomy
/// ([`review_budget_stop_defect`]) and NO review-hold-exhaustion marker —
/// the ONLY escalation a review-budget grant (gap #88) applies to. The
/// gate check pins the failing stage: a code- or fix-stage budget death
/// escalates at its own gate and refuses here. Fail-closed.
#[must_use]
pub fn grantable_review_budget_exhaustion(envelope: &EvidenceEnvelopeV2) -> bool {
    resumable_gate(envelope) == Some("review")
        && envelope
            .outcome
            .escalation
            .as_ref()
            .is_some_and(|escalation| {
                !escalation
                    .defects
                    .iter()
                    .any(|defect| defect.starts_with(REVIEW_HOLD_EXHAUSTION_MARKER))
                    && escalation
                        .defects
                        .iter()
                        .any(|defect| review_budget_stop_defect(defect))
            })
}

/// True when the envelope's outcome measures carry a granted-review-budget
/// measure — the one-budget-grant-per-request guard's detection predicate.
#[must_use]
pub fn carries_review_budget_grant(envelope: &EvidenceEnvelopeV2) -> bool {
    envelope.outcome.measures.as_ref().is_some_and(|measures| {
        measures
            .iter()
            .any(|measure| measure.starts_with(GRANTED_REVIEW_BUDGET_PREFIX))
    })
}

/// One review-budget grant per request (gap #88), consumed by ARMING: the
/// moment any record carries the measure, the grant is spent — if the
/// extended review dies on budget again, the escalation re-fires and is
/// NOT grantable again (no exercised-count semantics, unlike the gap #79
/// review-loop grant: the extended review provably invoked the model or it
/// could not have exhausted the extended cap). Independent of the
/// review-loop grant: each is capped at one per request on its own
/// measure, so the two refusals fire on their own evidence.
/// `ignore_disposition` excludes records citing the caller's own
/// disposition, so a resume replay never reads its own appends as a
/// foreign grant.
pub fn review_budget_grant_spent<'a>(
    envelopes: impl Iterator<Item = &'a EvidenceEnvelopeV2>,
    ignore_disposition: Option<&str>,
) -> bool {
    envelopes
        .filter(|envelope| carries_review_budget_grant(envelope))
        .any(|envelope| match ignore_disposition {
            Some(ignored) => cited_disposition_digest(envelope).as_deref() != Some(ignored),
            None => true,
        })
}

/// The Restate workflow key of a review-budget resume (gap #88). The
/// instance under the bare request-id key may already have run to a dead
/// terminal (a plain or grant-carrying resume), so a submission under that
/// key would attach and never run. Deriving the key from the request id
/// plus the accepted disposition digest mints exactly one fresh instance
/// per budget-grant accept while keeping crash-window re-submissions
/// idempotent — mirroring [`rearm_resume_workflow_key`].
#[must_use]
pub fn review_budget_resume_workflow_key(request_id: Uuid, disposition_digest: &str) -> String {
    format!("{request_id}:review-budget:{disposition_digest}")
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

/// The exact exercised-loops measure grammar (gap #79):
/// `exercised-review-loops: <N>` — recorded on the escalated terminal of a
/// grant-carrying resumed run, stating how many granted loops actually
/// reached a probabilistic invocation. Additive: it rides the same
/// outcome-measures channel as the grant itself, no schema change.
pub const EXERCISED_REVIEW_LOOPS_PREFIX: &str = "exercised-review-loops: ";

/// The exercised-review-loops measure recording actual grant use.
#[must_use]
pub fn exercised_review_loops_measure(exercised: u32) -> String {
    format!("{EXERCISED_REVIEW_LOOPS_PREFIX}{exercised}")
}

/// The exercised-loops count durably recorded on an envelope's outcome
/// measures, when one parses. `None` for every pre-existing record — the
/// consumers below treat that absence as consumed, fail-closed.
#[must_use]
pub fn recorded_exercised_review_loops(envelope: &EvidenceEnvelopeV2) -> Option<u32> {
    envelope
        .outcome
        .measures
        .as_ref()?
        .iter()
        .find_map(|measure| {
            measure
                .strip_prefix(EXERCISED_REVIEW_LOOPS_PREFIX)?
                .parse()
                .ok()
        })
}

/// The engine's stage-failure defect prefix:
/// `stage-failure (<taxonomy>): <detail>`.
const STAGE_FAILURE_PREFIX: &str = "stage-failure (";

/// Failure taxonomies that provably die BEFORE the first probabilistic
/// invocation — the stage runner's source of truth maps exactly these to
/// [`stage_runner::TaxonomyAction::FailBeforeInvocation`] (asserted by a
/// unit test so this list cannot drift from the taxonomy table).
const PRE_INVOCATION_TAXONOMIES: [stage_runner::FailureTaxonomy; 2] = [
    stage_runner::FailureTaxonomy::BudgetAdmissionRefused,
    stage_runner::FailureTaxonomy::BudgetDailyCeiling,
];

/// True when a defect names a stage failure whose taxonomy provably died
/// before any model invocation (`TaxonomyAction::FailBeforeInvocation`:
/// the per-request budget or the daily ceiling refused admission at
/// facade registration). Compared case-insensitively against the Debug
/// tokens the engine renders. Fail-closed: anything else — in-doubt
/// markers, Tooling failures, free text — is NOT provably pre-invocation.
#[must_use]
pub fn pre_invocation_defect(defect: &str) -> bool {
    let Some(rest) = defect.strip_prefix(STAGE_FAILURE_PREFIX) else {
        return false;
    };
    let Some((token, _)) = rest.split_once(')') else {
        return false;
    };
    PRE_INVOCATION_TAXONOMIES
        .iter()
        .any(|class| token.eq_ignore_ascii_case(&format!("{class:?}")))
}

/// Granted loops the resumed run actually exercised, derived purely from
/// durable facts (the resumed stage records plus the terminal outcome) so
/// replays converge on identical bytes. Every completed fix record
/// reached its probabilistic invocation. The trailing (record-less) fix
/// dispatch of an escalation at the `fix` gate counts as exercised UNLESS
/// every defect is provably pre-invocation ([`pre_invocation_defect`]) —
/// in-doubt rows and mid-stage failures may have invoked the model, so
/// they count as exercised, fail-closed. Capped at the grant.
fn exercised_review_loops(
    granted: u32,
    stages: &[CompletedStageRecord],
    outcome: &TerminalOutcome,
) -> u32 {
    let completed_fixes = u32::try_from(
        stages
            .iter()
            .filter(|stage| stage.stage == ExecStage::Fix)
            .count(),
    )
    .unwrap_or(u32::MAX);
    let trailing = match outcome {
        TerminalOutcome::Escalated { gate, defects, .. } if gate == "fix" => {
            if !defects.is_empty() && defects.iter().all(|defect| pre_invocation_defect(defect)) {
                0
            } else {
                1
            }
        }
        _ => 0,
    };
    completed_fixes.saturating_add(trailing).min(granted)
}

/// True when the envelope is a grant-carrying resumed EXECUTE terminal —
/// an escalated or accepted outcome with no disposition (resolution
/// records resolve, narrations are pending; neither is a terminal).
#[must_use]
pub fn review_loop_grant_terminal(envelope: &EvidenceEnvelopeV2) -> bool {
    envelope.request_type == EvidenceRequestTypeV1::Execute
        && envelope.outcome.disposition.is_none()
        && matches!(
            envelope.outcome.status,
            OutcomeStatus::Escalated | OutcomeStatus::Accepted
        )
        && carries_review_loop_grant(envelope)
}

/// The gap #79 consumption rule for ONE grant-carrying terminal: the grant
/// is consumed unless the terminal escalated with a recorded exercise
/// count of zero. Fail-closed: a converged terminal used its grant, a
/// terminal without the measure (every pre-existing record) counts as
/// consumed, and any recorded exercise above zero is spent.
#[must_use]
pub fn grant_consumed_by_terminal(envelope: &EvidenceEnvelopeV2) -> bool {
    !(envelope.outcome.status == OutcomeStatus::Escalated
        && recorded_exercised_review_loops(envelope) == Some(0))
}

/// True when the envelope is an escalated execute terminal at a resumable
/// gate carrying a NEVER-EXERCISED grant (recorded exercise count zero) —
/// the one shape whose accept re-submits the recorded grant (gap #79).
#[must_use]
pub fn never_exercised_grant_terminal(envelope: &EvidenceEnvelopeV2) -> bool {
    resumable_gate(envelope).is_some()
        && review_loop_grant_terminal(envelope)
        && !grant_consumed_by_terminal(envelope)
}

/// Exercised-aware one-grant-per-request rule (gap #79) over the parsed
/// declared-v2 chain, in record order. The grant is spent when any
/// grant-carrying record exists AND the latest grant-carrying terminal is
/// consumed per [`grant_consumed_by_terminal`] — or no such terminal
/// exists at all (a grant armed with no terminal yet is in flight:
/// fail-closed). `ignore_disposition` excludes records citing the
/// caller's own disposition, so a resume replay never reads its own
/// appends as a foreign grant.
pub fn review_loop_grant_spent<'a>(
    envelopes: impl Iterator<Item = &'a EvidenceEnvelopeV2>,
    ignore_disposition: Option<&str>,
) -> bool {
    let mut any_grant = false;
    let mut latest_terminal: Option<&EvidenceEnvelopeV2> = None;
    for envelope in envelopes {
        if !carries_review_loop_grant(envelope) {
            continue;
        }
        if let Some(ignored) = ignore_disposition
            && cited_disposition_digest(envelope).as_deref() == Some(ignored)
        {
            continue;
        }
        any_grant = true;
        if review_loop_grant_terminal(envelope) {
            latest_terminal = Some(envelope);
        }
    }
    if !any_grant {
        return false;
    }
    latest_terminal.is_none_or(grant_consumed_by_terminal)
}

/// How many prior resume generations died without exercising their grant:
/// the count of never-exercised grant terminals citing a disposition
/// OTHER than the current one. Each such generation's sole fix dispatch
/// left a dispatched-without-completion row at its attempt number (the
/// escalated terminal proves the dispatch happened and the zero exercise
/// count proves no model ran), so the re-armed resume starts its fix
/// numbering past them. Excluding the current disposition keeps replays
/// of the re-arm itself stable after its own terminal lands.
pub fn dead_rearm_generations<'a>(
    envelopes: impl Iterator<Item = &'a EvidenceEnvelopeV2>,
    current_disposition: &str,
) -> u32 {
    let count = envelopes
        .filter(|envelope| {
            never_exercised_grant_terminal(envelope)
                && cited_disposition_digest(envelope).as_deref() != Some(current_disposition)
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// The Restate workflow key of a re-armed (never-exercised grant) resume.
/// The original resume instance — keyed by the bare request id — already
/// ran to its dead terminal, so a re-submission under that key would
/// attach and never run. Deriving the key from the request id plus the
/// NEW accepted disposition digest mints exactly one fresh instance per
/// re-arm accept while keeping crash-window re-submissions idempotent.
#[must_use]
pub fn rearm_resume_workflow_key(request_id: Uuid, disposition_digest: &str) -> String {
    format!("{request_id}:rearm:{disposition_digest}")
}

/// The run-state key of a plain (test- or fix-stage) resume. Under Restate
/// the resume workflow shared the bare request-id key with its own
/// service; in the run-state table one key names one run, and the bare key
/// already names the execution run itself — so the plain resume derives
/// its key from the request id plus the accepted disposition digest,
/// keeping crash-window re-enqueues idempotent exactly like
/// [`rearm_resume_workflow_key`].
#[must_use]
pub fn resume_run_key(request_id: Uuid, disposition_digest: &str) -> String {
    format!("{request_id}:resume:{disposition_digest}")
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

/// The review attempts the escalated terminal discriminates as §4
/// probe-fidelity re-checks, read from the
/// `review.dispatch-class:attempt-<N>=probe-fidelity-recheck` outcome
/// measures — stage records are closed objects, so the measure is the
/// durable discriminator. Re-check rounds never consume the review-loop
/// budget, so every review-hold reader must exclude them.
fn discriminated_review_attempts(escalated: &EvidenceEnvelopeV2) -> BTreeSet<u64> {
    escalated
        .outcome
        .measures
        .as_ref()
        .map(|measures| {
            measures
                .iter()
                .filter_map(|measure| {
                    let rest = measure.strip_prefix(REVIEW_DISPATCH_CLASS_MEASURE_PREFIX)?;
                    let (attempt, class) = rest.split_once('=')?;
                    (class == PROBE_FIDELITY_RECHECK_CLASS)
                        .then(|| attempt.parse::<u64>().ok())
                        .flatten()
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The recorded `fix.provenance=` measure (§5), parsed leniently into an
/// `Option`: exactly one distinct, parseable value reads back; an absent,
/// malformed, or conflicting record reads `None` — the fail-closed
/// enforcement (escalate instead of guessing a route) lives in
/// [`ExecutionMachine::resume_at_fix`].
#[must_use]
pub fn recorded_fix_provenance(escalated: &EvidenceEnvelopeV2) -> Option<FixProvenance> {
    let values: BTreeSet<&str> = escalated
        .outcome
        .measures
        .as_ref()?
        .iter()
        .filter_map(|measure| measure.strip_prefix(FIX_PROVENANCE_MEASURE_PREFIX))
        .collect();
    if values.len() != 1 {
        return None;
    }
    values.first().and_then(|value| FixProvenance::parse(value))
}

/// The attempt number of the latest held review — the completed operation
/// row whose `findings.json` output the resumed fix consumes. §4 re-check
/// rounds are excluded: their findings belong to the amendment loop, never
/// to the blocking-review loop a resume re-enters.
pub fn latest_held_review_attempt(escalated: &EvidenceEnvelopeV2) -> Result<u32, String> {
    let discriminated = discriminated_review_attempts(escalated);
    let highest = escalated
        .stages
        .iter()
        .filter(|stage| {
            stage.name == StageNameV1::Review
                && stage.verdict == StageVerdict::Hold
                && !discriminated.contains(&stage.attempts)
        })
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
///
/// Verify priors (MAMBO-3-49) come from the terminal's
/// `checks.deterministic` entries (`verify:attempt:<N>` — the frozen v1
/// stageName vocabulary predates the verify stage, so verify rounds never
/// land in `stages`): `verify_attempts` is the highest recorded attempt
/// and `verify_fails` the TRAILING consecutive fails in attempt order
/// (the machine's counter resets on PASS). Pre-verify terminals carry no
/// such checks and restore zeros.
pub fn fix_resume_priors(escalated: &EvidenceEnvelopeV2) -> Result<FixResumePriors, String> {
    let mut verify_rounds: Vec<(u32, bool)> = escalated
        .checks
        .as_ref()
        .and_then(|checks| checks.deterministic.as_ref())
        .map(|entries| {
            entries
                .iter()
                .filter_map(|check| {
                    let attempt: u32 = check.name.strip_prefix("verify:attempt:")?.parse().ok()?;
                    Some((attempt, check.result == CheckResultValue::Pass))
                })
                .collect()
        })
        .unwrap_or_default();
    verify_rounds.sort_unstable_by_key(|(attempt, _)| *attempt);
    let verify_attempts = verify_rounds.last().map_or(0, |(attempt, _)| *attempt);
    let verify_fails = u32::try_from(
        verify_rounds
            .iter()
            .rev()
            .take_while(|(_, passed)| !passed)
            .count(),
    )
    .map_err(|_| "verify-fail count is out of range".to_owned())?;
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
    // §4: re-check rounds are review-stage records by harness but never
    // consume the review-loop budget — holds split between the blocking
    // review counter and the re-check strike counter by the discriminator.
    let discriminated = discriminated_review_attempts(escalated);
    let split_count = |keep_discriminated: bool| -> Result<u32, String> {
        let count = escalated
            .stages
            .iter()
            .filter(|stage| {
                stage.name == StageNameV1::Review
                    && stage.verdict == StageVerdict::Hold
                    && discriminated.contains(&stage.attempts) == keep_discriminated
            })
            .count();
        u32::try_from(count).map_err(|_| format!("stage count {count} is out of range"))
    };
    Ok(FixResumePriors {
        review_holds: split_count(false)?,
        test_fails: verdict_count(StageNameV1::Test, StageVerdict::Fail)?,
        verify_fails,
        code_attempts: highest_attempt(StageNameV1::Code)?,
        review_attempts: highest_attempt(StageNameV1::Review)?,
        fix_attempts: highest_attempt(StageNameV1::Fix)?,
        test_attempts: highest_attempt(StageNameV1::Test)?,
        verify_attempts,
        fix_provenance: recorded_fix_provenance(escalated),
        recheck_holds: split_count(true)?,
    })
}

/// The passing verify report the dead review consumed (gap #88), read
/// straight from the escalated terminal's deterministic-checks ledger: the
/// HIGHEST recorded `verify:attempt:<N>` entry must be a PASS and must
/// carry its report digest in the MAMBO-3-49 detail grammar
/// (`verify-report.v1=<digest>`). The machine dispatches review only after
/// a passing verify, so that entry is exactly the report the resumed
/// review re-consumes — a pure function of chain bytes, so replays
/// converge. Fail-closed: a missing ledger, a trailing FAIL, or a
/// detail-less entry refuses rather than guessing a digest.
pub fn latest_passing_verify_report(escalated: &EvidenceEnvelopeV2) -> Result<String, String> {
    let mut rounds: Vec<(u32, &CheckResultValue, Option<&String>)> = escalated
        .checks
        .as_ref()
        .and_then(|checks| checks.deterministic.as_ref())
        .map(|entries| {
            entries
                .iter()
                .filter_map(|check| {
                    let attempt: u32 = check.name.strip_prefix("verify:attempt:")?.parse().ok()?;
                    Some((attempt, &check.result, check.detail.as_ref()))
                })
                .collect()
        })
        .unwrap_or_default();
    rounds.sort_unstable_by_key(|(attempt, _, _)| *attempt);
    let (attempt, result, detail) = rounds
        .last()
        .ok_or_else(|| "escalated terminal records no verify round".to_owned())?;
    if **result != CheckResultValue::Pass {
        return Err(format!(
            "the escalated terminal's latest verify round (attempt {attempt}) did not \
             pass; there is no verified candidate for the resumed review"
        ));
    }
    let detail = detail.ok_or_else(|| {
        format!(
            "verify round {attempt} records no {VERIFY_REPORT_ARTIFACT} digest; the \
             resumed review has nothing to consume"
        )
    })?;
    let (report, _patch) =
        parse_verify_detail(detail).map_err(|error| format!("verify round {attempt}: {error}"))?;
    Ok(report)
}

/// Whether a digest string is well-formed `sha256:<64 lowercase hex>`.
fn well_formed_digest(digest: &str) -> bool {
    digest.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Parses the §7 verify-check detail grammar fail-closed:
/// `verify-report.v1=<digest>[,patch=<digest>]`. The pre-v2 single-field
/// form stays accepted. The detail splits on the FIRST comma — any
/// extension field after it must be exactly `patch=<well-formed digest>`;
/// a malformed digest, an unknown field, or trailing junk refuses rather
/// than returning a corrupted digest (the shipped `strip_prefix` reader
/// failed open here).
pub fn parse_verify_detail(detail: &str) -> Result<(String, Option<String>), String> {
    let rest = detail
        .strip_prefix(&format!("{VERIFY_REPORT_ARTIFACT}="))
        .ok_or_else(|| {
            format!("verify detail does not start with {VERIFY_REPORT_ARTIFACT}=: {detail}")
        })?;
    let (report, patch) = match rest.split_once(',') {
        None => (rest, None),
        Some((report, tail)) => {
            let patch = tail.strip_prefix("patch=").ok_or_else(|| {
                format!("verify detail carries an unrecognized field after the report: {tail}")
            })?;
            if !well_formed_digest(patch) {
                return Err(format!(
                    "verify detail carries a malformed patch digest: {patch}"
                ));
            }
            (report, Some(patch.to_owned()))
        }
    };
    if !well_formed_digest(report) {
        return Err(format!(
            "verify detail carries a malformed report digest: {report}"
        ));
    }
    Ok((report.to_owned(), patch))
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
    if let Some(record) = test_stage.and_then(stage_record) {
        envelope.stages.push(record);
    }
    let mut measures = escalated.outcome.measures.clone().unwrap_or_default();
    measures.push(resume_basis_measure(disposition_digest));
    // MAMBO-V2-08: the resumed test round's runner measures land verbatim,
    // exact duplicates skipped.
    if let Some(stage) = test_stage {
        extend_runner_measures(&mut measures, std::slice::from_ref(stage));
    }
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
pub async fn run_test_resume<D, S, B, E>(
    facts: &ResumeFacts,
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
        resumed_test_operation(facts, &dispatch, driver, state, blobs).await?;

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
    /// The re-derived `verify-command.v1` digest (MAMBO-3-49, committed
    /// verification-profile registry) the resumed fix→verify loop consumes.
    pub verify_command_digest: String,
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
///
/// An ESCALATED terminal additionally records the exercised-loops measure
/// (gap #79): how many granted loops actually reached a probabilistic
/// invocation, derived from the same durable stage records and outcome
/// this envelope is built from — still a pure function of chain bytes and
/// durable rows.
#[must_use]
pub fn fix_resumed_terminal_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
    granted: u32,
    budget_usd: f64,
    stages: &[CompletedStageRecord],
    outcome: &TerminalOutcome,
) -> EvidenceEnvelopeV2 {
    let mut envelope = resumed_loop_base_envelope(escalated, budget_usd, stages);
    let mut measures = resumed_loop_base_measures(escalated);
    measures.push(resume_basis_measure(disposition_digest));
    measures.push(granted_review_loops_measure(granted));
    // §4: resumed re-check rounds record their discriminator and verdict
    // measures exactly like the live envelope builder (attempt-scoped, so
    // they never collide with prior-generation measures carried forward).
    measures.extend(probe_fidelity_recheck_measures(stages));
    // MAMBO-V2-08: the resumed segment's runner measures land verbatim,
    // exact duplicates skipped.
    extend_runner_measures(&mut measures, stages);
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
            measures: {
                // Grants are consumed by use (gap #79): the escalated
                // terminal states how many granted loops actually reached
                // a probabilistic invocation, so the resolve path can tell
                // a spent grant from one that never ran.
                measures.push(exercised_review_loops_measure(exercised_review_loops(
                    granted, stages, outcome,
                )));
                // §5: re-record the fix provenance for the NEXT resume;
                // the resumed segment's own records win, falling back to
                // the basis terminal's measure when the segment produced
                // no findings event before escalating.
                if let Some(provenance) =
                    derived_fix_provenance(stages).or_else(|| recorded_fix_provenance(escalated))
                {
                    measures.push(fix_provenance_measure(provenance));
                }
                Some(measures)
            },
            escalation: Some(escalation_record(gate, *iterations, defects)),
            disposition: None,
        },
    };
    envelope
}

/// Shared economics and stage-ledger arithmetic of a resumed probabilistic
/// loop's terminal (the gap #73 fix resume and the gap #88 review-budget
/// resume): the new stage records are appended, resumed verify rounds
/// extend the deterministic-checks ledger (MAMBO-3-49), the new metered
/// costs add to the prior spend, and an overshoot past the budget line
/// records the standard budget-overshoot exception exactly like the normal
/// terminal builder.
fn resumed_loop_base_envelope(
    escalated: &EvidenceEnvelopeV2,
    budget_usd: f64,
    stages: &[CompletedStageRecord],
) -> EvidenceEnvelopeV2 {
    let mut envelope = escalated.clone();
    for stage in stages {
        if let Some(record) = stage_record(stage) {
            envelope.stages.push(record);
        }
    }
    // MAMBO-3-49: resumed verify rounds extend the terminal's
    // deterministic-checks ledger, so every verify round across the whole
    // chain stays recorded.
    let new_verify_checks: Vec<contracts::CheckResult> =
        stages.iter().filter_map(verify_check).collect();
    if !new_verify_checks.is_empty() {
        let checks = envelope.checks.get_or_insert(contracts::Checks {
            deterministic: None,
            probabilistic: None,
            independent: None,
        });
        checks
            .deterministic
            .get_or_insert_with(Vec::new)
            .extend(new_verify_checks);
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
    envelope
}

/// The basis terminal's measures with every prior generation's resume
/// bookkeeping stripped: a re-armed (gap #79) or budget-granted (gap #88)
/// resume bases itself on a DEAD resumed terminal whose measures already
/// carry that generation's resume-basis, grant, and exercise measures;
/// dropping them keeps each terminal citing exactly one resume basis and
/// one grant. A first-generation basis (the original escalated terminal)
/// carries none of these — the retain is a no-op there, so pre-existing
/// chains replay to identical bytes.
fn resumed_loop_base_measures(escalated: &EvidenceEnvelopeV2) -> Vec<String> {
    let mut measures = escalated.outcome.measures.clone().unwrap_or_default();
    measures.retain(|measure| {
        !measure.starts_with(RESUME_BASIS_PREFIX)
            && !measure.starts_with(GRANTED_REVIEW_LOOPS_PREFIX)
            && !measure.starts_with(EXERCISED_REVIEW_LOOPS_PREFIX)
            && !measure.starts_with(GRANTED_REVIEW_BUDGET_PREFIX)
            // §5: a prior generation's fix provenance is superseded — the
            // resumed terminal re-records its own (with the basis as
            // fallback), keeping exactly one provenance measure per
            // escalated terminal. No-op for pre-v2 chains.
            && !measure.starts_with(FIX_PROVENANCE_MEASURE_PREFIX)
    });
    measures
}

/// The escalation record a resumed terminal carries, with the shared
/// never-silent defect rule: an escalation without named defects still
/// names its gate.
fn escalation_record(gate: &str, iterations: u32, defects: &[String]) -> EscalationRecordV1 {
    EscalationRecordV1 {
        gate: gate.to_owned(),
        iterations: iterations.max(1),
        defects: if defects.is_empty() {
            vec![format!("escalation-without-named-defects: {gate}")]
        } else {
            defects.to_vec()
        },
        disposition: None,
    }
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
        verify_max_loops: facts.limits.verify_max_loops,
    };
    let (mut machine, directive) = ExecutionMachine::resume_at_fix(
        limits,
        &facts.ticket_digest,
        &facts.test_command_digest,
        &facts.verify_command_digest,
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

/// Everything a review-budget resume (gap #88) dispatches, all durable:
/// the escalated terminal (evidence chain), the accepted disposition
/// digest, the UNEXTENDED contract limits and budget (trusted engine
/// configuration — the 1.5x extension is the stage driver's concern, not
/// the loop budgets'), the admitted ticket digest (binding measures), the
/// recovered patch — the same fix output the dead review was examining
/// (completed operation rows) — the passing verify report that review
/// consumed (the terminal's deterministic-checks ledger), the re-derived
/// test and verify commands (committed registries), and the prior-take
/// counters (stage records).
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewBudgetResumeFacts {
    pub escalated: EvidenceEnvelopeV2,
    pub disposition_digest: String,
    /// Loop limits from the frozen stage contracts, UNCHANGED: the grant
    /// extends the review stage's turn and wall-time caps, never its loop
    /// budget.
    pub limits: LoopLimits,
    pub budget_usd: f64,
    pub ticket_digest: String,
    pub test_command_digest: String,
    pub verify_command_digest: String,
    pub patch_digest: String,
    pub verify_report_digest: String,
    pub priors: FixResumePriors,
}

/// The review-budget resume narration record: the test-resume narration
/// shape plus the granted-review-budget measure, so the chain records BOTH
/// the resume basis and the exact fixed extension before any resumed stage
/// dispatches.
#[must_use]
pub fn review_budget_resume_narration_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
) -> EvidenceEnvelopeV2 {
    let mut envelope = resume_narration_envelope(escalated, disposition_digest);
    if let Some(measures) = envelope.outcome.measures.as_mut() {
        measures.push(granted_review_budget_measure());
    }
    envelope
}

/// The review-budget-resumed terminal envelope (gap #88): the escalated
/// terminal's durable facts plus the resumed stage records and the new
/// outcome, under the same resumed-loop economics as the fix resume (the
/// resumed loop re-runs probabilistic stages). Pure function of chain
/// bytes and durable operation rows — replays serialize identically.
///
/// A converged resume is accepted under `acceptance-tests` ONLY: the model
/// review issued its own Go under the extended caps and the deterministic
/// test passed, so no human verdict stands in for a stage — the grant
/// itself is narrated by the resume-basis and granted-review-budget
/// measures.
///
/// An ESCALATED terminal records NO exercise count: this grant is consumed
/// by ARMING (an extended review that dies on budget again re-fires the
/// escalation and is NOT grantable again), so there is no never-exercised
/// re-arm shape to distinguish.
#[must_use]
pub fn review_budget_resumed_terminal_envelope(
    escalated: &EvidenceEnvelopeV2,
    disposition_digest: &str,
    budget_usd: f64,
    stages: &[CompletedStageRecord],
    outcome: &TerminalOutcome,
) -> EvidenceEnvelopeV2 {
    let mut envelope = resumed_loop_base_envelope(escalated, budget_usd, stages);
    let mut measures = resumed_loop_base_measures(escalated);
    measures.push(resume_basis_measure(disposition_digest));
    measures.push(granted_review_budget_measure());
    // §4: resumed re-check rounds record their discriminator and verdict
    // measures exactly like the live envelope builder.
    measures.extend(probe_fidelity_recheck_measures(stages));
    // MAMBO-V2-08: the resumed segment's runner measures land verbatim,
    // exact duplicates skipped.
    extend_runner_measures(&mut measures, stages);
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
            measures: {
                // §5: re-record the fix provenance for the NEXT resume;
                // the resumed segment's own records win, falling back to
                // the basis terminal's measure.
                if let Some(provenance) =
                    derived_fix_provenance(stages).or_else(|| recorded_fix_provenance(escalated))
                {
                    measures.push(fix_provenance_measure(provenance));
                }
                Some(measures)
            },
            escalation: Some(escalation_record(gate, *iterations, defects)),
            disposition: None,
        },
    };
    envelope
}

/// Drives one review-budget resume (gap #88) to its terminal envelope: the
/// grant narration is appended once, the machine resumes at the review
/// stage over the same pinned artifacts and the same fix output with the
/// loop budgets UNCHANGED (the caller's driver applies the fixed 1.5x turn
/// and wall-time extension to the review stage contract), and the full
/// loop (review → fix → verify → review → … → test) runs through the
/// engine's shared stage loop — identical crash-safety boundaries, claims,
/// and publish-admission rules as the normal path. The terminal lands via
/// the latest-keyed idempotent append, so replays converge on identical
/// bytes.
pub async fn run_review_budget_resume<D, S, B, E>(
    facts: &ReviewBudgetResumeFacts,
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
    let narration =
        review_budget_resume_narration_envelope(&facts.escalated, &facts.disposition_digest);
    let narration_bytes = serde_json::to_vec(&narration)
        .map_err(|error| EngineError::Protocol(format!("narration serialization: {error}")))?;
    evidence
        .append_narration_once(request_id, &narration_bytes)
        .await
        .map_err(EngineError::Evidence)?;

    let (mut machine, directive) = ExecutionMachine::resume_at_review(
        facts.limits,
        &facts.ticket_digest,
        &facts.test_command_digest,
        &facts.verify_command_digest,
        &facts.patch_digest,
        &facts.verify_report_digest,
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

    let envelope = review_budget_resumed_terminal_envelope(
        &facts.escalated,
        &facts.disposition_digest,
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

/// The QA-bar inputs recoverable across the test-resume boundary
/// (MAMBO-V2-08): the escalated terminal's verify receipts read verbatim
/// from `checks.deterministic` (name, result, detail — no parsing), the
/// recorded test attempt, and the session's publication branch. Prior
/// clause outcomes stay empty — genuinely absent across the boundary — so
/// an unrecoverable value degrades to the bar's own fail-closed posture,
/// never to a fabricated one.
fn resume_test_bar_inputs(facts: &ResumeFacts, dispatch: &StageDispatch) -> TestBarInputs {
    let verify_checks = facts
        .escalated
        .checks
        .as_ref()
        .and_then(|checks| checks.deterministic.as_ref())
        .map(|checks| {
            checks
                .iter()
                .map(|check| VerifyReceipt {
                    name: check.name.clone(),
                    passed: check.result == contracts::CheckResultValue::Pass,
                    detail: check.detail.clone(),
                })
                .collect()
        })
        .unwrap_or_default();
    TestBarInputs {
        test_attempt: dispatch.attempt,
        verify_checks,
        prior_clause_outcomes: BTreeMap::new(),
        // Mirrors `gh::publish::publication_branch` (`mambo/<request-id>`);
        // the dependency direction forbids importing it here, so the
        // grammar is restated exactly like the engine's derivation.
        publication_branch: Some(format!("mambo/{}", facts.escalated.request_id)),
    }
}

/// One resumed test dispatch under the engine's exactly-once protocol,
/// mirroring [`super::engine::run_execution`]'s dispatch arm: driver
/// failures and in-doubt rows escalate at the `test` gate with no stage
/// record; completions (including cleanup-failed ones, E-05) carry the
/// durable stage record.
async fn resumed_test_operation<D, S, B>(
    facts: &ResumeFacts,
    dispatch: &StageDispatch,
    driver: &mut D,
    state: &S,
    blobs: &B,
) -> Result<(TerminalOutcome, Option<CompletedStageRecord>), EngineError>
where
    D: StageDriver,
    S: StatePort,
    B: BlobPort,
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
            // MAMBO-V2-08: the resumed test receives the QA-bar inputs
            // recoverable across the resume boundary — the escalated
            // terminal's verify receipts (recorded verbatim in
            // `checks.deterministic`) and the session's publication
            // branch. Prior clause outcomes are genuinely absent here (no
            // identical-input prior round is durably recoverable without
            // reinterpreting measures), so the determinism duty sees
            // no-prior and the bar stays fail-closed elsewhere.
            driver.prepare_test_bar(resume_test_bar_inputs(facts, dispatch));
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
                    let mut claims = completion_claims(dispatch, &outcome);
                    // MAMBO-V2-08: the runner's envelope measures become
                    // durable atomically with the completion, so replays
                    // rebuild the identical resumed terminal.
                    claims.extend(measures_claim(dispatch, &outcome, blobs).await?);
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
        // MAMBO-V2-08: read back through the durable claim on fresh runs
        // and replays alike — one code path, byte-identical envelopes.
        measures: recorded_stage_measures(request_id, dispatch, state, blobs).await?,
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
                target_refs: Some(vec![format!("mario-guerra/mambo@{}", "a".repeat(40))]),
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

    /// Fixture records all use frozen-vocabulary stages, so the Option
    /// returned by [`stage_record`] always carries a record here.
    fn stage_record_v1(stage: &CompletedStageRecord) -> contracts::StageRecordV1 {
        stage_record(stage).expect("fixture stage is in the frozen v1 vocabulary")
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
            measures: vec![],
        }
    }

    #[test]
    fn next_attempt_is_one_past_the_highest_prior_test_attempt() {
        let mut escalated = escalated_fixture("fix");
        escalated
            .stages
            .push(stage_record_v1(&test_stage_record(1, StageVerdict::Fail)));
        escalated
            .stages
            .push(stage_record_v1(&test_stage_record(2, StageVerdict::Fail)));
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

        async fn claimed_digest(
            &self,
            _request_id: Uuid,
            key: &str,
        ) -> Result<Option<String>, ExecutionStateError> {
            Ok(self.claims.lock().unwrap().get(key).cloned())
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
            measures: vec![],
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
        let terminal = run_test_resume(
            &facts,
            &mut driver,
            &state,
            &FakeBlobs::default(),
            &evidence_port,
        )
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
        let terminal = run_test_resume(
            &facts,
            &mut driver,
            &state,
            &FakeBlobs::default(),
            &evidence_port,
        )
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
        let terminal = run_test_resume(
            &facts,
            &mut driver,
            &state,
            &FakeBlobs::default(),
            &evidence_port,
        )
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
        let terminal = run_test_resume(
            &facts,
            &mut driver,
            &state,
            &FakeBlobs::default(),
            &evidence_port,
        )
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
        let terminal = run_test_resume(
            &facts,
            &mut driver,
            &state,
            &FakeBlobs::default(),
            &evidence_port,
        )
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
        let error = run_test_resume(
            &facts,
            &mut driver,
            &state,
            &FakeBlobs::default(),
            &evidence_port,
        )
        .await
        .expect_err("a pass without result-tree.v1 must not converge");
        assert!(error.to_string().contains("result-tree.v1"), "{error}");
    }

    // ---------------- fix-stage resume (gap #73) ----------------

    use crate::execution::machine::{
        Directive, EnvelopeIdentity, MachineEvent, PROBE_AMENDMENT_ARTIFACT,
        PROBE_FIDELITY_BAR_MEASURE_PREFIX, build_terminal_envelope, recheck_dispatch_class_measure,
    };
    use stage_runner::execution::{PATCH_ARTIFACT, VERIFY_REPORT_ARTIFACT};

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
            measures: vec![],
        }
    }

    /// A review-hold-exhaustion escalation after code → (review hold →
    /// fix) × 2 → review hold: three holds, two fixes, latest findings
    /// digest 0x2f.
    fn exhaustion_fixture() -> EvidenceEnvelopeV2 {
        let mut escalated = escalated_fixture("review");
        // Execution-v2 §5: an escalated terminal records why its last fix
        // round was entered; the fixture mirrors the live builder.
        escalated
            .outcome
            .measures
            .get_or_insert_with(Vec::new)
            .push(fix_provenance_measure(FixProvenance::Review));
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
            stage_record_v1(&probabilistic_record(
                ExecStage::Code,
                1,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x10),
            )),
            stage_record_v1(&probabilistic_record(
                ExecStage::Review,
                1,
                StageVerdict::Hold,
                (REVIEW_FINDINGS_ARTIFACT, 0x21),
            )),
            stage_record_v1(&probabilistic_record(
                ExecStage::Fix,
                1,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x30),
            )),
            stage_record_v1(&probabilistic_record(
                ExecStage::Review,
                2,
                StageVerdict::Hold,
                (REVIEW_FINDINGS_ARTIFACT, 0x22),
            )),
            stage_record_v1(&probabilistic_record(
                ExecStage::Fix,
                2,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x31),
            )),
            stage_record_v1(&probabilistic_record(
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
                verify_max_loops: 3,
            },
            budget_usd: 10.0,
            ticket_digest: digest_of(0xb0),
            test_command_digest: digest_of(0x20),
            verify_command_digest: digest_of(0x25),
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
            summary: Some("the provision failure is an environment defect".to_owned()),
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
                verify_fails: 0,
                code_attempts: 1,
                review_attempts: 3,
                fix_attempts: 2,
                test_attempts: 0,
                verify_attempts: 0,
                fix_provenance: Some(FixProvenance::Review),
                recheck_holds: 0,
            }
        );
        assert_eq!(latest_held_review_attempt(&escalated).unwrap(), 3);
        assert!(latest_held_review_attempt(&escalated_fixture("code")).is_err());
        assert_eq!(admitted_ticket_digest(&escalated).unwrap(), digest_of(0xb0));
    }

    /// MAMBO-3-49: verify priors restore from the terminal's deterministic
    /// checks (verify rounds never land in frozen-vocabulary stage
    /// records): `verify_attempts` is the highest recorded round and
    /// `verify_fails` counts only the TRAILING consecutive fails — a pass
    /// between rounds resets the machine's counter, so it resets here too.
    #[test]
    fn verify_priors_derive_from_the_deterministic_checks() {
        let check = |attempt: u32, result: CheckResultValue| contracts::CheckResult {
            name: format!("verify:attempt:{attempt}"),
            result,
            detail: Some(format!(
                "verify-report.v1={}",
                digest_of(0x60 + attempt as u8)
            )),
        };
        let mut escalated = exhaustion_fixture();
        escalated.checks = Some(contracts::Checks {
            deterministic: Some(vec![
                check(1, CheckResultValue::Fail),
                check(2, CheckResultValue::Pass),
                check(3, CheckResultValue::Fail),
                check(4, CheckResultValue::Fail),
            ]),
            probabilistic: None,
            independent: None,
        });
        let priors = fix_resume_priors(&escalated).unwrap();
        assert_eq!(priors.verify_attempts, 4);
        assert_eq!(
            priors.verify_fails, 2,
            "only the trailing consecutive fails count; the pass reset the counter"
        );

        // Foreign deterministic checks never masquerade as verify rounds.
        escalated.checks = Some(contracts::Checks {
            deterministic: Some(vec![contracts::CheckResult {
                name: "lint:attempt:9".to_owned(),
                result: CheckResultValue::Fail,
                detail: None,
            }]),
            probabilistic: None,
            independent: None,
        });
        let priors = fix_resume_priors(&escalated).unwrap();
        assert_eq!(priors.verify_attempts, 0);
        assert_eq!(priors.verify_fails, 0);
    }

    /// Builds the record the engine would persist for the pending
    /// dispatch's completion: same stage, attempt, and exact inputs.
    fn parity_record(
        dispatch: &StageDispatch,
        verdict: StageVerdict,
        artifacts: &[(&str, u8)],
    ) -> CompletedStageRecord {
        CompletedStageRecord {
            stage: dispatch.stage,
            stage_id: Uuid::now_v7(),
            attempt: dispatch.attempt,
            verdict,
            started_at: fixed_time(0),
            ended_at: fixed_time(1),
            inputs: dispatch.inputs.clone(),
            artifacts: artifacts
                .iter()
                .map(|(name, byte)| NamedDigest::new(name, &digest_of(*byte)))
                .collect(),
            invocations: vec![model_invocation(0.05)],
            performer: Some("route:standard".to_owned()),
            measures: vec![],
        }
    }

    /// Completes the pending dispatch against the live machine while
    /// recording exactly what the engine would persist, then returns the
    /// machine's next directive (tracking any new pending dispatch).
    fn parity_step(
        machine: &mut ExecutionMachine,
        pending: &mut StageDispatch,
        records: &mut Vec<CompletedStageRecord>,
        verdict: StageVerdict,
        artifacts: &[(&str, u8)],
    ) -> Directive {
        let record = parity_record(pending, verdict, artifacts);
        let event = MachineEvent::StageCompleted {
            stage: record.stage,
            verdict,
            artifacts: record.artifacts.clone(),
        };
        records.push(record);
        let directive = machine.advance(event).unwrap();
        if let Directive::Dispatch(dispatch) = &directive {
            *pending = dispatch.clone();
        }
        directive
    }

    /// Execution-v2 §4+§5 machine/resume parity: a live run through a
    /// plain review hold, a QA failure, and a two-strike re-check
    /// exhaustion builds its terminal envelope, and the resume readers
    /// derive EXACTLY the counters the machine carried — discriminated
    /// re-check holds split out of `review_holds`, the recorded provenance
    /// reads back, and the latest held BLOCKING review skips the re-checks.
    #[test]
    fn recheck_counters_and_provenance_survive_the_envelope_round_trip() {
        let limits = LoopLimits {
            review_max_loops: 3,
            test_max_loops: 3,
            verify_max_loops: 3,
        };
        let (mut machine, first) =
            ExecutionMachine::new(limits, &digest_of(0xb0), &digest_of(0x20), &digest_of(0x25));
        let mut pending = match first {
            Directive::Dispatch(dispatch) => dispatch,
            other => panic!("expected the code dispatch, got {other:?}"),
        };
        let mut records = Vec::new();
        let step = |machine: &mut ExecutionMachine,
                    pending: &mut StageDispatch,
                    records: &mut Vec<CompletedStageRecord>,
                    verdict: StageVerdict,
                    artifacts: &[(&str, u8)]| {
            parity_step(machine, pending, records, verdict, artifacts)
        };
        // Round 1: code → verify pass → BLOCKING review hold → fix.
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Report,
            &[(PATCH_ARTIFACT, 0x10)],
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Pass,
            &[(VERIFY_REPORT_ARTIFACT, 0x14)],
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Hold,
            &[(REVIEW_FINDINGS_ARTIFACT, 0x21)],
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Report,
            &[(PATCH_ARTIFACT, 0x30)],
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Pass,
            &[(VERIFY_REPORT_ARTIFACT, 0x15)],
        );
        // Review Go releases QA; the probe fails and transforms.
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Go,
            &[(REVIEW_FINDINGS_ARTIFACT, 0x22)],
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Fail,
            &[(TEST_REPORT_ARTIFACT, 0x40)],
        );
        let fix = machine
            .advance(MachineEvent::FindingsReady {
                digest: digest_of(0x41),
            })
            .unwrap();
        match fix {
            Directive::Dispatch(dispatch) => pending = dispatch,
            other => panic!("expected the fix dispatch, got {other:?}"),
        }
        // The fix exports a probe amendment; the passing verify routes to
        // the discriminated re-check, which HOLDS (strike one).
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Report,
            &[(PATCH_ARTIFACT, 0x50), (PROBE_AMENDMENT_ARTIFACT, 0x55)],
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Pass,
            &[(VERIFY_REPORT_ARTIFACT, 0x16)],
        );
        assert!(
            pending
                .inputs
                .iter()
                .any(|input| input.name == "probe-amendment"),
            "the post-verify dispatch is the discriminated re-check"
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Hold,
            &[(REVIEW_FINDINGS_ARTIFACT, 0x57)],
        );
        // Second amendment, second re-check HOLD: two strikes escalate.
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Report,
            &[(PATCH_ARTIFACT, 0x58), (PROBE_AMENDMENT_ARTIFACT, 0x59)],
        );
        step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Pass,
            &[(VERIFY_REPORT_ARTIFACT, 0x17)],
        );
        let terminal = step(
            &mut machine,
            &mut pending,
            &mut records,
            StageVerdict::Hold,
            &[(REVIEW_FINDINGS_ARTIFACT, 0x5a)],
        );
        let (gate, iterations, defects) = match terminal {
            Directive::Escalated {
                gate,
                iterations,
                defects,
            } => (gate, iterations, defects),
            other => panic!("expected the two-strike escalation, got {other:?}"),
        };
        let envelope = build_terminal_envelope(
            &EnvelopeIdentity {
                request_id: Uuid::now_v7(),
                planning_request_id: Uuid::now_v7(),
                workflow_version: "execution-workflow.v1".to_owned(),
                policy_version: "policy.v1".to_owned(),
                target_refs: vec![format!("mario-guerra/mambo@{}", "a".repeat(40))],
                risk_tier: RiskTier::T2,
                budget_usd: 10.0,
                binding_measures: vec![format!("admission.ticket_digest={}", digest_of(0xb0))],
                consumption: None,
            },
            &records,
            &TerminalOutcome::Escalated {
                gate,
                iterations,
                defects,
            },
        );
        let measures = envelope.outcome.measures.clone().unwrap_or_default();
        // The envelope discriminates both re-check attempts and records
        // their bar verdicts plus the provenance of the last fix round.
        for attempt in [3u32, 4] {
            assert!(
                measures.contains(&recheck_dispatch_class_measure(attempt)),
                "attempt {attempt} is discriminated: {measures:?}"
            );
            assert!(
                measures.iter().any(|measure| measure.starts_with(&format!(
                    "{PROBE_FIDELITY_BAR_MEASURE_PREFIX}{attempt}=fail"
                ))),
                "attempt {attempt} records a failing bar verdict: {measures:?}"
            );
        }
        assert!(
            measures.contains(&fix_provenance_measure(FixProvenance::Test)),
            "the §5 provenance measure is recorded: {measures:?}"
        );
        // PARITY: the resume readers reconstruct the machine's counters.
        let priors = fix_resume_priors(&envelope).unwrap();
        assert_eq!(priors.review_holds, machine.review_holds());
        assert_eq!(priors.review_holds, 1, "re-check holds never count here");
        assert_eq!(priors.recheck_holds, machine.recheck_holds());
        assert_eq!(priors.recheck_holds, 2);
        assert_eq!(priors.fix_provenance, machine.fix_provenance());
        assert_eq!(priors.fix_provenance, Some(FixProvenance::Test));
        assert_eq!(priors.test_fails, machine.test_fails());
        assert_eq!(priors.review_attempts, 4);
        assert_eq!(priors.fix_attempts, 3);
        // The latest held BLOCKING review is attempt 1 — both later holds
        // were discriminated re-checks.
        assert_eq!(latest_held_review_attempt(&envelope).unwrap(), 1);
    }

    /// §5: the provenance measure reads back only when exactly one
    /// distinct, parseable value is recorded — absence, garbage, and
    /// conflicts all read `None` (resume_at_fix then fail-closes).
    #[test]
    fn recorded_provenance_reads_one_distinct_value_and_refuses_ambiguity() {
        let mut escalated = escalated_fixture("review");
        escalated.outcome.measures = None;
        assert_eq!(recorded_fix_provenance(&escalated), None, "absent");
        escalated.outcome.measures = Some(vec!["fix.provenance=test".to_owned()]);
        assert_eq!(
            recorded_fix_provenance(&escalated),
            Some(FixProvenance::Test)
        );
        escalated.outcome.measures = Some(vec!["fix.provenance=gut-feeling".to_owned()]);
        assert_eq!(recorded_fix_provenance(&escalated), None, "malformed value");
        escalated.outcome.measures = Some(vec![
            "fix.provenance=test".to_owned(),
            "fix.provenance=review".to_owned(),
        ]);
        assert_eq!(
            recorded_fix_provenance(&escalated),
            None,
            "conflicting values"
        );
        escalated.outcome.measures = Some(vec![
            "fix.provenance=verify".to_owned(),
            "fix.provenance=verify".to_owned(),
        ]);
        assert_eq!(
            recorded_fix_provenance(&escalated),
            Some(FixProvenance::Verify),
            "duplicates of one value agree"
        );
    }

    /// §7: the verify-check detail parser accepts both grammar forms and
    /// refuses everything else — the shipped strip_prefix reader failed
    /// open on exactly these corrupted shapes.
    #[test]
    fn verify_detail_parser_is_fail_closed_and_splits_on_the_first_comma() {
        let report = digest_of(0x61);
        let patch = digest_of(0x62);
        // The v2 two-field form round-trips.
        assert_eq!(
            parse_verify_detail(&format!("verify-report.v1={report},patch={patch}")).unwrap(),
            (report.clone(), Some(patch.clone()))
        );
        // The pre-v2 single-field form stays accepted.
        assert_eq!(
            parse_verify_detail(&format!("verify-report.v1={report}")).unwrap(),
            (report.clone(), None)
        );
        // Unknown leading key refuses.
        assert!(parse_verify_detail(&format!("verify-report.v2={report}")).is_err());
        // A malformed report digest refuses in BOTH forms.
        assert!(parse_verify_detail("verify-report.v1=sha256:junk").is_err());
        assert!(
            parse_verify_detail(&format!("verify-report.v1=sha256:junk,patch={patch}")).is_err()
        );
        // An unknown field after the comma refuses.
        assert!(parse_verify_detail(&format!("verify-report.v1={report},surprise=1")).is_err());
        // A malformed patch digest refuses (truncated, uppercase hex).
        assert!(
            parse_verify_detail(&format!("verify-report.v1={report},patch=sha256:beef")).is_err()
        );
        let shouty = format!("sha256:{}", "AB".repeat(32));
        assert!(parse_verify_detail(&format!("verify-report.v1={report},patch={shouty}")).is_err());
        // The split is on the FIRST comma: anything after a second comma
        // corrupts the patch field and refuses rather than re-splitting.
        assert!(
            parse_verify_detail(&format!("verify-report.v1={report},patch={patch},extra=1"))
                .is_err()
        );
    }

    /// Gap #88 under the v2 grammar: the resumed review reads the report
    /// digest out of a patch-bound detail, and a corrupted detail refuses
    /// instead of handing back a mangled digest.
    #[test]
    fn passing_verify_report_reads_back_from_the_patch_bound_detail() {
        let mut escalated = exhaustion_fixture();
        let check = |detail: &str| contracts::Checks {
            deterministic: Some(vec![contracts::CheckResult {
                name: "verify:attempt:2".to_owned(),
                result: CheckResultValue::Pass,
                detail: Some(detail.to_owned()),
            }]),
            probabilistic: None,
            independent: None,
        };
        escalated.checks = Some(check(&format!(
            "verify-report.v1={},patch={}",
            digest_of(0x66),
            digest_of(0x31)
        )));
        assert_eq!(
            latest_passing_verify_report(&escalated).unwrap(),
            digest_of(0x66)
        );
        escalated.checks = Some(check(&format!(
            "verify-report.v1={},patched={}",
            digest_of(0x66),
            digest_of(0x31)
        )));
        let error = latest_passing_verify_report(&escalated).unwrap_err();
        assert!(error.contains("unrecognized field"), "{error}");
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
            ok_outcome(StageVerdict::Pass, &[(VERIFY_REPORT_ARTIFACT, 0x45)]),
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
        // The take resumes where it stopped: fix attempt 3, the first
        // verify round (pre-verify terminals restore zero verify priors),
        // review attempt 4 (the granted loop), then the first test attempt.
        assert_eq!(
            driver.log,
            vec![
                (ExecStage::Fix, 3),
                (ExecStage::Verify, 1),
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
            ok_outcome(StageVerdict::Pass, &[(VERIFY_REPORT_ARTIFACT, 0x45)]),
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
        // Gap #79: the granted loop ran (the fix reached its invocation),
        // so the terminal records one exercised loop and the grant is
        // consumed by USE — this exhaustion is not re-armable.
        assert_eq!(recorded_exercised_review_loops(&envelope), Some(1));
        assert!(grant_consumed_by_terminal(&envelope));
        assert!(!never_exercised_grant_terminal(&envelope));
        assert!(review_loop_grant_spent(std::iter::once(&envelope), None));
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
                ok_outcome(StageVerdict::Pass, &[(VERIFY_REPORT_ARTIFACT, 0x45)]),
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

    // ---------------- grants consumed by use (gap #79) ----------------

    /// The exercised-loops measure grammar is frozen and round-trips; the
    /// re-arm workflow key grammar is likewise frozen.
    #[test]
    fn exercised_measure_and_rearm_key_grammars_are_exact() {
        assert_eq!(
            exercised_review_loops_measure(0),
            "exercised-review-loops: 0"
        );
        let mut envelope = escalated_fixture("fix");
        envelope.outcome.measures = Some(vec![
            "unrelated".to_owned(),
            exercised_review_loops_measure(2),
        ]);
        assert_eq!(recorded_exercised_review_loops(&envelope), Some(2));
        envelope.outcome.measures = None;
        assert_eq!(recorded_exercised_review_loops(&envelope), None);

        let request_id = Uuid::parse_str("01920000-0000-7000-8000-000000000001").unwrap();
        assert_eq!(
            rearm_resume_workflow_key(request_id, "sha256:ab"),
            "01920000-0000-7000-8000-000000000001:rearm:sha256:ab"
        );
    }

    /// The pre-invocation defect predicate matches exactly the taxonomies
    /// the stage runner maps to `FailBeforeInvocation` — asserted against
    /// the taxonomy table itself so the list cannot drift — in either
    /// casing, and nothing else: everything ambiguous counts as possibly
    /// invoked, fail-closed.
    #[test]
    fn pre_invocation_defects_mirror_the_taxonomy_table() {
        use stage_runner::{FailureTaxonomy, TaxonomyAction, taxonomy_action};
        let all = [
            FailureTaxonomy::Transport,
            FailureTaxonomy::Format,
            FailureTaxonomy::Substantive,
            FailureTaxonomy::BudgetAdmissionRefused,
            FailureTaxonomy::BudgetFirstCallRefused,
            FailureTaxonomy::BudgetMidStageRefused,
            FailureTaxonomy::BudgetClampTruncation,
            FailureTaxonomy::BudgetTurnCap,
            FailureTaxonomy::BudgetWallTimeCap,
            FailureTaxonomy::BudgetDailyCeiling,
            FailureTaxonomy::Tooling,
            FailureTaxonomy::SecurityEvent,
        ];
        for class in all {
            let defect = format!("stage-failure ({class:?}): detail");
            assert_eq!(
                pre_invocation_defect(&defect),
                taxonomy_action(class) == TaxonomyAction::FailBeforeInvocation,
                "{defect}"
            );
        }
        assert!(pre_invocation_defect(
            "stage-failure (budgetdailyceiling): lowercase token"
        ));
        for not_provable in [
            "in-doubt-operation: outcome unknown",
            "review-hold-exhaustion: held 4 times",
            "free text",
            "stage-failure (malformed",
        ] {
            assert!(!pre_invocation_defect(not_provable), "{not_provable}");
        }
    }

    /// The consumption rule over single terminals: converged used its
    /// grant; escalated with a recorded zero exercise count did not; any
    /// positive count did; a terminal WITHOUT the measure (every record
    /// written before this ticket) counts as consumed, fail-closed.
    #[test]
    fn grant_consumption_is_exercised_aware_and_fails_closed_on_legacy_records() {
        let mut terminal = exhaustion_fixture();
        terminal.outcome.measures = Some(vec![
            resume_basis_measure(&digest_of(0xd0)),
            granted_review_loops_measure(1),
            exercised_review_loops_measure(0),
        ]);
        assert!(review_loop_grant_terminal(&terminal));
        assert!(!grant_consumed_by_terminal(&terminal));
        assert!(never_exercised_grant_terminal(&terminal));
        assert!(!review_loop_grant_spent(std::iter::once(&terminal), None));

        // Legacy shape: grant measure, no exercised measure.
        let mut legacy = terminal.clone();
        legacy.outcome.measures = Some(vec![
            resume_basis_measure(&digest_of(0xd0)),
            granted_review_loops_measure(1),
        ]);
        assert!(grant_consumed_by_terminal(&legacy));
        assert!(!never_exercised_grant_terminal(&legacy));
        assert!(review_loop_grant_spent(std::iter::once(&legacy), None));

        // Any positive exercise count is spent.
        let mut exercised = terminal.clone();
        exercised.outcome.measures.as_mut().unwrap().pop();
        exercised
            .outcome
            .measures
            .as_mut()
            .unwrap()
            .push(exercised_review_loops_measure(1));
        assert!(grant_consumed_by_terminal(&exercised));

        // A grant armed with no terminal yet (resolution record only) is
        // in flight: spent, fail-closed.
        let mut resolution = escalated_fixture("review");
        resolution.outcome.status = OutcomeStatus::Pending;
        resolution.outcome.escalation = None;
        resolution.outcome.measures = Some(vec![granted_review_loops_measure(1)]);
        assert!(!review_loop_grant_terminal(&resolution));
        assert!(review_loop_grant_spent(std::iter::once(&resolution), None));

        // The caller's own disposition is excluded, so a resume replay
        // never reads its own grant resolution as foreign.
        let mut own = escalated_fixture("review");
        own.outcome.status = OutcomeStatus::Pending;
        own.outcome.escalation = None;
        own.outcome.measures = Some(vec![
            resume_basis_measure(&digest_of(0xd0)),
            granted_review_loops_measure(1),
        ]);
        assert!(!review_loop_grant_spent(
            std::iter::once(&own),
            Some(&digest_of(0xd0))
        ));
        assert!(review_loop_grant_spent(
            std::iter::once(&own),
            Some(&digest_of(0xd1))
        ));

        // Dead-generation counting: never-exercised terminals citing OTHER
        // dispositions count; the current one does not.
        assert_eq!(
            dead_rearm_generations(std::iter::once(&terminal), &digest_of(0xd1)),
            1
        );
        assert_eq!(
            dead_rearm_generations(std::iter::once(&terminal), &digest_of(0xd0)),
            0
        );
    }

    /// Gap #79 end to end at the engine: generation 1 of a granted resume
    /// dies before its first model invocation (the daily ceiling refuses
    /// the fix dispatch), so its terminal records ZERO exercised loops and
    /// the grant is NOT consumed; generation 2 re-submits the RECORDED
    /// grant under a new disposition with the dead generation's fix
    /// dispatch skipped, and the granted loop then runs to convergence —
    /// consuming the grant. Without the dead-generation bump, generation 2
    /// would collide with the dead dispatch row and park in doubt.
    #[tokio::test]
    async fn rearmed_grant_runs_after_a_pre_invocation_death() {
        let state = FakeState::default();
        let blobs = FakeBlobs::default();

        // Generation 1: the fix dispatch dies at admission.
        let facts_gen1 = fix_facts(1);
        let evidence_gen1 = FakeEvidence::default();
        let mut driver_gen1 = ScriptedDriver::new(vec![Err(DriverFailure {
            taxonomy: "BudgetDailyCeiling".to_owned(),
            detail: "factory daily spend ceiling exhausted".to_owned(),
        })]);
        let dead = run_fix_resume(
            &facts_gen1,
            &mut driver_gen1,
            &state,
            &blobs,
            &evidence_gen1,
        )
        .await
        .unwrap();
        let TerminalOutcome::Escalated { gate, defects, .. } = &dead.outcome else {
            panic!("expected escalation, got {:?}", dead.outcome);
        };
        assert_eq!(gate, "fix");
        assert!(
            defects[0].starts_with("stage-failure (BudgetDailyCeiling):"),
            "{defects:?}"
        );
        let dead_envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&dead.envelope).unwrap();
        assert_eq!(recorded_exercised_review_loops(&dead_envelope), Some(0));
        assert_eq!(recorded_review_loop_grant(&dead_envelope), Some(1));
        assert!(never_exercised_grant_terminal(&dead_envelope));
        assert!(
            !review_loop_grant_spent(std::iter::once(&dead_envelope), None),
            "a never-exercised grant is not consumed"
        );

        // Without the dead-generation bump the re-arm would re-dispatch
        // fix at the dead generation's attempt number and park in doubt.
        let gen2_disposition = digest_of(0xd1);
        let stale_priors = fix_resume_priors(&dead_envelope).unwrap();
        let mut stale_facts = fix_facts(1);
        stale_facts.escalated = dead_envelope.clone();
        stale_facts.disposition_digest = gen2_disposition.clone();
        stale_facts.priors = stale_priors;
        let evidence_stale = FakeEvidence::default();
        let mut idle_driver = ScriptedDriver::new(vec![]);
        let in_doubt = run_fix_resume(
            &stale_facts,
            &mut idle_driver,
            &state,
            &blobs,
            &evidence_stale,
        )
        .await
        .unwrap();
        let TerminalOutcome::Escalated { defects, .. } = &in_doubt.outcome else {
            panic!("expected in-doubt escalation, got {:?}", in_doubt.outcome);
        };
        assert!(defects[0].starts_with("in-doubt-operation:"), "{defects:?}");
        assert!(idle_driver.log.is_empty());

        // Generation 2 proper: priors bumped past the dead generation
        // (exactly what `fix_resume_facts` derives via
        // `dead_rearm_generations`), full grant re-submitted.
        let mut facts_gen2 = fix_facts(1);
        facts_gen2.escalated = dead_envelope.clone();
        facts_gen2.disposition_digest = gen2_disposition.clone();
        facts_gen2.priors = stale_priors;
        facts_gen2.priors.fix_attempts =
            facts_gen2
                .priors
                .fix_attempts
                .saturating_add(dead_rearm_generations(
                    std::iter::once(&dead_envelope),
                    &gen2_disposition,
                ));
        let evidence_gen2 = FakeEvidence::default();
        let mut driver_gen2 = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Report, &[(PATCH_ARTIFACT, 0x50)]),
            ok_outcome(StageVerdict::Pass, &[(VERIFY_REPORT_ARTIFACT, 0x55)]),
            ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x51)]),
            ok_outcome(
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
            ),
        ]);
        let terminal = run_fix_resume(
            &facts_gen2,
            &mut driver_gen2,
            &state,
            &blobs,
            &evidence_gen2,
        )
        .await
        .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        // The dead generation dispatched fix attempt 3; the re-arm skips
        // past it and the granted review loop runs at attempt 4.
        assert_eq!(
            driver_gen2.log,
            vec![
                (ExecStage::Fix, 4),
                (ExecStage::Verify, 1),
                (ExecStage::Review, 4),
                (ExecStage::Test, 1)
            ]
        );
        let converged: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        // One resume basis, one grant, no stale exercise count: the dead
        // generation's bookkeeping was stripped before the fresh basis.
        assert_eq!(cited_disposition_digest(&converged), Some(gen2_disposition));
        assert_eq!(recorded_review_loop_grant(&converged), Some(1));
        assert_eq!(recorded_exercised_review_loops(&converged), None);
        // The chain is now spent: the latest grant terminal converged.
        assert!(review_loop_grant_spent(
            [&dead_envelope, &converged].into_iter(),
            None
        ));
    }

    // ---------------- review-budget grant (gap #88) ----------------

    /// A budget-dead review: the take reached review attempt 2 over a fix
    /// output that PASSED verify, and the review stage itself died on its
    /// own turn cap. The work product exists; only the judgment is
    /// missing.
    fn budget_exhaustion_fixture() -> EvidenceEnvelopeV2 {
        let mut escalated = escalated_fixture("review");
        escalated.outcome.escalation = Some(EscalationRecordV1 {
            gate: "review".to_owned(),
            iterations: 2,
            defects: vec![
                "stage-failure (BudgetTurnCap): turn cap exceeded after 12 gateway \
                 request(s); agent exit 1; stderr tail: failed to record rollout items"
                    .to_owned(),
            ],
            disposition: None,
        });
        escalated.stages = vec![
            stage_record_v1(&probabilistic_record(
                ExecStage::Code,
                1,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x10),
            )),
            stage_record_v1(&probabilistic_record(
                ExecStage::Review,
                1,
                StageVerdict::Hold,
                (REVIEW_FINDINGS_ARTIFACT, 0x21),
            )),
            stage_record_v1(&probabilistic_record(
                ExecStage::Fix,
                1,
                StageVerdict::Report,
                (PATCH_ARTIFACT, 0x31),
            )),
        ];
        escalated.checks = Some(contracts::Checks {
            deterministic: Some(vec![contracts::CheckResult {
                name: "verify:attempt:1".to_owned(),
                result: CheckResultValue::Pass,
                detail: Some(format!("{VERIFY_REPORT_ARTIFACT}={}", digest_of(0x45))),
            }]),
            probabilistic: None,
            independent: None,
        });
        escalated
    }

    fn budget_facts() -> ReviewBudgetResumeFacts {
        let escalated = budget_exhaustion_fixture();
        let priors = fix_resume_priors(&escalated).expect("fixture priors derive");
        ReviewBudgetResumeFacts {
            escalated,
            disposition_digest: digest_of(0xd1),
            limits: LoopLimits {
                review_max_loops: 3,
                test_max_loops: 2,
                verify_max_loops: 3,
            },
            budget_usd: 10.0,
            ticket_digest: digest_of(0xb0),
            test_command_digest: digest_of(0x20),
            verify_command_digest: digest_of(0x25),
            patch_digest: digest_of(0x31),
            verify_report_digest: digest_of(0x45),
            priors,
        }
    }

    /// AC2: the measure grammar mirrors `granted-review-loops` exactly,
    /// and the extension factor is fixed.
    #[test]
    fn budget_grant_measure_grammar_and_factor_are_exact() {
        assert_eq!(
            granted_review_budget_measure(),
            "granted-review-budget: 1.5x"
        );
        assert_eq!(REVIEW_BUDGET_EXTENSION_LABEL, "1.5x");
        // The driver applies the same fixed factor to whichever cap it
        // extends; integer division rounds the half down, and the
        // arithmetic saturates rather than wrapping.
        assert_eq!(extended_review_cap(0), 0);
        assert_eq!(extended_review_cap(1), 1);
        assert_eq!(extended_review_cap(2), 3);
        assert_eq!(extended_review_cap(12), 18);
        assert_eq!(extended_review_cap(900), 1350);
        assert_eq!(extended_review_cap(u64::MAX), u64::MAX);
    }

    /// AC3(a)(b): the grant is refused on a review-hold exhaustion (that
    /// is `--grant-review-loops`' subject) and on any budget death that
    /// did not escalate at the review gate.
    #[test]
    fn only_a_review_stage_budget_stop_at_the_review_gate_is_budget_grantable() {
        assert!(grantable_review_budget_exhaustion(
            &budget_exhaustion_fixture()
        ));

        // (a) A review-hold exhaustion carries no budget-stop defect.
        assert!(!grantable_review_budget_exhaustion(&exhaustion_fixture()));

        // (b) A code-stage budget death escalates at the code gate.
        let mut code_budget = budget_exhaustion_fixture();
        code_budget.outcome.escalation = Some(EscalationRecordV1 {
            gate: "code".to_owned(),
            iterations: 1,
            defects: vec![
                "stage-failure (BudgetTurnCap): turn cap exceeded after 9 gateway \
                 request(s); agent exit 1; stderr tail: -"
                    .to_owned(),
            ],
            disposition: None,
        });
        assert!(!grantable_review_budget_exhaustion(&code_budget));

        // A review terminal carrying BOTH markers stays the loop grant's
        // subject: the hold exhaustion is the real story.
        let mut both = budget_exhaustion_fixture();
        both.outcome
            .escalation
            .as_mut()
            .unwrap()
            .defects
            .push(format!(
                "review-hold-exhaustion: review held 3 times; latest findings {}",
                digest_of(0x2f)
            ));
        assert!(!grantable_review_budget_exhaustion(&both));

        // Dispatch-time refusals and tooling deaths stay never re-armable
        // (Part C): their taxonomies are not review-stage budget stops.
        for defect in [
            "stage-failure (BudgetDailyCeiling): the UTC day is exhausted",
            "stage-failure (BudgetAdmission): the request budget is exhausted",
            "stage-failure (Tooling): the sandbox did not start",
            "budget turn cap exceeded",
        ] {
            let mut foreign = budget_exhaustion_fixture();
            foreign.outcome.escalation.as_mut().unwrap().defects = vec![defect.to_owned()];
            assert!(
                !grantable_review_budget_exhaustion(&foreign),
                "unexpectedly grantable: {defect}"
            );
        }
    }

    /// The verify report the dead review consumed is recoverable from the
    /// escalated terminal's own checks ledger — no database round-trip,
    /// so the recovery is replay-stable. Fail-closed when the ledger has
    /// nothing, when the latest round did not pass, or when the detail
    /// does not carry a digest.
    #[test]
    fn the_resumed_review_recovers_its_verify_report_from_the_checks_ledger() {
        let escalated = budget_exhaustion_fixture();
        assert_eq!(
            latest_passing_verify_report(&escalated).unwrap(),
            digest_of(0x45)
        );

        let mut none = budget_exhaustion_fixture();
        none.checks = None;
        assert!(
            latest_passing_verify_report(&none)
                .unwrap_err()
                .contains("no verify round")
        );

        // The LATEST round decides: an earlier pass does not rescue a
        // later fail.
        let mut failed = budget_exhaustion_fixture();
        failed.checks = Some(contracts::Checks {
            deterministic: Some(vec![
                contracts::CheckResult {
                    name: "verify:attempt:1".to_owned(),
                    result: CheckResultValue::Pass,
                    detail: Some(format!("{VERIFY_REPORT_ARTIFACT}={}", digest_of(0x45))),
                },
                contracts::CheckResult {
                    name: "verify:attempt:2".to_owned(),
                    result: CheckResultValue::Fail,
                    detail: Some(format!("{VERIFY_REPORT_ARTIFACT}={}", digest_of(0x46))),
                },
            ]),
            probabilistic: None,
            independent: None,
        });
        let failed_error = latest_passing_verify_report(&failed).unwrap_err();
        assert!(
            failed_error.contains("attempt 2") && failed_error.contains("did not"),
            "{failed_error}"
        );

        let mut detailless = budget_exhaustion_fixture();
        detailless.checks = Some(contracts::Checks {
            deterministic: Some(vec![contracts::CheckResult {
                name: "verify:attempt:1".to_owned(),
                result: CheckResultValue::Pass,
                detail: None,
            }]),
            probabilistic: None,
            independent: None,
        });
        assert!(
            latest_passing_verify_report(&detailless)
                .unwrap_err()
                .contains("records no")
        );
    }

    /// The resume request stays backward compatible: an absent flag
    /// deserializes to false, the serialized form omits it, and unknown
    /// fields are still denied.
    #[test]
    fn resume_request_tolerates_an_absent_budget_grant() {
        let json = format!(
            r#"{{"request_id":"{}","disposition_digest":"{}"}}"#,
            Uuid::now_v7(),
            digest_of(0xd1)
        );
        let parsed: ExecutionResumeRequest = serde_json::from_str(&json).unwrap();
        assert!(!parsed.granted_review_budget);
        assert_eq!(parsed.granted_review_loops, None);
        let round_trip = serde_json::to_string(&parsed).unwrap();
        assert!(
            !round_trip.contains("granted_review_budget"),
            "a plain resume keeps byte-identical wire bytes: {round_trip}"
        );

        let granted = ExecutionResumeRequest {
            request_id: parsed.request_id,
            disposition_digest: digest_of(0xd1),
            granted_review_loops: None,
            granted_review_budget: true,
        };
        let wire = serde_json::to_string(&granted).unwrap();
        assert!(wire.contains(r#""granted_review_budget":true"#), "{wire}");
    }

    /// AC2: the narration records BOTH the resume basis and the exact
    /// fixed extension before any resumed stage dispatches.
    #[test]
    fn budget_narration_carries_both_measures_exactly_and_validates() {
        let escalated = budget_exhaustion_fixture();
        let narration = review_budget_resume_narration_envelope(&escalated, &digest_of(0xd1));
        assert_eq!(narration.outcome.status, OutcomeStatus::Pending);
        assert!(narration.stages.is_empty());
        assert_eq!(
            narration.outcome.measures,
            Some(vec![
                format!("resume-basis: HumanVerdict {}", digest_of(0xd1)),
                "granted-review-budget: 1.5x".to_owned(),
            ])
        );
        let bytes = serde_json::to_vec(&narration).unwrap();
        evidence::validate_declared(&bytes)
            .expect("budget narration passes the declared validator");
    }

    /// AC2: an accept + budget grant resumes the SAME take at the review
    /// stage over the same pinned artifacts, and the terminal records the
    /// grant citing the disposition that authorized it.
    #[tokio::test]
    async fn budget_grant_reenters_at_review_over_the_same_pinned_inputs() {
        let facts = budget_facts();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![
            ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x41)]),
            ok_outcome(
                StageVerdict::Pass,
                &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
            ),
        ]);
        let terminal =
            run_review_budget_resume(&facts, &mut driver, &state, &blobs, &evidence_port)
                .await
                .unwrap();
        assert_eq!(
            terminal.outcome,
            TerminalOutcome::Converged {
                result_tree_digest: digest_of(0x14)
            }
        );
        // No fix, no re-verify: the review re-runs at the attempt that
        // died, then the take continues into its first test.
        assert_eq!(
            driver.log,
            vec![(ExecStage::Review, 2), (ExecStage::Test, 1)]
        );
        let claims = state.claims.lock().unwrap();
        assert_eq!(claims.get(RESULT_TREE_CLAIM_KEY), Some(&digest_of(0x14)));
        assert_eq!(evidence_port.narrations.lock().unwrap().len(), 1);
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(envelope.outcome.status, OutcomeStatus::Accepted);
        assert_eq!(
            envelope.outcome.acceptance_basis,
            Some(vec![AcceptanceBasis::AcceptanceTests]),
            "the model review issued its own Go under the extended caps"
        );
        assert!(carries_review_budget_grant(&envelope));
        assert_eq!(cited_disposition_digest(&envelope), Some(digest_of(0xd1)));
        evidence::validate_declared(&terminal.envelope)
            .expect("budget terminal passes the declared validator");
    }

    /// AC3(c): if the extended review dies on budget again, the
    /// escalation re-fires — shaped like a grantable budget exhaustion,
    /// but carrying the measure that marks the one grant spent. The
    /// resolve path refuses a second grant on exactly that evidence.
    #[tokio::test]
    async fn a_second_budget_death_refires_but_is_not_grantable_again() {
        let facts = budget_facts();
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut driver = ScriptedDriver::new(vec![Err(DriverFailure {
            taxonomy: "BudgetTurnCap".to_owned(),
            detail: "turn cap exceeded after 18 gateway request(s); agent exit 1; \
                     stderr tail: -"
                .to_owned(),
        })]);
        let terminal =
            run_review_budget_resume(&facts, &mut driver, &state, &blobs, &evidence_port)
                .await
                .unwrap();
        let envelope: EvidenceEnvelopeV2 = serde_json::from_slice(&terminal.envelope).unwrap();
        assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
        // The escalation re-fires at the review gate with a budget stop,
        // so it still LOOKS grantable...
        assert!(grantable_review_budget_exhaustion(&envelope));
        // ...but the grant is consumed by ARMING: the measure it carries
        // spends the one-time grant, and the refusal fires on a fresh
        // accept (a replay of THIS resume cites the same disposition and
        // passes through, so the appends stay idempotent).
        assert!(carries_review_budget_grant(&envelope));
        assert!(review_budget_grant_spent(std::iter::once(&envelope), None));
        assert!(review_budget_grant_spent(
            std::iter::once(&envelope),
            Some(&digest_of(0xd2))
        ));
        assert!(!review_budget_grant_spent(
            std::iter::once(&envelope),
            Some(&digest_of(0xd1))
        ));
    }

    /// AC4: the two grants are capped independently. A chain whose
    /// review-loop grant is spent leaves the review-budget grant
    /// available, and vice versa; each refusal fires on its own evidence.
    #[test]
    fn the_two_grant_caps_are_independent_and_fire_on_their_own_evidence() {
        let mut loop_granted = budget_exhaustion_fixture();
        loop_granted.outcome.measures = Some(vec![
            resume_basis_measure(&digest_of(0xd0)),
            granted_review_loops_measure(2),
        ]);
        assert!(review_loop_grant_spent(
            std::iter::once(&loop_granted),
            None
        ));
        assert!(!review_budget_grant_spent(
            std::iter::once(&loop_granted),
            None
        ));

        let mut budget_granted = budget_exhaustion_fixture();
        budget_granted.outcome.measures = Some(vec![
            resume_basis_measure(&digest_of(0xd1)),
            granted_review_budget_measure(),
        ]);
        assert!(review_budget_grant_spent(
            std::iter::once(&budget_granted),
            None
        ));
        assert!(!review_loop_grant_spent(
            std::iter::once(&budget_granted),
            None
        ));

        // Both spent: both refusals fire, on their own measures.
        let chain = [loop_granted, budget_granted];
        assert!(review_loop_grant_spent(chain.iter(), None));
        assert!(review_budget_grant_spent(chain.iter(), None));
    }

    /// The review-budget resume runs under its own deterministic workflow
    /// key — the bare-key instance already completed with the budget-dead
    /// terminal — and that key never collides with the gap #79 re-arm key.
    #[test]
    fn budget_resume_workflow_key_grammar_is_exact_and_distinct() {
        let request_id = Uuid::now_v7();
        let disposition = digest_of(0xd1);
        assert_eq!(
            review_budget_resume_workflow_key(request_id, &disposition),
            format!("{request_id}:review-budget:{disposition}")
        );
        assert_ne!(
            review_budget_resume_workflow_key(request_id, &disposition),
            rearm_resume_workflow_key(request_id, &disposition)
        );
        assert_ne!(
            review_budget_resume_workflow_key(request_id, &disposition),
            request_id.to_string()
        );
    }

    /// Replays converge: a re-run over the same durable facts produces
    /// byte-identical terminal evidence.
    #[tokio::test]
    async fn budget_resume_replays_converge_on_identical_terminal_bytes() {
        let facts = budget_facts();
        let script = || {
            vec![
                ok_outcome(StageVerdict::Go, &[(REVIEW_FINDINGS_ARTIFACT, 0x41)]),
                ok_outcome(
                    StageVerdict::Pass,
                    &[(TEST_REPORT_ARTIFACT, 0x13), (RESULT_TREE_ARTIFACT, 0x14)],
                ),
            ]
        };
        let state = FakeState::default();
        let blobs = FakeBlobs::default();
        let evidence_port = FakeEvidence::default();
        let mut first = ScriptedDriver::new(script());
        let one = run_review_budget_resume(&facts, &mut first, &state, &blobs, &evidence_port)
            .await
            .unwrap();
        let mut second = ScriptedDriver::new(script());
        let two = run_review_budget_resume(&facts, &mut second, &state, &blobs, &evidence_port)
            .await
            .unwrap();
        assert_eq!(one.envelope, two.envelope);
        assert_eq!(
            evidence_port.narrations.lock().unwrap().len(),
            1,
            "the narration append is once-only"
        );
    }
}
