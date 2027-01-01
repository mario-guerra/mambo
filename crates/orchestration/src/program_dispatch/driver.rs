//! The program-dispatch driver: one derived action per call, narrated on
//! the program chain before it is performed.
//!
//! The driver is deliberately thin. It owns no sequencing logic (that is
//! [`super::derive`]) and no per-ticket machinery (that is the existing
//! plan/execution/merge pipeline). It locks the program, assembles facts,
//! derives, writes the narration the next derivation will read, and hands
//! the caller the one submission to make.
//!
//! Write order is narrate-then-submit, and the member's planning request
//! id is derived rather than minted, so a crash between the two converges:
//! the next step sees a narrated lineage whose chain is empty and
//! re-submits under the identical workflow key, which Restate attaches to
//! rather than double-running.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use artifact_store::ArtifactStore;
use chrono::Utc;
use contracts::{
    AcceptanceBasis, EscalationRecord, EvidenceApprovalV1, EvidenceOutcome, OutcomeStatus,
    PROGRAM_EVIDENCE_SCHEMA_VERSION, PolicyDecisionValue, ProgramEvidenceEnvelope,
    REQUEST_SCHEMA_VERSION, RequestBudgets, RequestEnvelope, RequestRisk, RequestType, Requester,
    RiskTier,
};
use evidence::{EvidenceRecord, EvidenceStore};
use intake::{IntakeRecord, IntakeStore};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::facts::{ProgramDispatchContext, assemble_program_dispatch_facts};
use super::feature_sessions::{
    EdgeAmendment, EdgeAmendmentAction, SESSION_GRANT_GATE, SessionCheckpoint,
    SessionGrantDecision, apply_edge_amendments, check_program_seams, derive_session_grant,
    session_checkpoint_measures, session_grant_measure,
};
use super::{
    DispatchControl, PARK_MEASURE_PREFIX, PROGRAM_DISPATCH_GATE, ParkReason,
    ProgramDispatchDecision, ProgramDispatchFacts, ProgramDispatchRefusal, derive, lineage_measure,
    park_measure,
};
use crate::DurablePlanRequest;
use crate::autonomy::{self, AutonomyStep};
use crate::execution::ExecutionRequest;
use crate::execution::closure::{self, ClosureDecision};
use crate::plan_resume::{
    PlanRevisionBasis, REVISION_PLATEAU_LIMIT, revision_basis_measure, revision_plateau_measure,
};
use crate::program_authority::{AuthorityMember, load_chain_authority};
use crate::workflow::PlanningRequest;
use run_state::{RunStateStore, WorkflowKind};

/// Default checkout alias and context budget for a member plan, matching
/// the Gate P dispatch defaults so a member is planned exactly as a
/// hand-submitted ticket would be.
const DEFAULT_CHECKOUT_REF: &str = "mambo";
const DEFAULT_CONTEXT_BUDGET_BYTES: usize = 524_288;

/// The derived state word of one dispatch step, as the workflow and the
/// operator see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DispatchState {
    /// A member plan was narrated and must be submitted.
    Dispatch,
    /// One member is in flight; nothing else may move.
    Await,
    /// An operator paused the program.
    Paused,
    /// The program parked with an escalation.
    Parked,
    /// Every member is merged.
    Complete,
}

impl DispatchState {
    /// Whether the dispatch workflow may stop at this state. A paused
    /// program keeps polling so `mambo program resume` is all the operator
    /// needs; a parked or complete program does not.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Parked | Self::Complete)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dispatch => "dispatch",
            Self::Await => "await",
            Self::Paused => "paused",
            Self::Parked => "parked",
            Self::Complete => "complete",
        }
    }
}

/// The durable result of one dispatch step: what was derived, what the
/// caller must submit, and the operator sentence describing it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgramDispatchStep {
    pub state: DispatchState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planning_request_id: Option<Uuid>,
    /// The member plan to submit to `PlanWorkflow`, keyed by the member's
    /// derived planning request id. Present on a fresh dispatch and on the
    /// convergence re-submission of a narrated-but-unsubmitted member.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub submission: Option<DurablePlanRequest>,
    /// The evidence seq of the narration this step appended, when it
    /// appended one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence_seq: Option<i64>,
    /// The in-flight member's NEXT ticket, prepared by the intra-member
    /// progression probe: submit it one-way to the `ExecutionWorkflow`
    /// keyed by its deterministic request id, exactly as the plan-
    /// convergence hook does. Absent on every other step, and absent on
    /// journaled steps from before the field existed (serde default).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_submission: Option<ExecutionRequest>,
    pub detail: String,
}

/// Performs exactly one dispatch step for a program, under the program's
/// advisory lock so two drivers cannot both narrate a lineage. Without a
/// repository root there is no identity policy, so the intra-member
/// progression probe stays off — exactly the pre-probe behavior.
pub async fn program_dispatch_step(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
) -> Result<ProgramDispatchStep, String> {
    program_dispatch_step_with_autonomy(pool, artifacts, program_id, None, None).await
}

/// [`program_dispatch_step`] plus the intra-member progression probe: the
/// repository root locates the identity policy the probe's plan-autonomy
/// step enforces, so the await branch can approve (where risk-tiers.v0
/// permits a machine principal) and dispatch the in-flight member's next
/// ticket once its predecessors are accepted AND merged. The local
/// publication repository (`MAMBO_LOCAL_PUBLISH_REPO`, threaded from the
/// trusted runtime config exactly like the repository root) additionally
/// arms the delivery probe: accepted executions are published and their
/// merges driven through the bars-governed engine; absent, publish and
/// merge stay operator verbs — the pre-delivery behavior.
pub async fn program_dispatch_step_with_autonomy(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
    repository_root: Option<&Path>,
    local_publish_repository: Option<&Path>,
) -> Result<ProgramDispatchStep, String> {
    let mut lock_tx = pool
        .begin()
        .await
        .map_err(|error| format!("advisory lock begin failed: {error}"))?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(dispatch_lock_key(program_id))
        .execute(lock_tx.as_mut())
        .await
        .map_err(|error| format!("advisory lock failed: {error}"))?;
    let result = program_dispatch_step_locked(
        pool,
        artifacts,
        program_id,
        repository_root,
        local_publish_repository,
    )
    .await;
    // The lock transaction writes nothing; the rollback only releases it.
    let _ = lock_tx.rollback().await;
    result
}

/// Default and maximum bounded DAG concurrency for `program_dispatch`.
/// Defaults to `2` (safe for heavy Rust builds on a laptop); configurable up
/// to `4` via `MAMBO_PROGRAM_MAX_CONCURRENCY` for lightweight TS/Next.js epics
/// whose sandboxes spend most of their wall time waiting on LLM HTTP responses.
const DEFAULT_PROGRAM_MAX_CONCURRENCY: usize = 2;
const HARD_CAP_PROGRAM_MAX_CONCURRENCY: usize = 4;

fn program_max_concurrency() -> usize {
    parse_program_max_concurrency(
        std::env::var("MAMBO_PROGRAM_MAX_CONCURRENCY")
            .ok()
            .as_deref(),
    )
}

/// Parses the concurrency knob: absent or unparseable falls back to the
/// default (`2`), and every parsed value is clamped to `1..=4`.
fn parse_program_max_concurrency(raw: Option<&str>) -> usize {
    raw.and_then(|value| value.trim().parse::<usize>().ok())
        .map(|value| value.clamp(1, HARD_CAP_PROGRAM_MAX_CONCURRENCY))
        .unwrap_or(DEFAULT_PROGRAM_MAX_CONCURRENCY)
}

/// Run-key suffix of the dependency-aware dispatch driver, deterministic
/// per program (`{id}--dispatch-1`).
pub const DISPATCH_RUN_SUFFIX: &str = "--dispatch-1";

/// Step stamped on a dispatch row re-armed by an escalation resolution.
pub const DISPATCH_REARM_STEP: &str = "dispatch-rearmed";

/// The outcome of an escalation-resolution re-arm attempt, returned to
/// both operator surfaces for observability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchRearmOutcome {
    /// The dispatch row moved (terminal or parked -> in-flight).
    Rearmed,
    /// The program is paused; no dispatch-row update was attempted.
    Paused,
    /// The request does not belong to a ratified program.
    NoRatifiedProgram,
    /// The conditional update touched no row (already in-flight, absent,
    /// or awaiting human) — a clean no-op, never a double-enqueue.
    NoTransition,
}

async fn program_dispatch_step_locked(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
    repository_root: Option<&Path>,
    local_publish_repository: Option<&Path>,
) -> Result<ProgramDispatchStep, String> {
    let context = assemble_program_dispatch_facts(pool, artifacts, program_id).await?;
    let max_in_flight = program_max_concurrency();
    let decision = super::derive_with_concurrency(&context.facts, max_in_flight)
        .map_err(|refusal| refusal.to_string())?;
    match decision {
        ProgramDispatchDecision::Paused => Ok(ProgramDispatchStep {
            state: DispatchState::Paused,
            member_id: None,
            planning_request_id: None,
            submission: None,
            evidence_seq: None,
            execution_submission: None,
            detail: format!(
                "program {program_id} is paused; `mambo program resume {program_id}` \
                 releases it"
            ),
        }),
        ProgramDispatchDecision::Await {
            member_id,
            planning_request_id,
        } => {
            await_step(
                pool,
                &context,
                &member_id,
                planning_request_id,
                repository_root,
                local_publish_repository,
            )
            .await
        }
        ProgramDispatchDecision::Complete => complete_step(pool, &context, program_id).await,
        ProgramDispatchDecision::Park { reason } => {
            park_step(pool, &context, program_id, &reason).await
        }
        ProgramDispatchDecision::Dispatch {
            member_id,
            attempt,
            planning_request_id,
            member_tier,
            approval: _,
        } => {
            dispatch_step(
                pool,
                &context,
                &member_id,
                attempt,
                planning_request_id,
                member_tier,
                repository_root,
                local_publish_repository,
            )
            .await
        }
    }
}

/// A member is in flight. The driver owes two things here. Convergence:
/// a lineage narrated with an empty member chain means a crash landed
/// between the narration and the submission, so the submission is handed
/// back for an idempotent repeat. And intra-member progression: once the
/// member's own plan closure names its next ticket and every converged
/// predecessor carries a performed-merge record, one plan-autonomy step
/// approves (where policy permits a machine principal) and prepares the
/// dispatch, so a multi-ticket member no longer waits for a human
/// `mambo approve plan` + `mambo execute` between its own tickets.
async fn await_step(
    pool: &sqlx::PgPool,
    context: &ProgramDispatchContext,
    member_id: &str,
    planning_request_id: Uuid,
    repository_root: Option<&Path>,
    local_publish_repository: Option<&Path>,
) -> Result<ProgramDispatchStep, String> {
    let evidence = EvidenceStore::new(pool.clone());
    let submitted = !evidence
        .get_by_request_id(&planning_request_id.to_string())
        .await
        .map_err(|error| error.to_string())?
        .is_empty();
    let submission = if submitted {
        None
    } else {
        // A crash-window re-submission must converge on the SAME shape the
        // arming narration promised: a take narrated with a
        // `revision-basis:` measure is rebuilt as a revision take.
        let revision = match context.narrated_revision_bases.get(&planning_request_id) {
            None => None,
            Some(narrated_digest) => {
                let candidate = context
                    .revision_candidates
                    .get(member_id)
                    .filter(|candidate| candidate.terminal_digest == *narrated_digest)
                    .ok_or_else(|| {
                        format!(
                            "member {member_id} was narrated as a revision of terminal \
                             {narrated_digest}, but the member's newest rejected take no \
                             longer derives that basis; refusing to converge on a \
                             different draft"
                        )
                    })?;
                Some(PlanRevisionBasis {
                    rejected_planning_request_id: candidate.rejected_planning_request_id,
                    disposition_digest: candidate.disposition_digest.clone(),
                })
            }
        };
        let mut request = member_plan_request(
            context,
            member_id,
            planning_request_id,
            repository_root,
            local_publish_repository,
        )?;
        if revision.is_some() {
            request.operator_guidance = None;
        }
        record_member_intake(pool, &request).await?;
        Some(DurablePlanRequest { request, revision })
    };
    // The merge-recovery sweep runs first for every running member take
    // that is accepted, published, and missing terminal merge evidence.
    // It uses the same engine gate and retry/terminal policy as the
    // execution-converged hook, and is idempotent on repeated polls.
    let mut merge_recovery = Vec::new();
    if let (Some(root), Some(publish_repository)) = (repository_root, local_publish_repository) {
        match program_dispatch_merge_recovery(pool, context, root, publish_repository).await {
            Ok(outcomes) => {
                for outcome in outcomes {
                    if !matches!(
                        outcome.action,
                        crate::engine::AutoMergeTakeOutcome::Skipped(_)
                    ) {
                        merge_recovery.push(format!(
                            "{}: {}",
                            outcome.member_id,
                            outcome.action.detail(outcome.execution_request_id)
                        ));
                    }
                }
            }
            Err(error) => merge_recovery.push(format!("merge recovery held: {error}")),
        }
    }
    // The intra-member progression probe runs only for submitted members
    // and only when the caller supplied a repository root (no root, no
    // identity policy, no autonomy — the pre-probe behavior). When bounded
    // DAG concurrency has multiple members in flight, probe each running
    // member so neither stalls waiting on the other.
    let (execution_submission, progression) = match (submitted, repository_root) {
        (true, Some(root)) => {
            let mut probe_ids = vec![planning_request_id];
            if let Ok(queue) =
                super::derive_queue_with_limit(&context.facts, program_max_concurrency())
            {
                for (_, status) in queue.statuses {
                    if let super::MemberStatus::Running {
                        planning_request_id: other_id,
                    } = status
                        && !probe_ids.contains(&other_id)
                    {
                        probe_ids.push(other_id);
                    }
                }
            }
            let mut chosen: (Option<ExecutionRequest>, Option<String>) = (None, None);
            for probe_id in probe_ids {
                let res = intra_member_progression_probe(
                    pool,
                    context,
                    root,
                    local_publish_repository,
                    probe_id,
                )
                .await;
                if res.0.is_some() {
                    chosen = res;
                    break;
                }
                if chosen.1.is_none() && res.1.is_some() {
                    chosen = res;
                }
            }
            chosen
        }
        _ => (None, None),
    };
    let mut detail = if submitted {
        format!("member {member_id} is in flight as plan {planning_request_id}")
    } else {
        format!(
            "member {member_id} was narrated as plan {planning_request_id} but carries no \
             evidence; re-submitting under the same derived key"
        )
    };
    for note in merge_recovery {
        detail.push_str("; ");
        detail.push_str(&note);
    }
    if let Some(progression) = progression {
        detail.push_str("; ");
        detail.push_str(&progression);
    }
    Ok(ProgramDispatchStep {
        state: DispatchState::Await,
        member_id: Some(member_id.to_owned()),
        planning_request_id: Some(planning_request_id),
        submission,
        evidence_seq: None,
        execution_submission,
        detail,
    })
}

/// What the intra-member progression probe may do for the in-flight
/// member, derived purely from the member plan's closure decision and
/// whether every converged take in its lineage already carries a
/// performed-merge record. Progression never outruns the merge engine:
/// ticket N+1 builds atop ticket N's MERGED work (the b309e58 re-pin), so
/// an unmerged predecessor holds — which is also what keeps every
/// merge-bars hold (sampled routing, unmet predicates, demotion, T3
/// mandatory) authoritative here without this module reading the bars at
/// all: no performed-merge record, no next ticket.
#[derive(Debug, PartialEq, Eq)]
enum IntraMemberEligibility {
    /// Closure names the next ticket and every predecessor is merged:
    /// drive one plan-autonomy step.
    DriveNextTicket,
    /// Nothing to drive this poll; the optional sentence narrates why in
    /// the operator-facing step detail.
    Hold(Option<String>),
}

fn intra_member_eligibility(
    decision: &ClosureDecision,
    lineage_merged: bool,
) -> IntraMemberEligibility {
    match decision {
        ClosureDecision::NextMember {
            ticket_index,
            member_id,
        } => {
            if lineage_merged {
                IntraMemberEligibility::DriveNextTicket
            } else if *ticket_index == 0 {
                // The first dispatch belongs to the plan-convergence hook
                // (and, for T2+ members, to ADR-0012's fresh-human-approval
                // bound enforced by the lineage reader); the await loop
                // never fronts it.
                IntraMemberEligibility::Hold(None)
            } else {
                IntraMemberEligibility::Hold(Some(format!(
                    "ticket {member_id} (index {ticket_index}) waits for its predecessors' \
                     performed merges"
                )))
            }
        }
        ClosureDecision::PublicationParked {
            member_id,
            execution_request_id,
            ..
        } => IntraMemberEligibility::Hold(Some(format!(
            "ticket {member_id} awaits publication of execution {execution_request_id} \
             (`mambo publish {execution_request_id}`)"
        ))),
        ClosureDecision::GateParked {
            member_id, gate, ..
        } => IntraMemberEligibility::Hold(Some(format!(
            "ticket {member_id} awaits its {gate} gate-GO release"
        ))),
        ClosureDecision::Complete => {
            if lineage_merged {
                // Fully merged: the next facts assembly reads the member
                // as Merged and cross-member dispatch takes over.
                IntraMemberEligibility::Hold(None)
            } else {
                IntraMemberEligibility::Hold(Some(
                    "every ticket is accepted; awaiting the final performed merge".to_owned(),
                ))
            }
        }
        // Escalations and in-doubt executions already park through the
        // lineage state and the program park derivation.
        ClosureDecision::EscalationParked { .. } | ClosureDecision::InDoubt { .. } => {
            IntraMemberEligibility::Hold(None)
        }
    }
}

/// What the delivery probe may do for the in-flight member this poll,
/// derived purely from the closure decision and the merged-lineage fact —
/// the same two inputs as [`intra_member_eligibility`], read one hold
/// earlier: a `PublicationParked` closure is exactly an accepted
/// execution missing its publication record, and a merged-lineage hold
/// behind a named next ticket (or behind completion) is exactly a
/// performed merge the engine still owes.
#[derive(Debug, PartialEq, Eq)]
enum DeliveryEligibility {
    /// An accepted execution awaits its publication record: publish it.
    Publish(Uuid),
    /// Converged takes owe performed merges: drive the merge engine for
    /// the first unmerged obligation.
    Merge,
    /// Nothing delivery can move this poll (gate releases, escalations,
    /// in-doubt executions, and the first dispatch stay where they are).
    Nothing,
}

fn delivery_eligibility(decision: &ClosureDecision, lineage_merged: bool) -> DeliveryEligibility {
    match decision {
        ClosureDecision::PublicationParked {
            execution_request_id,
            ..
        } => DeliveryEligibility::Publish(*execution_request_id),
        // Index 0 has no predecessors to merge; its dispatch belongs to
        // the plan-convergence hook, not to delivery.
        ClosureDecision::NextMember { ticket_index, .. }
            if *ticket_index > 0 && !lineage_merged =>
        {
            DeliveryEligibility::Merge
        }
        ClosureDecision::Complete if !lineage_merged => DeliveryEligibility::Merge,
        _ => DeliveryEligibility::Nothing,
    }
}

/// The merge step owed for the first unmerged obligation: decide fresh,
/// or — when a verdict is already on the chain and the merge still is
/// not — await the human release that verdict demands. Re-deciding a
/// parked request would append a duplicate verdict every poll, so an
/// existing verdict always parks here; `mambo merge approve` (digest-
/// bound) is the only release.
#[derive(Debug, PartialEq, Eq)]
enum MergeStep {
    Decide(Uuid),
    AwaitRelease {
        request_id: Uuid,
        verdict_digest: String,
    },
}

fn merge_step(first_unmerged: Option<(Uuid, Option<String>)>) -> Option<MergeStep> {
    match first_unmerged {
        None => None,
        Some((request_id, None)) => Some(MergeStep::Decide(request_id)),
        Some((request_id, Some(verdict_digest))) => Some(MergeStep::AwaitRelease {
            request_id,
            verdict_digest,
        }),
    }
}

/// The first converged-but-unmerged obligation of the lineage, paired
/// with its already-recorded verdict digest when one exists.
async fn first_unmerged_obligation(
    pool: &sqlx::PgPool,
    executions: &[crate::execution::closure::MemberExecution],
) -> Result<Option<MergeStep>, String> {
    let evidence = EvidenceStore::new(pool.clone());
    let unmerged = super::facts::unmerged_merge_obligations(&evidence, executions).await?;
    let Some(first) = unmerged.first().copied() else {
        return Ok(None);
    };
    let verdict = delivery::recorded_merge_verdict(pool, first).await?;
    Ok(merge_step(Some((first, verdict))))
}

/// Program-chain measure prefix recorded when publish admission refuses an
/// accepted execution deterministically (e.g. gitleaks secret guard,
/// cargo-deny advisory, or declaration mismatch) so `program_dispatch`
/// escalates instead of spinning forever on an immutable result tree.
pub(super) const PUBLISH_REFUSED_MEASURE_PREFIX: &str = "program-dispatch publish-refused ";

fn is_deterministic_publish_refusal(error: &str) -> bool {
    error.contains("secret guard refused:")
        || error.contains("dependency guard refused:")
        || error.contains("guard declaration")
        || error.contains("declarations base identity")
}

/// Publishes one accepted execution through the shared delivery
/// pipeline and narrates the outcome. Transient/tooling refusals stay a
/// narrated hold; deterministic admission refusals (secret/dependency/
/// declaration guards over an immutable sealed result tree) escalate on
/// the program chain at gate `publish-admission` so the lineage can be
/// rejected and retried instead of spinning forever.
async fn deliver_publication(
    pool: &sqlx::PgPool,
    program_context: &ProgramDispatchContext,
    repository_root: &Path,
    publish_repository: &Path,
    planning_request_id: Uuid,
    execution: Uuid,
) -> String {
    let publish_result = {
        let _gate = crate::engine::engine_merge_gate().await;
        delivery::publish_execution(pool, repository_root, publish_repository, execution).await
    };
    match publish_result {
        Ok(published) if published.reused => format!(
            "adopted the existing publication of execution {execution} on {} (head {})",
            published.branch, published.head_sha
        ),
        Ok(published) => format!(
            "published execution {execution} to {} (head {})",
            published.branch, published.head_sha
        ),
        Err(error) if is_deterministic_publish_refusal(&error) => {
            let measure =
                format!("{PUBLISH_REFUSED_MEASURE_PREFIX}{planning_request_id} {execution}");
            let escalation = EscalationRecord {
                gate: "publish-admission".to_owned(),
                iterations: 1,
                defects: vec![error.clone()],
            };
            match append_program_record(
                pool,
                program_context,
                OutcomeStatus::Escalated,
                None,
                Some(vec![measure]),
                Some(escalation),
            )
            .await
            {
                Ok(seq) => format!(
                    "autonomous publish refused deterministically and escalated on program chain \
                     (seq {seq}, gate publish-admission): {error}"
                ),
                Err(append_err) => format!(
                    "autonomous publish refused deterministically ({error}), and escalating on \
                     program chain failed: {append_err}"
                ),
            }
        }
        Err(error) => format!(
            "autonomous publish held: {error}; `mambo publish {execution}` remains available"
        ),
    }
}

/// Drives the owed merge step through the shared delivery pipeline and
/// narrates the outcome. The bars stay authoritative: a GO merges, a
/// sampled GO merges and queues its post-hoc review, and every hold
/// parks with the digest-bound approve verb — never bypassed. Every
/// operation that can update local `refs/heads/main` goes through the
/// engine-wide gate and the clean-checkout preflight inside the shared
/// auto-merge helper.
async fn deliver_merge(
    pool: &sqlx::PgPool,
    repository_root: &Path,
    publish_repository: &Path,
    step: MergeStep,
) -> String {
    match step {
        MergeStep::AwaitRelease {
            request_id,
            verdict_digest,
        } => format!(
            "merge of execution {request_id} awaits a human release of verdict \
             {verdict_digest}: `mambo merge approve {request_id} --approver <id> --digest \
             {verdict_digest}`"
        ),
        MergeStep::Decide(request_id) => {
            let outcome = crate::engine::auto_merge_take(
                pool,
                repository_root,
                publish_repository,
                request_id,
                Utc::now(),
            )
            .await;
            outcome.detail(request_id)
        }
    }
}

/// One execution take of a running program member, derived from the
/// program-dispatch context (the member's current running status plus the
/// execution request ids recorded for that take).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningMemberTake {
    pub member_id: String,
    pub planning_request_id: Uuid,
    pub execution_request_id: Uuid,
}

/// The result of one merge-recovery attempt for a running member take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeRecoveryOutcome {
    pub execution_request_id: Uuid,
    pub member_id: String,
    pub action: crate::engine::AutoMergeTakeOutcome,
}

/// Pure candidate selection for the program-dispatch merge sweep: an
/// execution take of a running member is recoverable only when it is
/// published, its terminal execute record is accepted, and its chain
/// carries neither `merge.event=performed` nor
/// `merge.decision=hold-for-human` (or another terminal merge record).
#[must_use]
pub fn merge_recovery_candidates(
    takes: &[RunningMemberTake],
    records_by_request: &BTreeMap<Uuid, Vec<EvidenceRecord>>,
    published: &BTreeSet<Uuid>,
) -> Vec<RunningMemberTake> {
    takes
        .iter()
        .filter(|take| {
            published.contains(&take.execution_request_id)
                && records_by_request
                    .get(&take.execution_request_id)
                    .is_some_and(|records| {
                        delivery::terminal_merge_evidence(records).is_none()
                            && delivery::terminal_execution_accepted(
                                take.execution_request_id,
                                records,
                            )
                    })
        })
        .cloned()
        .collect()
}

/// Runs `attempt` for every recoverable running-member take and returns
/// one outcome per attempted take. The caller supplies the real attempt
/// (or a deterministic fake in tests); selection re-reads the durable
/// facts every call, so repeated polls are idempotent: once the attempt
/// records `merge.event=performed` or a hold, the take drops out of the
/// candidate set.
pub async fn recover_merge_candidates_with<F, Fut>(
    takes: &[RunningMemberTake],
    records_by_request: &BTreeMap<Uuid, Vec<EvidenceRecord>>,
    published: &BTreeSet<Uuid>,
    mut attempt: F,
) -> Vec<MergeRecoveryOutcome>
where
    F: FnMut(Uuid) -> Fut,
    Fut: Future<Output = crate::engine::AutoMergeTakeOutcome>,
{
    let candidates = merge_recovery_candidates(takes, records_by_request, published);
    let mut outcomes = Vec::with_capacity(candidates.len());
    for take in candidates {
        let action = attempt(take.execution_request_id).await;
        outcomes.push(MergeRecoveryOutcome {
            execution_request_id: take.execution_request_id,
            member_id: take.member_id,
            action,
        });
    }
    outcomes
}

fn running_member_takes(
    context: &ProgramDispatchContext,
    queue: &super::ProgramQueue,
) -> Vec<RunningMemberTake> {
    let mut takes: Vec<RunningMemberTake> = Vec::new();
    for (member_id, status) in &queue.statuses {
        let super::MemberStatus::Running {
            planning_request_id,
        } = status
        else {
            continue;
        };
        let Some(take_facts) = context.takes.get(planning_request_id) else {
            continue;
        };
        for execution_request_id in &take_facts.execution_request_ids {
            if takes
                .iter()
                .any(|take| take.execution_request_id == *execution_request_id)
            {
                continue;
            }
            takes.push(RunningMemberTake {
                member_id: member_id.clone(),
                planning_request_id: *planning_request_id,
                execution_request_id: *execution_request_id,
            });
        }
    }
    takes
}

/// Program-dispatch sweep recovery for accepted, published running-member
/// takes missing terminal merge evidence. Idempotent across repeated
/// polls: once a take has `merge.event=performed` or
/// `merge.decision=hold-for-human` it is selected no more. Existing
/// dispatch transitions are untouched — the sweep only runs the shared
/// merge path for takes already in the running state.
pub async fn program_dispatch_merge_recovery(
    pool: &sqlx::PgPool,
    context: &ProgramDispatchContext,
    repository_root: &Path,
    publish_repository: &Path,
) -> Result<Vec<MergeRecoveryOutcome>, String> {
    let queue = super::derive_queue_with_limit(&context.facts, program_max_concurrency())
        .map_err(|refusal| refusal.to_string())?;
    let running = running_member_takes(context, &queue);
    if running.is_empty() {
        return Ok(Vec::new());
    }
    let evidence = EvidenceStore::new(pool.clone());
    let mut records_by_request: BTreeMap<Uuid, Vec<EvidenceRecord>> = BTreeMap::new();
    let mut published: BTreeSet<Uuid> = BTreeSet::new();
    for take in &running {
        if records_by_request.contains_key(&take.execution_request_id) {
            continue;
        }
        let records = evidence
            .get_by_request_id(&take.execution_request_id.to_string())
            .await
            .map_err(|error| error.to_string())?;
        records_by_request.insert(take.execution_request_id, records);
        let published_row: Option<(String,)> = sqlx::query_as(
            "SELECT result_tree_digest FROM publication_records WHERE request_id = $1::uuid",
        )
        .bind(take.execution_request_id.to_string())
        .fetch_optional(pool)
        .await
        .map_err(|error| format!("publication ledger read failed: {error}"))?;
        if published_row.is_some() {
            published.insert(take.execution_request_id);
        }
    }
    Ok(recover_merge_candidates_with(
        &running,
        &records_by_request,
        &published,
        |execution_request_id| {
            let pool = pool.clone();
            let root = repository_root.to_path_buf();
            let publish = publish_repository.to_path_buf();
            async move {
                crate::engine::auto_merge_take(
                    &pool,
                    &root,
                    &publish,
                    execution_request_id,
                    Utc::now(),
                )
                .await
            }
        },
    )
    .await)
}

/// One fail-open intra-member progression probe for the in-flight member:
/// when the member plan's own closure names the next ticket AND every
/// converged predecessor carries a performed-merge record, drive exactly
/// one [`autonomy::plan_autonomy_step`] — the same policy-gated
/// approve-and-dispatch machinery the plan-convergence hook and the CLI
/// verbs run — and hand back the prepared request for one-way submission.
/// Anything else (plan still planning, publication or merge pending, a
/// bars hold, T3 awaiting its human, a sequencer refusal) holds until the
/// next poll. The probe NEVER fails the await step: a progression defect
/// must park progression, not kill the program's dispatch workflow, and
/// every write it can cause is idempotent (reserved-approval reconcile,
/// deterministic execution id, `ON CONFLICT DO NOTHING` visibility), so
/// a crashed poll simply re-derives.
async fn intra_member_progression_probe(
    pool: &sqlx::PgPool,
    program_context: &ProgramDispatchContext,
    repository_root: &Path,
    local_publish_repository: Option<&Path>,
    planning_request_id: Uuid,
) -> (Option<ExecutionRequest>, Option<String>) {
    let key = planning_request_id.to_string();
    // No converged plan yet (or a rejected take awaiting re-arm): the
    // ordinary await case, nothing to narrate.
    let Ok(context) = autonomy::assemble_plan_facts(pool, &key).await else {
        return (None, None);
    };
    let decision = match closure::derive(&context.facts) {
        Ok(decision) => decision,
        Err(refusal) => {
            return (
                None,
                Some(format!("intra-member progression held: {refusal}")),
            );
        }
    };
    let evidence = EvidenceStore::new(pool.clone());
    let lineage_merged =
        match super::facts::member_merge_commit(&evidence, &context.facts.executions).await {
            Ok((merged, _)) => merged,
            Err(error) => {
                return (
                    None,
                    Some(format!("intra-member progression held: {error}")),
                );
            }
        };
    // The delivery probe fronts the eligibility hold: when the member's
    // own closure is waiting on a publication or a merge and the caller
    // supplied the local publication target, this is the poll that moves
    // it — one delivery action per poll, narrated, never failing the
    // step. No target, no delivery — publish and merge stay operator
    // verbs, exactly the pre-delivery behavior.
    if let Some(publish_repository) = local_publish_repository {
        match delivery_eligibility(&decision, lineage_merged) {
            DeliveryEligibility::Publish(execution) => {
                return (
                    None,
                    Some(
                        deliver_publication(
                            pool,
                            program_context,
                            repository_root,
                            publish_repository,
                            planning_request_id,
                            execution,
                        )
                        .await,
                    ),
                );
            }
            DeliveryEligibility::Merge => {
                match first_unmerged_obligation(pool, &context.facts.executions).await {
                    Ok(Some(step)) => {
                        return (
                            None,
                            Some(
                                deliver_merge(pool, repository_root, publish_repository, step)
                                    .await,
                            ),
                        );
                    }
                    // Nothing owed yet (or everything owed is merged and
                    // the lineage read raced): fall through to the
                    // ordinary hold narration.
                    Ok(None) => {}
                    Err(error) => {
                        return (None, Some(format!("delivery held: {error}")));
                    }
                }
            }
            DeliveryEligibility::Nothing => {}
        }
    }
    match intra_member_eligibility(&decision, lineage_merged) {
        IntraMemberEligibility::Hold(reason) => (None, reason),
        IntraMemberEligibility::DriveNextTicket => {
            let identity = match autonomy::load_identity_policy(repository_root) {
                Ok(identity) => identity,
                Err(error) => {
                    return (
                        None,
                        Some(format!("intra-member progression held: {error}")),
                    );
                }
            };
            // The locked autonomy step re-derives everything from durable
            // records; the eligibility gate above was only this probe's
            // reason to spend the step.
            match autonomy::plan_autonomy_step(pool, &identity, &key).await {
                Ok(AutonomyStep::Dispatch {
                    tier,
                    request,
                    member_id,
                    ticket_index,
                }) => {
                    let detail = format!(
                        "auto-dispatching ticket {member_id} (index {ticket_index}, tier {}) \
                         as execution {}",
                        tier.as_str(),
                        request.request_id
                    );
                    (Some(request), Some(detail))
                }
                Ok(AutonomyStep::AwaitingHuman { tier }) => (
                    None,
                    Some(format!(
                        "next ticket awaits an accountable human: tier {} requires \
                         `mambo approve plan` and `mambo execute` per {}",
                        tier.as_str(),
                        policy::POLICY_VERSION
                    )),
                ),
                // A concurrent driver advanced the plan between the gate
                // and the locked step; the durable records govern.
                Ok(AutonomyStep::Parked { .. }) => (None, None),
                Err(failure) => (
                    None,
                    Some(format!(
                        "intra-member progression held: {}",
                        failure.message
                    )),
                ),
            }
        }
    }
}

/// Narrates the member's lineage BEFORE the submission exists, so the next
/// derivation sees it whatever happens next.
#[allow(clippy::too_many_arguments)]
async fn dispatch_step(
    pool: &sqlx::PgPool,
    context: &ProgramDispatchContext,
    member_id: &str,
    attempt: u32,
    planning_request_id: Uuid,
    member_tier: RiskTier,
    repository_root: Option<&Path>,
    local_publish_repository: Option<&Path>,
) -> Result<ProgramDispatchStep, String> {
    let mut request = member_plan_request(
        context,
        member_id,
        planning_request_id,
        repository_root,
        local_publish_repository,
    )?;
    let arming = member_revision_arming(context, member_id);
    let mut measures = vec![lineage_measure(member_id, attempt, planning_request_id)];
    let (revision, mode) = match arming {
        RevisionArming::Revise {
            basis,
            terminal_digest,
        } => {
            // The basis document briefs the revision with the rejecting
            // rulings; carrying the disposition AGAIN as operator
            // guidance would double-inject it.
            request.operator_guidance = None;
            measures.push(revision_basis_measure(&terminal_digest));
            (Some(basis), "revision take")
        }
        RevisionArming::Plateau { consecutive } => {
            measures.push(revision_plateau_measure(consecutive));
            (None, "fresh take (revision plateau)")
        }
        RevisionArming::Fresh => (None, "fresh take"),
    };
    // The admission record must be durable BEFORE anything narrates or
    // submits the member (E3-01's fail-closed order, applied here).
    record_member_intake(pool, &request).await?;
    // A narration, not an acceptance: the program's own outcome stays
    // pending until every member has merged.
    let seq = append_program_record(
        pool,
        context,
        OutcomeStatus::Pending,
        None,
        Some(measures),
        None,
    )
    .await?;
    Ok(ProgramDispatchStep {
        state: DispatchState::Dispatch,
        member_id: Some(member_id.to_owned()),
        planning_request_id: Some(planning_request_id),
        submission: Some(DurablePlanRequest { request, revision }),
        evidence_seq: Some(seq),
        execution_submission: None,
        detail: format!(
            "dispatching member {member_id} ({}) as plan {planning_request_id} \
             (attempt {attempt}, {mode})",
            member_tier.as_str()
        ),
    })
}

/// How the next take for a member should be armed. Revision is the
/// default whenever the newest rejected take escalated at a revisable
/// quality gate (hill climbing); fresh generation returns on plateau —
/// consecutive rejected revisions mean the draft's trajectory has stalled
/// and anchoring on it would repeat the stall.
enum RevisionArming {
    Revise {
        basis: PlanRevisionBasis,
        terminal_digest: String,
    },
    Plateau {
        consecutive: u32,
    },
    Fresh,
}

fn member_revision_arming(context: &ProgramDispatchContext, member_id: &str) -> RevisionArming {
    revision_arming(
        context.revision_candidates.get(member_id),
        &context.consumed_revision_bases,
        context
            .consecutive_revision_rejections
            .get(member_id)
            .copied()
            .unwrap_or(0),
    )
}

/// The pure arming rule over one member's derived revision facts.
fn revision_arming(
    candidate: Option<&super::facts::RevisionCandidate>,
    consumed_bases: &std::collections::BTreeSet<String>,
    consecutive_revision_rejections: u32,
) -> RevisionArming {
    let Some(candidate) = candidate else {
        return RevisionArming::Fresh;
    };
    if !candidate.resumable {
        return RevisionArming::Fresh;
    }
    // One revision per rejected terminal: an already-consumed basis means
    // this rejection has been revised once already.
    if consumed_bases.contains(&candidate.terminal_digest) {
        return RevisionArming::Fresh;
    }
    if consecutive_revision_rejections >= REVISION_PLATEAU_LIMIT {
        return RevisionArming::Plateau {
            consecutive: consecutive_revision_rejections,
        };
    }
    RevisionArming::Revise {
        basis: PlanRevisionBasis {
            rejected_planning_request_id: candidate.rejected_planning_request_id,
            disposition_digest: candidate.disposition_digest.clone(),
        },
        terminal_digest: candidate.terminal_digest.clone(),
    }
}

/// Parks the program with an escalation, so it lands in the existing
/// escalation queue rather than a dispatch-specific one. Idempotent: an
/// identical park already at the head of the chain is not re-appended, so
/// a polling workflow does not grow the chain while an operator decides.
async fn park_step(
    pool: &sqlx::PgPool,
    context: &ProgramDispatchContext,
    program_id: Uuid,
    reason: &ParkReason,
) -> Result<ProgramDispatchStep, String> {
    let measure = park_measure(reason);
    let detail = reason.detail();
    let parked_at = latest_park_measure(pool, program_id)
        .await?
        .filter(|(_, latest)| *latest == measure)
        .map(|(seq, _)| seq);
    let seq = if let Some(seq) = parked_at {
        Some(seq)
    } else {
        Some(
            append_program_record(
                pool,
                context,
                OutcomeStatus::Escalated,
                None,
                Some(vec![measure]),
                Some(EscalationRecord {
                    gate: PROGRAM_DISPATCH_GATE.to_owned(),
                    iterations: 1,
                    defects: vec![detail.clone()],
                }),
            )
            .await?,
        )
    };
    Ok(ProgramDispatchStep {
        state: DispatchState::Parked,
        member_id: Some(reason.member_id().to_owned()),
        planning_request_id: None,
        submission: None,
        evidence_seq: seq,
        execution_submission: None,
        detail,
    })
}

/// Narrates program completion once. The completion measure doubles as the
/// idempotency marker.
async fn complete_step(
    pool: &sqlx::PgPool,
    context: &ProgramDispatchContext,
    program_id: Uuid,
) -> Result<ProgramDispatchStep, String> {
    let measure = format!(
        "program-dispatch complete {} member(s)",
        context.facts.authority.members.len()
    );
    let evidence = EvidenceStore::new(pool.clone());
    let completed_at = evidence
        .get_by_request_id(&program_id.to_string())
        .await
        .map_err(|error| error.to_string())?
        .iter()
        .find(|record| String::from_utf8_lossy(&record.envelope).contains(&measure))
        .map(|record| record.seq);
    let seq = if let Some(seq) = completed_at {
        Some(seq)
    } else {
        Some(
            append_program_record(
                pool,
                context,
                OutcomeStatus::Accepted,
                // Every member merged per its own chain; that is the
                // program's acceptance, inherited from the members'.
                Some(vec![AcceptanceBasis::MergedUnmodified]),
                Some(vec![measure]),
                None,
            )
            .await?,
        )
    };
    Ok(ProgramDispatchStep {
        state: DispatchState::Complete,
        member_id: None,
        planning_request_id: None,
        submission: None,
        evidence_seq: seq,
        execution_submission: None,
        detail: format!(
            "program {program_id} is complete: all {} member(s) merged per the evidence chain",
            context.facts.authority.members.len()
        ),
    })
}

/// Records an operator pause or resume on the program chain. The control
/// record is evidence, not configuration: the next derivation reads it
/// like any other fact.
pub async fn record_control(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
    control: DispatchControl,
) -> Result<(i64, bool), String> {
    let context = assemble_program_dispatch_facts(pool, artifacts, program_id).await?;
    let already_paused = context.facts.paused;
    let effective = match control {
        DispatchControl::Pause => !already_paused,
        DispatchControl::Resume => already_paused,
    };
    let seq = append_program_record(
        pool,
        &context,
        OutcomeStatus::Pending,
        None,
        Some(vec![control.measure()]),
        None,
    )
    .await?;
    Ok((seq, effective))
}

/// Records an operator seam-edge amendment on a parked/escalated program
/// (MAMBO-V2-05 `amend-edge`, spec §3/§6): a discovered seam becomes a
/// recorded edge without replanning. Fail-closed eligibility: the program
/// must be parked, escalated, or refused on a seam conflict — a healthy
/// program's ratified edges are not operator-editable. The amendment is
/// an operator-verb evidence record whose measure the next facts assembly
/// folds over the ratified edges; the manifest itself stays frozen.
/// Returns the appended record's seq and the seam conflict that REMAINS
/// after the amendment, when one does.
pub async fn record_amend_edge(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
    amendment: EdgeAmendment,
) -> Result<(i64, Option<String>), String> {
    let context = assemble_program_dispatch_facts(pool, artifacts, program_id).await?;
    let facts = &context.facts;
    for endpoint in [&amendment.from, &amendment.to] {
        if !facts
            .authority
            .members
            .iter()
            .any(|member| member.id == *endpoint)
        {
            return Err(format!(
                "amend-edge endpoint {endpoint} is not enumerated by the ratified authority"
            ));
        }
    }
    if amendment.from == amendment.to {
        return Err(format!(
            "amend-edge refuses the self-edge {0} -> {0}",
            amendment.from
        ));
    }
    let eligible = match derive(facts) {
        Err(ProgramDispatchRefusal::SeamConflict(_)) => true,
        Err(refusal) => return Err(refusal.to_string()),
        Ok(ProgramDispatchDecision::Park { .. }) => true,
        Ok(_) => false,
    };
    if !eligible {
        return Err(format!(
            "program {program_id} is neither parked nor seam-refused; amend-edge is an \
             escalation repair verb, not a live-program editor"
        ));
    }
    let amended = apply_edge_amendments(facts.edges.clone(), [amendment.clone()]);
    if amendment.action == EdgeAmendmentAction::Add
        && super::feature_sessions::depends_transitively(&amended, &amendment.to, &amendment.from)
    {
        return Err(format!(
            "amend-edge add {} -> {} would make the ratified DAG cyclic",
            amendment.from, amendment.to
        ));
    }
    let remaining = check_program_seams(&facts.feature_tickets, &amended)
        .err()
        .map(|conflict| conflict.to_string());
    let seq = append_program_record(
        pool,
        &context,
        OutcomeStatus::Pending,
        None,
        Some(vec![amendment.measure()]),
        None,
    )
    .await?;
    Ok((seq, remaining))
}

/// The engine-native session grant lane (ADR-0015 R2, standing policy):
/// derives and records one session sub-envelope raise for a feature
/// session. Within the program-ratified ceiling the raise is GRANTED and
/// recorded — an approvals-array entry exercising the ratified standing
/// authority plus a grant measure, following the v1 plan-grant record
/// shape — WITHOUT parking. At the ceiling the session checkpoints and
/// parks: the park record carries the publication branch, the continuity
/// ledger digest, and the per-clause state, so the operator's
/// raise-and-resume continues exactly where the session stopped.
pub async fn record_session_grant(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
    member_id: &str,
    raise_usd: f64,
    checkpoint: &SessionCheckpoint,
) -> Result<SessionGrantOutcome, String> {
    let context = assemble_program_dispatch_facts(pool, artifacts, program_id).await?;
    let facts = &context.facts;
    if !facts
        .authority
        .members
        .iter()
        .any(|member| member.id == member_id)
    {
        return Err(format!(
            "member {member_id} is not enumerated by the ratified authority"
        ));
    }
    let sub_envelope_usd = facts.session_sub_envelope_usd(member_id);
    let ceiling_usd = facts.effective_envelope_usd();
    match derive_session_grant(sub_envelope_usd, raise_usd, facts.spent_usd, ceiling_usd) {
        SessionGrantDecision::Grant {
            new_sub_envelope_usd,
        } => {
            let approval = EvidenceApprovalV1 {
                gate: SESSION_GRANT_GATE.to_owned(),
                // The grant exercises the standing authority the operator
                // ratified (ADR-0015 R2): the approver of record and the
                // ratified digest, not a fresh human decision.
                approver: facts.authority.approver.clone(),
                approved_digest: facts.authority.approved_digest.clone(),
                granted_at: Utc::now(),
            };
            let seq = append_program_record_with_approval(
                pool,
                &context,
                OutcomeStatus::Accepted,
                Some(vec![AcceptanceBasis::HumanVerdict]),
                Some(vec![session_grant_measure(
                    member_id,
                    raise_usd,
                    new_sub_envelope_usd,
                )]),
                None,
                Some(approval),
            )
            .await?;
            Ok(SessionGrantOutcome::Granted {
                evidence_seq: seq,
                new_sub_envelope_usd,
            })
        }
        SessionGrantDecision::ParkAtCeiling {
            sub_envelope_usd,
            raise_usd,
            spent_usd,
            ceiling_usd,
        } => {
            let reason = ParkReason::SessionCeiling {
                member_id: member_id.to_owned(),
                sub_envelope_usd,
                raise_usd,
                spent_usd,
                ceiling_usd,
                checkpoint: checkpoint.clone(),
            };
            let mut measures = vec![park_measure(&reason)];
            measures.extend(session_checkpoint_measures(member_id, checkpoint)?);
            let detail = reason.detail();
            let seq = append_program_record(
                pool,
                &context,
                OutcomeStatus::Escalated,
                None,
                Some(measures),
                Some(EscalationRecord {
                    gate: PROGRAM_DISPATCH_GATE.to_owned(),
                    iterations: 1,
                    defects: vec![detail.clone()],
                }),
            )
            .await?;
            Ok(SessionGrantOutcome::ParkedAtCeiling {
                evidence_seq: seq,
                detail,
            })
        }
    }
}

/// What [`record_session_grant`] did: granted and recorded, or parked at
/// the program-ratified ceiling with the checkpoint preserved.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionGrantOutcome {
    Granted {
        evidence_seq: i64,
        new_sub_envelope_usd: f64,
    },
    ParkedAtCeiling {
        evidence_seq: i64,
        detail: String,
    },
}

/// The newest park measure on the program chain, if the chain carries one
/// more recently than any lineage narration.
async fn latest_park_measure(
    pool: &sqlx::PgPool,
    program_id: Uuid,
) -> Result<Option<(i64, String)>, String> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(&program_id.to_string())
        .await
        .map_err(|error| error.to_string())?;
    Ok(newest_unresolved_park(&records))
}

/// Deserialize-only probe for the park scan: a program chain interleaves
/// program records with operator disposition-resolution records, and only
/// the outcome's measures and disposition annex distinguish them here.
#[derive(serde::Deserialize)]
struct ParkProbe {
    #[serde(default)]
    outcome: ParkProbeOutcome,
}

#[derive(Default, serde::Deserialize)]
struct ParkProbeOutcome {
    #[serde(default)]
    measures: Option<Vec<String>>,
    #[serde(default)]
    disposition: Option<serde_json::Value>,
}

/// The newest park measure that is still the chain's live escalated state.
/// A disposition-resolution record newer than a park CONSUMED that park
/// (the operator already ruled on it), so an identical later park must
/// append fresh evidence — otherwise the re-park is silent and there is no
/// head record for the operator's next ruling to resolve.
fn newest_unresolved_park(records: &[evidence::EvidenceRecord]) -> Option<(i64, String)> {
    for record in records.iter().rev() {
        let Ok(probe) = serde_json::from_slice::<ParkProbe>(&record.envelope) else {
            continue;
        };
        if probe.outcome.disposition.is_some() {
            return None;
        }
        if let Some(measure) = probe
            .outcome
            .measures
            .iter()
            .flatten()
            .find(|measure| measure.starts_with(PARK_MEASURE_PREFIX))
        {
            return Some((record.seq, measure.clone()));
        }
    }
    None
}

/// Appends one program-chain event record, inheriting provenance, policy,
/// and economics from the chain's newest program record exactly as the
/// Gate D narrations do.
async fn append_program_record(
    pool: &sqlx::PgPool,
    context: &ProgramDispatchContext,
    status: OutcomeStatus,
    acceptance_basis: Option<Vec<AcceptanceBasis>>,
    measures: Option<Vec<String>>,
    escalation: Option<EscalationRecord>,
) -> Result<i64, String> {
    append_program_record_with_approval(
        pool,
        context,
        status,
        acceptance_basis,
        measures,
        escalation,
        None,
    )
    .await
}

/// [`append_program_record`] plus one extra approvals-array entry — the
/// engine-native grant lane (ADR-0015 R2) records each session
/// sub-envelope grant as an approval exercising the ratified standing
/// authority, following the v1 plan-grant record shape.
async fn append_program_record_with_approval(
    pool: &sqlx::PgPool,
    context: &ProgramDispatchContext,
    status: OutcomeStatus,
    acceptance_basis: Option<Vec<AcceptanceBasis>>,
    measures: Option<Vec<String>>,
    escalation: Option<EscalationRecord>,
    extra_approval: Option<EvidenceApprovalV1>,
) -> Result<i64, String> {
    let evidence = EvidenceStore::new(pool.clone());
    let key = context.facts.program_id.to_string();
    let records = evidence
        .get_by_request_id(&key)
        .await
        .map_err(|error| error.to_string())?;
    let history = program_envelopes(&records)?;
    let latest = history
        .last()
        .ok_or_else(|| format!("program {key} carries no program-evidence record"))?;
    let mut envelope =
        dispatch_event_envelope(latest, status, acceptance_basis, measures, escalation);
    if let Some(approval) = extra_approval {
        envelope
            .approvals
            .get_or_insert_with(Vec::new)
            .push(approval);
    }
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| format!("dispatch envelope could not be encoded: {error}"))?;
    let (seq, _) = evidence
        .append(&bytes)
        .await
        .map_err(|error| error.to_string())?;
    Ok(seq)
}

/// A stage-less program evidence record narrating one dispatch event.
fn dispatch_event_envelope(
    latest: &ProgramEvidenceEnvelope,
    status: OutcomeStatus,
    acceptance_basis: Option<Vec<AcceptanceBasis>>,
    measures: Option<Vec<String>>,
    escalation: Option<EscalationRecord>,
) -> ProgramEvidenceEnvelope {
    ProgramEvidenceEnvelope {
        schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: latest.request_id,
        provenance: latest.provenance.clone(),
        stages: Vec::new(),
        compensations: None,
        checks: None,
        policy: latest.policy.clone(),
        economics: latest.economics.clone(),
        approvals: latest.approvals.clone(),
        consumptions: None,
        decisions: None,
        release: None,
        outcome: EvidenceOutcome {
            status,
            acceptance_basis,
            measures,
            escalation,
        },
    }
}

/// Builds one member's planning request from the program request and the
/// ratified authority entry. The member inherits the program's authority
/// and execution profile; it carries the member's own risk tier, cost
/// allocation, and ticket path, and names the program as its parent so
/// `mambo evidence` joins the two levels (AC1).
///
/// The member is NOT pinned to the program's own refs: those predate the
/// Gate D publication, so a checkout at them cannot contain the ticket
/// the member must implement. Each member is pinned to the newest merged
/// member's commit — so it builds atop its merged dependencies — or to
/// the publication commit when nothing has merged yet, and its declared
/// ticket path is the member's PUBLISHED path at that commit. When the
/// delivery trunk (the bars file's `target_branch` in the local
/// publication repository) has moved STRICTLY AHEAD of that pin, the pin
/// fast-forwards to the trunk head: operator-assist repairs recorded on
/// the trunk between takes (e.g. a verification-surface registration the
/// stage guard forbids a member to make itself) must be visible to the
/// take, or the requirement they satisfy re-fails forever. A trunk that
/// does not contain the evidence-derived pin never substitutes it.
pub fn member_plan_request(
    context: &ProgramDispatchContext,
    member_id: &str,
    planning_request_id: Uuid,
    repository_root: Option<&Path>,
    local_publish_repository: Option<&Path>,
) -> Result<PlanningRequest, String> {
    let member = context
        .facts
        .authority
        .members
        .iter()
        .find(|member| member.id == member_id)
        .ok_or_else(|| format!("member {member_id} is not enumerated by the ratified authority"))?;
    let publication = context.publication.as_ref().ok_or_else(|| {
        "the program chain narrates no Gate D publication; members cannot be \
         pinned to their published tickets"
            .to_owned()
    })?;
    let ticket_path = publication.member_paths.get(member_id).ok_or_else(|| {
        format!("the Gate D publication names no published file for member {member_id}")
    })?;
    let evidence_pin = context
        .latest_merge_commit
        .as_deref()
        .unwrap_or(&publication.commit);
    let trunk_pin =
        match (repository_root, local_publish_repository) {
            (Some(root), Some(repository)) => delivery::MergeBars::load_from_root(root)
                .ok()
                .and_then(|bars| {
                    crate::checkout::merged_trunk_head(
                        repository,
                        bars.target_branch(),
                        evidence_pin,
                    )
                }),
            _ => None,
        };
    let pin_commit = trunk_pin.as_deref().unwrap_or(evidence_pin);
    Ok(PlanningRequest {
        request: member_envelope(
            &context.program,
            member,
            ticket_path,
            publication.spec_path.as_deref(),
            planning_request_id,
        ),
        target_refs: repin(&context.target_refs, pin_commit),
        checkout_ref: std::env::var("MAMBO_CHECKOUT_REF")
            .unwrap_or_else(|_| DEFAULT_CHECKOUT_REF.to_owned()),
        context_budget_bytes: std::env::var("MAMBO_CONTEXT_BUDGET_BYTES")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(DEFAULT_CONTEXT_BUDGET_BYTES),
        // A retry is briefed with the operator's recorded answers from the
        // prior attempt's rejected disposition, so it never re-raises the
        // questions that disposition settled.
        operator_guidance: context.rejected_dispositions.get(member_id).cloned(),
    })
}

/// Builds the member's durable admission record. Members never pass the
/// intake HTTP surface — the dispatch driver submits their plan workflows
/// directly — but execution dispatch derives its pinned targets from
/// `intake_records.target_refs` (the durable target authority), so the
/// driver owes every member the same fail-closed admission record a
/// `mambo submit` writes. The tier and pins come from the ratified
/// authority and the driver's own repin rather than a fresh path
/// classification, and the recorded rule names that provenance.
fn member_intake_record(request: &PlanningRequest) -> Result<IntakeRecord, String> {
    let envelope = &request.request;
    let canonical = serde_json::to_string(envelope)
        .map_err(|error| format!("member envelope is unserializable: {error}"))?;
    let digest = {
        use sha2::{Digest, Sha256};
        format!("sha256:{:x}", Sha256::digest(canonical.as_bytes()))
    };
    Ok(IntakeRecord {
        request_id: envelope.id.to_string(),
        ticket_digest: digest,
        requester_principal: envelope.requester.principal.clone(),
        submitted_at: envelope.created_at,
        risk_tier: envelope.risk.tier,
        target_refs: request.target_refs.clone(),
        policy_rule: format!(
            "program-dispatch.member-authority@{}",
            policy::POLICY_VERSION
        ),
        policy_decision: if envelope.risk.tier == RiskTier::T3 {
            PolicyDecisionValue::HumanApprovalRequired
        } else {
            PolicyDecisionValue::AutoProceed
        },
        declared_ticket_path: envelope
            .targets
            .first()
            .and_then(|target| target.paths.as_ref())
            .and_then(|paths| paths.first())
            .cloned(),
    })
}

/// Persists the member's admission record through the same
/// conflict-tolerant store intake uses: a crash replay or concurrent
/// driver re-insert is a no-op, and the first durable row stays the
/// authority for the member's pins.
async fn record_member_intake(
    pool: &sqlx::PgPool,
    request: &PlanningRequest,
) -> Result<(), String> {
    IntakeStore::Postgres(pool.clone())
        .insert_record(&member_intake_record(request)?)
        .await
        .map_err(|error| format!("member intake record write failed: {error}"))
}

/// Repins every `<repo>@<sha>` target ref to the given commit. Programs
/// publish into the same repository their targets name, so every ref
/// moves together; a ref without the `@` separator is left untouched.
fn repin(target_refs: &[String], commit: &str) -> Vec<String> {
    target_refs
        .iter()
        .map(|pin| match pin.rsplit_once('@') {
            Some((repo, _)) => format!("{repo}@{commit}"),
            None => pin.clone(),
        })
        .collect()
}

/// The member's declared targets: the program's targets with the first
/// target's paths set to the member's published ticket FOLLOWED by the
/// co-published architect spec (when the publication carries one) and the
/// program's own declared paths. Path order is load-bearing: `paths[0]`
/// is the canonical declared ticket (lint, N7a parent derivation), while
/// the spec and program paths — the ratified architecture, the epic, and
/// whatever else the operator declared — ride along so the member's
/// source context carries the program's ratified ground truth instead of
/// bouncing every contextual question back to the operator.
fn member_targets(
    program: &contracts::ProgramRequestEnvelope,
    ticket_path: &str,
    spec_path: Option<&str>,
) -> Vec<contracts::RequestTarget> {
    let mut targets = program.targets.clone();
    if let Some(first) = targets.first_mut() {
        let mut paths = vec![ticket_path.to_owned()];
        if let Some(spec) = spec_path
            && spec != ticket_path
        {
            paths.push(spec.to_owned());
        }
        for path in first.paths.iter().flatten() {
            if !paths.iter().any(|seen| seen == path) {
                paths.push(path.clone());
            }
        }
        first.paths = Some(paths);
    }
    targets
}

fn member_envelope(
    program: &contracts::ProgramRequestEnvelope,
    member: &AuthorityMember,
    ticket_path: &str,
    spec_path: Option<&str>,
    planning_request_id: Uuid,
) -> RequestEnvelope {
    RequestEnvelope {
        schema_version: REQUEST_SCHEMA_VERSION.to_owned(),
        id: planning_request_id,
        created_at: Utc::now(),
        request_type: RequestType::Plan,
        requester: Requester {
            principal: program.requester.principal.clone(),
            kind: program.requester.kind,
            // The join that makes the two evidence levels one story.
            parent_request_id: Some(program.id),
        },
        purpose: format!("{} — {}", member.id, member.title),
        targets: member_targets(program, ticket_path, spec_path),
        outcome: format!(
            "{} implemented and merged per its ticket at {}",
            member.id, ticket_path
        ),
        spec_ref: Some(ticket_path.to_owned()),
        acceptance_refs: None,
        risk: RequestRisk {
            tier: member.risk_tier,
            blast_radius: program.risk.blast_radius.clone(),
            reversibility: program.risk.reversibility,
        },
        data: program.data.clone(),
        authority: program.authority.clone(),
        budgets: RequestBudgets {
            wall_time_seconds: program.budgets.wall_time_seconds,
            cost_usd: member.budget_usd,
            tokens: program.budgets.tokens,
            tool_calls: program.budgets.tool_calls,
            llm_calls: program.budgets.llm_calls,
        },
        execution_profile: program.execution_profile.clone(),
        evidence_profile: program.evidence_profile,
        rollout_profile: program.rollout_profile,
        rollback_ref: program.rollback_ref.clone(),
        callback: None,
    }
}

/// The Postgres advisory-lock key for one program's dispatch, derived the
/// same way plan autonomy derives its own.
fn dispatch_lock_key(program_id: Uuid) -> i64 {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"program-dispatch-lock.v1:");
    hasher.update(program_id.to_string().as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    i64::from_be_bytes(bytes)
}

// ---------------------------------------------------------------------------
// Escalation-resolution re-arm (MAMBO-4754-01 §2.2).
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct PlanRunPayloadProbe {
    request: PlanningRequestProbe,
}

#[derive(Deserialize)]
struct PlanningRequestProbe {
    request: RequestEnvelopeProbe,
}

#[derive(Deserialize)]
struct RequestEnvelopeProbe {
    requester: RequesterProbe,
}

#[derive(Deserialize)]
struct RequesterProbe {
    #[serde(default)]
    parent_request_id: Option<Uuid>,
}

#[derive(Deserialize)]
struct ExecutionRunPayloadProbe {
    planning_request_id: Uuid,
}

#[derive(Deserialize)]
struct ResumeRunPayloadProbe {
    request_id: Uuid,
}

#[derive(Deserialize)]
struct ProgramDispatchRunPayloadProbe {
    program_id: Uuid,
}

/// Maps an escalation-resolution request id to its ratified program id,
/// using the run-state payloads the engine already stores:
///
/// * a program request is its own program (`program` / decomposition rows);
/// * a member planning run joins back to its program through
///   `request.request.requester.parent_request_id`;
/// * a member execution run joins to its planning run via
///   `planning_request_id`, then to the program by the planning rule;
/// * resume rows point at the original planning/execution request.
///
/// A request with no program join is `None`, which the caller treats as a
/// clean no-op. Malformed payloads are not recognized as program members
/// rather than breaking a request that may be an ordinary standalone run.
async fn program_for_disposition_request(
    store: &RunStateStore,
    request_id: Uuid,
) -> Result<Option<Uuid>, String> {
    let mut current = request_id;
    for _ in 0..4 {
        let Some(row) = store
            .find(&current.to_string())
            .await
            .map_err(|error| format!("run-state lookup failed for {current}: {error}"))?
        else {
            return Ok(None);
        };
        match row.workflow {
            WorkflowKind::Program | WorkflowKind::ProgramDecomposition => {
                return Ok(Some(current));
            }
            WorkflowKind::Plan => {
                let Ok(probe) = serde_json::from_value::<PlanRunPayloadProbe>(row.payload) else {
                    return Ok(None);
                };
                return Ok(probe.request.request.requester.parent_request_id);
            }
            WorkflowKind::Execution => {
                let Ok(probe) = serde_json::from_value::<ExecutionRunPayloadProbe>(row.payload)
                else {
                    return Ok(None);
                };
                current = probe.planning_request_id;
            }
            WorkflowKind::PlanResume | WorkflowKind::ExecutionResume => {
                let Ok(probe) = serde_json::from_value::<ResumeRunPayloadProbe>(row.payload) else {
                    return Ok(None);
                };
                current = probe.request_id;
            }
            WorkflowKind::ProgramDispatch => {
                let Ok(probe) =
                    serde_json::from_value::<ProgramDispatchRunPayloadProbe>(row.payload)
                else {
                    return Ok(None);
                };
                return Ok(Some(probe.program_id));
            }
        }
    }
    Ok(None)
}

/// The one shared re-arm helper (MAMBO-4754-01 §2.2): maps a recorded
/// disposition's request id to its ratified program, reads the
/// authoritative pause state ONLY through
/// [`assemble_program_dispatch_facts`] (`facts.paused`), and — when not
/// paused — atomically moves `<program-id>--dispatch-1` from `terminal`
/// or `parked` to `in_flight` in one conditional update.
///
/// Returns cleanly when the request belongs to no ratified program or the
/// program is paused. Database errors raise to the caller; there is no
/// retry loop here.
pub async fn rearm_program_dispatch_after_disposition(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    store: &RunStateStore,
    request_id: &str,
) -> Result<DispatchRearmOutcome, String> {
    let request_uuid = Uuid::parse_str(request_id)
        .map_err(|_| format!("disposition request id {request_id:?} is not a UUID"))?;
    let evidence = EvidenceStore::new(pool.clone());
    let program_id = match program_for_disposition_request(store, request_uuid).await? {
        Some(program_id) => program_id,
        None => {
            // A program request may have no run row in a replay/fixture;
            // its own evidence chain still carries the ratified authority.
            if load_chain_authority(&evidence, artifacts, &request_uuid.to_string())
                .await?
                .is_some()
            {
                request_uuid
            } else {
                return Ok(DispatchRearmOutcome::NoRatifiedProgram);
            }
        }
    };
    if load_chain_authority(&evidence, artifacts, &program_id.to_string())
        .await?
        .is_none()
    {
        return Ok(DispatchRearmOutcome::NoRatifiedProgram);
    }
    let context = assemble_program_dispatch_facts(pool, artifacts, program_id).await?;
    rearm_dispatch_row_for_program(store, program_id, &context.facts).await
}

/// The conditional-row half of the shared helper, over the authoritative
/// program facts: paused is a complete no-op; otherwise exactly one
/// conditional update re-arms the dispatch row.
async fn rearm_dispatch_row_for_program(
    store: &RunStateStore,
    program_id: Uuid,
    facts: &ProgramDispatchFacts,
) -> Result<DispatchRearmOutcome, String> {
    if facts.paused {
        return Ok(DispatchRearmOutcome::Paused);
    }
    let run_key = format!("{program_id}{DISPATCH_RUN_SUFFIX}");
    let rearmed = store
        .rearm_terminal_or_parked(&run_key, DISPATCH_REARM_STEP)
        .await
        .map_err(|error| format!("dispatch row re-arm failed for {run_key}: {error}"))?;
    Ok(if rearmed {
        DispatchRearmOutcome::Rearmed
    } else {
        DispatchRearmOutcome::NoTransition
    })
}

/// The derived queue rendered for `mambo program show`, assembled live.
/// Concurrency comes from `MAMBO_PROGRAM_MAX_CONCURRENCY` (default `2`,
/// capped at `4`) so every live lane is displayed instead of tripping the
/// serial-invariant refusal at `N > 1`.
pub async fn program_queue_view(
    pool: &sqlx::PgPool,
    artifacts: &ArtifactStore,
    program_id: Uuid,
) -> Result<QueueView, String> {
    let context = assemble_program_dispatch_facts(pool, artifacts, program_id).await?;
    let max_concurrency = program_max_concurrency();
    let queue = super::derive_queue_with_limit(&context.facts, max_concurrency)
        .map_err(|refusal| refusal.to_string())?;
    let next = match super::derive_with_concurrency(&context.facts, max_concurrency) {
        Ok(ProgramDispatchDecision::Dispatch { member_id, .. }) => Some(member_id),
        _ => None,
    };
    Ok(QueueView::from_derived(&context.facts, &queue, next))
}

impl QueueView {
    /// Projects one derived queue into the operator view, preserving
    /// every concurrent in-flight lane in build order.
    #[must_use]
    pub fn from_derived(
        facts: &ProgramDispatchFacts,
        queue: &super::ProgramQueue,
        next_dispatch: Option<String>,
    ) -> Self {
        Self {
            paused: facts.paused,
            spent_usd: facts.spent_usd,
            envelope_budget_usd: facts.envelope_budget_usd,
            in_flight: queue
                .in_flight_lanes()
                .into_iter()
                .map(|(id, plan)| (id.to_owned(), plan))
                .collect(),
            ready: queue.ready.clone(),
            blocked: queue.blocked.clone(),
            parked: queue
                .parked()
                .into_iter()
                .map(|(id, status)| (id.to_owned(), status.as_str().to_owned()))
                .collect(),
            statuses: queue
                .statuses
                .iter()
                .map(|(id, status)| (id.clone(), status.as_str().to_owned()))
                .collect(),
            next_dispatch,
        }
    }
}

/// The live queue state `mambo program show` renders.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueView {
    pub paused: bool,
    pub spent_usd: f64,
    pub envelope_budget_usd: f64,
    pub in_flight: Vec<(String, Uuid)>,
    pub ready: Vec<String>,
    pub blocked: Vec<String>,
    pub parked: Vec<(String, String)>,
    pub statuses: Vec<(String, String)>,
    pub next_dispatch: Option<String>,
}

/// Every `program-evidence.v0` envelope on a mixed-schema program chain,
/// oldest first. The decomposition terminal is `evidence-envelope.v0` and
/// is skipped, never failed — the same discipline the authority reader
/// uses.
fn program_envelopes(
    records: &[evidence::EvidenceRecord],
) -> Result<Vec<ProgramEvidenceEnvelope>, String> {
    let mut envelopes = Vec::new();
    for record in records {
        let probe: contracts::EvidenceSchemaVersionProbe = serde_json::from_slice(&record.envelope)
            .map_err(|error| format!("evidence seq {}: invalid JSON: {error}", record.seq))?;
        if probe.schema_version != PROGRAM_EVIDENCE_SCHEMA_VERSION {
            continue;
        }
        envelopes.push(serde_json::from_slice(&record.envelope).map_err(|error| {
            format!(
                "evidence seq {}: invalid program envelope: {error}",
                record.seq
            )
        })?);
    }
    Ok(envelopes)
}

/// Convenience for callers outside the facts assembly (the workflow): one
/// dispatch step against freshly connected pools. The repository root,
/// when given, arms the intra-member progression probe.
pub async fn dispatch_once(
    writer_database_url: &str,
    artifact_database_url: &str,
    program_id: Uuid,
    repository_root: Option<&Path>,
    local_publish_repository: Option<&Path>,
) -> Result<ProgramDispatchStep, String> {
    let pool = sqlx::PgPool::connect(writer_database_url)
        .await
        .map_err(|error| format!("database connect failed: {error}"))?;
    let artifact_pool = sqlx::PgPool::connect(artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let artifacts = ArtifactStore::new(artifact_pool);
    let result = program_dispatch_step_with_autonomy(
        &pool,
        &artifacts,
        program_id,
        repository_root,
        local_publish_repository,
    )
    .await;
    pool.close().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROGRAM: &str = "01900000-0000-7000-8000-000000000337";

    /// The advisory-lock key is a stable function of the program id, so two
    /// drivers on different hosts contend on the same lock.
    #[test]
    fn dispatch_lock_keys_are_stable_and_program_scoped() {
        let first = Uuid::parse_str(PROGRAM).expect("fixture");
        let second = Uuid::parse_str("01900000-0000-7000-8000-000000000338").expect("fixture");
        assert_eq!(dispatch_lock_key(first), dispatch_lock_key(first));
        assert_ne!(dispatch_lock_key(first), dispatch_lock_key(second));
    }

    /// Members are pinned to the commit that CONTAINS their ticket, never
    /// to the program's pre-publication refs.
    #[test]
    fn repin_moves_every_repo_ref_to_the_given_commit() {
        let refs = vec![
            format!("owner/repo@{}", "a".repeat(40)),
            "malformed-no-separator".to_owned(),
        ];
        let repinned = repin(&refs, &"b".repeat(40));
        assert_eq!(repinned[0], format!("owner/repo@{}", "b".repeat(40)));
        assert_eq!(repinned[1], "malformed-no-separator");
    }

    /// A park is deduplicated only while it is the chain's live escalated
    /// state: a disposition-resolution newer than the park CONSUMED it, so
    /// re-parking for the same reason must append fresh evidence — the
    /// operator's next ruling needs a head record to resolve.
    #[test]
    fn a_resolved_park_never_satisfies_the_park_dedup() {
        let record = |seq: i64, measures: Option<&str>, disposition: bool| {
            let mut outcome = serde_json::json!({"status": "escalated"});
            if let Some(measure) = measures {
                outcome["measures"] = serde_json::json!([measure]);
            }
            if disposition {
                outcome["status"] = serde_json::json!("rejected");
                outcome["disposition"] = serde_json::json!({
                    "artifact_digest": format!("sha256:{}", "a".repeat(64)),
                    "author": "operator/test",
                    "resolves_evidence_seq": seq - 1,
                    "resolves_record_hash": "1".repeat(64),
                });
            }
            evidence::EvidenceRecord {
                seq,
                request_id: PROGRAM.to_owned(),
                prev_record_hash: "0".repeat(64),
                record_hash: "1".repeat(64),
                envelope: serde_json::to_vec(&serde_json::json!({
                    "schema_version": "program-evidence.v1",
                    "request_id": PROGRAM,
                    "outcome": outcome
                }))
                .unwrap(),
            }
        };
        let park = format!("{PARK_MEASURE_PREFIX}retry-exhausted M-01");
        // A live park dedups, even behind a later narration.
        let live = vec![record(722, Some(&park), false), record(724, None, false)];
        assert_eq!(newest_unresolved_park(&live), Some((722, park.clone())));
        // A park consumed by a newer disposition never dedups.
        let consumed = vec![
            record(722, Some(&park), false),
            record(723, None, true),
            record(724, None, false),
        ];
        assert_eq!(newest_unresolved_park(&consumed), None);
    }

    /// A member's declared paths lead with its published ticket, then the
    /// co-published architect spec, then the program's own declared
    /// paths, deduplicated, so the member's source context includes the
    /// program's ground truth.
    #[test]
    fn member_targets_lead_with_the_ticket_and_append_program_paths() {
        let program: contracts::ProgramRequestEnvelope =
            serde_json::from_value(serde_json::json!({
                "schema_version": "program-request.v0",
                "id": PROGRAM,
                "created_at": "2026-12-02T12:00:00Z",
                "type": "program",
                "requester": {"principal": "operator", "kind": "human"},
                "purpose": "Produce a PRD",
                "targets": [{
                    "repo": "fixture/repo",
                    "ref": "HEAD",
                    "paths": [
                        "docs/tickets/program-20/epic.md",
                        "docs/tickets/program/MAMBO-1-01.md",
                    ],
                }],
                "outcome": "A ratified PRD",
                "risk": {"tier": "T1", "reversibility": "reversible"},
                "authority": {"max_credential_ttl_seconds": 300},
                "budgets": {"wall_time_seconds": 3600, "cost_usd": 40.0},
                "execution_profile": {"plane_requirements": ["linux-container"]},
                "rollout_profile": "plan-only",
            }))
            .expect("typed program envelope");
        let targets = member_targets(&program, "docs/tickets/program/MAMBO-1-01.md", None);
        assert_eq!(
            targets[0].paths.as_deref().expect("paths"),
            [
                "docs/tickets/program/MAMBO-1-01.md".to_owned(),
                "docs/tickets/program-20/epic.md".to_owned(),
            ]
        );
        // With a co-published spec the ticket STAYS paths[0] — the lint
        // and N7a contracts read it there — and the spec rides second.
        let targets = member_targets(
            &program,
            "docs/tickets/program/MAMBO-1-01.md",
            Some("docs/tickets/program/spec.md"),
        );
        assert_eq!(
            targets[0].paths.as_deref().expect("paths"),
            [
                "docs/tickets/program/MAMBO-1-01.md".to_owned(),
                "docs/tickets/program/spec.md".to_owned(),
                "docs/tickets/program-20/epic.md".to_owned(),
            ]
        );
    }

    /// A member's admission record carries the ratified authority's tier,
    /// the driver's repinned targets, and the published ticket as its
    /// declared path — the durable target authority execution dispatch
    /// later derives its pins from (`planning_target_refs`).
    #[test]
    fn member_intake_record_carries_authority_tier_pins_and_ticket_path() {
        let program: contracts::ProgramRequestEnvelope =
            serde_json::from_value(serde_json::json!({
                "schema_version": "program-request.v0",
                "id": PROGRAM,
                "created_at": "2026-12-02T12:00:00Z",
                "type": "program",
                "requester": {"principal": "operator/fixture", "kind": "human"},
                "purpose": "Produce a PRD",
                "targets": [{
                    "repo": "fixture/repo",
                    "ref": "HEAD",
                    "paths": ["docs/tickets/program-20/epic.md"],
                }],
                "outcome": "A ratified PRD",
                "risk": {"tier": "T1", "reversibility": "reversible"},
                "authority": {"max_credential_ttl_seconds": 300},
                "budgets": {"wall_time_seconds": 3600, "cost_usd": 40.0},
                "execution_profile": {"plane_requirements": ["linux-container"]},
                "rollout_profile": "plan-only",
            }))
            .expect("typed program envelope");
        let member = AuthorityMember {
            id: "MAMBO-1-01".to_owned(),
            path: "docs/tickets/program/MAMBO-1-01.md".to_owned(),
            title: "First member".to_owned(),
            risk_tier: RiskTier::T2,
            budget_usd: 5.0,
        };
        let planning_id = Uuid::parse_str("01900000-0000-7000-8000-000000000338").expect("id");
        let request = PlanningRequest {
            request: member_envelope(
                &program,
                &member,
                "docs/tickets/program/MAMBO-1-01.md",
                None,
                planning_id,
            ),
            target_refs: vec![format!("fixture/repo@{}", "b".repeat(40))],
            checkout_ref: "HEAD".to_owned(),
            context_budget_bytes: 1024,
            operator_guidance: None,
        };
        let record = member_intake_record(&request).expect("record");
        assert_eq!(record.request_id, planning_id.to_string());
        assert_eq!(record.risk_tier, RiskTier::T2);
        assert_eq!(record.target_refs, request.target_refs);
        assert_eq!(
            record.declared_ticket_path.as_deref(),
            Some("docs/tickets/program/MAMBO-1-01.md")
        );
        assert_eq!(record.policy_decision, PolicyDecisionValue::AutoProceed);
        assert!(record.ticket_digest.starts_with("sha256:"));
        assert!(record.policy_rule.ends_with(policy::POLICY_VERSION));
    }

    /// The arming rule: revision by default on a revisable rejection,
    /// fresh on non-revisable or consumed bases, fresh-with-narration on
    /// plateau.
    #[test]
    fn revision_arming_defaults_to_revise_and_degrades_fail_safe() {
        use super::super::facts::RevisionCandidate;
        use std::collections::BTreeSet;

        let candidate = RevisionCandidate {
            rejected_planning_request_id: Uuid::parse_str(PROGRAM).expect("fixture"),
            disposition_digest: "sha256:rulings".to_owned(),
            terminal_digest: "sha256:terminal".to_owned(),
            resumable: true,
        };
        let empty = BTreeSet::new();

        // No rejected take yet: fresh.
        assert!(matches!(
            revision_arming(None, &empty, 0),
            RevisionArming::Fresh
        ));
        // Revisable rejection, unconsumed, below plateau: revise.
        match revision_arming(Some(&candidate), &empty, 1) {
            RevisionArming::Revise {
                basis,
                terminal_digest,
            } => {
                assert_eq!(basis.disposition_digest, "sha256:rulings");
                assert_eq!(terminal_digest, "sha256:terminal");
            }
            _ => panic!("expected a revision take"),
        }
        // Non-revisable terminal (e.g. product bounce): fresh.
        let bounce = RevisionCandidate {
            resumable: false,
            ..candidate.clone()
        };
        assert!(matches!(
            revision_arming(Some(&bounce), &empty, 0),
            RevisionArming::Fresh
        ));
        // Already-consumed basis: fresh (one revision per terminal).
        let consumed: BTreeSet<String> = ["sha256:terminal".to_owned()].into();
        assert!(matches!(
            revision_arming(Some(&candidate), &consumed, 0),
            RevisionArming::Fresh
        ));
        // Plateau reached: fresh generation, narrated as such.
        assert!(matches!(
            revision_arming(Some(&candidate), &empty, REVISION_PLATEAU_LIMIT),
            RevisionArming::Plateau { consecutive: 2 }
        ));
    }

    /// Only a parked or complete program lets the dispatch workflow stop.
    #[test]
    fn only_parked_and_complete_states_are_terminal() {
        assert!(DispatchState::Parked.is_terminal());
        assert!(DispatchState::Complete.is_terminal());
        assert!(!DispatchState::Paused.is_terminal());
        assert!(!DispatchState::Await.is_terminal());
        assert!(!DispatchState::Dispatch.is_terminal());
    }

    /// The intra-member progression gate drives EXACTLY when closure names
    /// the next ticket and every converged predecessor is merged. An
    /// unmerged predecessor holds (merge bars and sampled holds stay
    /// authoritative: no performed-merge record, no next ticket), the
    /// first dispatch stays with the plan-convergence hook, publication
    /// and gate parks hold with the operator verb narrated, and
    /// escalated/in-doubt lineages hold silently because the lineage state
    /// already parks them.
    #[test]
    fn intra_member_eligibility_gates_on_next_ticket_and_merged_lineage() {
        let execution = Uuid::parse_str(PROGRAM).expect("fixture");
        let next = |ticket_index: u32| ClosureDecision::NextMember {
            ticket_index,
            member_id: format!("MAMBO-1-02-T{ticket_index}"),
        };

        // Next ticket named, predecessors merged: drive.
        assert_eq!(
            intra_member_eligibility(&next(1), true),
            IntraMemberEligibility::DriveNextTicket
        );
        // Next ticket named, a predecessor still unmerged: hold, narrated.
        match intra_member_eligibility(&next(1), false) {
            IntraMemberEligibility::Hold(Some(reason)) => {
                assert!(reason.contains("performed merges"), "{reason}");
            }
            other => panic!("expected a narrated hold, got {other:?}"),
        }
        // Ticket 0 never dispatches from the await loop, merged or not
        // (an empty lineage derives unmerged by construction).
        assert_eq!(
            intra_member_eligibility(&next(0), false),
            IntraMemberEligibility::Hold(None)
        );
        // A publication park narrates the exact operator verb.
        let publication = ClosureDecision::PublicationParked {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            execution_request_id: execution,
            result_tree_digest: format!("sha256:{}", "a".repeat(64)),
        };
        match intra_member_eligibility(&publication, false) {
            IntraMemberEligibility::Hold(Some(reason)) => {
                assert!(
                    reason.contains(&format!("mambo publish {execution}")),
                    "{reason}"
                );
            }
            other => panic!("expected a narrated hold, got {other:?}"),
        }
        // A gate park names the gate.
        let gate = ClosureDecision::GateParked {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            gate: "design-review".to_owned(),
            execution_request_id: execution,
            result_tree_digest: format!("sha256:{}", "a".repeat(64)),
            expected_consumer_key: "gate-go:x".to_owned(),
        };
        match intra_member_eligibility(&gate, false) {
            IntraMemberEligibility::Hold(Some(reason)) => {
                assert!(reason.contains("design-review"), "{reason}");
            }
            other => panic!("expected a narrated hold, got {other:?}"),
        }
        // Complete but the final ticket is unmerged: hold, narrated.
        match intra_member_eligibility(&ClosureDecision::Complete, false) {
            IntraMemberEligibility::Hold(Some(reason)) => {
                assert!(reason.contains("final performed merge"), "{reason}");
            }
            other => panic!("expected a narrated hold, got {other:?}"),
        }
        // Complete and fully merged: silent — cross-member dispatch owns it.
        assert_eq!(
            intra_member_eligibility(&ClosureDecision::Complete, true),
            IntraMemberEligibility::Hold(None)
        );
        // Escalated and in-doubt lineages hold silently; the lineage
        // state and the park derivation already narrate them.
        let escalated = ClosureDecision::EscalationParked {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            execution_request_id: execution,
            gate: "test".to_owned(),
            disposition: closure::EscalationDisposition::Unresolved,
        };
        assert_eq!(
            intra_member_eligibility(&escalated, false),
            IntraMemberEligibility::Hold(None)
        );
        let in_doubt = ClosureDecision::InDoubt {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            execution_request_id: execution,
        };
        assert_eq!(
            intra_member_eligibility(&in_doubt, false),
            IntraMemberEligibility::Hold(None)
        );
    }

    /// The delivery probe moves exactly the two holds it owns: a
    /// publication park publishes, and an unmerged lineage behind a named
    /// next ticket (or behind completion) drives the merge engine. The
    /// first dispatch, gate releases, escalations, in-doubt lineages, and
    /// already-merged lineages are not delivery's to touch.
    #[test]
    fn delivery_eligibility_owns_publication_and_merge_holds_only() {
        let execution = Uuid::parse_str(PROGRAM).expect("fixture");
        let next = |ticket_index: u32| ClosureDecision::NextMember {
            ticket_index,
            member_id: format!("MAMBO-1-02-T{ticket_index}"),
        };
        let publication = ClosureDecision::PublicationParked {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            execution_request_id: execution,
            result_tree_digest: format!("sha256:{}", "a".repeat(64)),
        };

        // An accepted execution missing its publication: publish it,
        // merged lineage or not (publication precedes merge).
        assert_eq!(
            delivery_eligibility(&publication, false),
            DeliveryEligibility::Publish(execution)
        );
        // A named next ticket behind an unmerged predecessor: merge.
        assert_eq!(
            delivery_eligibility(&next(1), false),
            DeliveryEligibility::Merge
        );
        // Completion behind the final unmerged take: merge.
        assert_eq!(
            delivery_eligibility(&ClosureDecision::Complete, false),
            DeliveryEligibility::Merge
        );
        // Merged lineages have nothing owed.
        assert_eq!(
            delivery_eligibility(&next(1), true),
            DeliveryEligibility::Nothing
        );
        assert_eq!(
            delivery_eligibility(&ClosureDecision::Complete, true),
            DeliveryEligibility::Nothing
        );
        // Ticket 0 belongs to the plan-convergence hook.
        assert_eq!(
            delivery_eligibility(&next(0), false),
            DeliveryEligibility::Nothing
        );
        // Gates, escalations, and in-doubt lineages stay with their
        // existing park machinery.
        let gate = ClosureDecision::GateParked {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            gate: "design-review".to_owned(),
            execution_request_id: execution,
            result_tree_digest: format!("sha256:{}", "a".repeat(64)),
            expected_consumer_key: "gate-go:x".to_owned(),
        };
        assert_eq!(
            delivery_eligibility(&gate, false),
            DeliveryEligibility::Nothing
        );
        let escalated = ClosureDecision::EscalationParked {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            execution_request_id: execution,
            gate: "test".to_owned(),
            disposition: closure::EscalationDisposition::Unresolved,
        };
        assert_eq!(
            delivery_eligibility(&escalated, false),
            DeliveryEligibility::Nothing
        );
        let in_doubt = ClosureDecision::InDoubt {
            ticket_index: 0,
            member_id: "MAMBO-1-02-T0".to_owned(),
            execution_request_id: execution,
        };
        assert_eq!(
            delivery_eligibility(&in_doubt, false),
            DeliveryEligibility::Nothing
        );
    }

    /// A recorded verdict always parks the request for its digest-bound
    /// human release — re-deciding would append a duplicate verdict every
    /// poll. Only a verdict-free unmerged obligation decides fresh.
    #[test]
    fn merge_step_never_redecides_a_recorded_verdict() {
        let request = Uuid::parse_str(PROGRAM).expect("fixture");
        assert_eq!(merge_step(None), None);
        assert_eq!(
            merge_step(Some((request, None))),
            Some(MergeStep::Decide(request))
        );
        assert_eq!(
            merge_step(Some((request, Some("sha256:v".to_owned())))),
            Some(MergeStep::AwaitRelease {
                request_id: request,
                verdict_digest: "sha256:v".to_owned()
            })
        );
    }

    /// Journal compatibility: a `ProgramDispatchStep` recorded before the
    /// `execution_submission` field existed replays (deserializes) and a
    /// step without one serializes without the key, so in-flight dispatch
    /// workflows survive the upgrade.
    #[test]
    fn program_dispatch_step_journal_entries_round_trip_without_the_new_field() {
        let journaled = serde_json::json!({
            "state": "await",
            "member_id": "MAMBO-1-02",
            "planning_request_id": PROGRAM,
            "detail": "member MAMBO-1-02 is in flight",
        });
        let step: ProgramDispatchStep =
            serde_json::from_value(journaled).expect("pre-upgrade journal entry deserializes");
        assert!(step.execution_submission.is_none());
        let reserialized = serde_json::to_value(&step).expect("serializes");
        assert!(
            reserialized.get("execution_submission").is_none(),
            "an absent submission writes no key"
        );
    }
    fn accepted_execution_record(request_id: Uuid, seq: i64) -> EvidenceRecord {
        let envelope = serde_json::json!({
            "schema_version": "evidence-envelope.v2",
            "request_id": request_id,
            "request_type": "execute",
            "provenance": {"workflow_version": "test", "policy_version": "test"},
            "stages": [],
            "policy": {"risk_tier": "T0", "decisions": []},
            "economics": {"model_cost_usd": 0.0, "budget_utilization": 0.0},
            "outcome": {
                "status": "accepted",
                "acceptance_basis": ["merged-unmodified"]
            }
        });
        EvidenceRecord {
            seq,
            request_id: request_id.to_string(),
            prev_record_hash: "0".repeat(64),
            record_hash: format!("{seq:064x}"),
            envelope: serde_json::to_vec(&envelope).unwrap(),
        }
    }

    fn merge_evidence_record(request_id: Uuid, seq: i64, measures: &[&str]) -> EvidenceRecord {
        let envelope = serde_json::json!({
            "schema_version": "evidence-envelope.v2",
            "request_id": request_id,
            "request_type": "execute",
            "provenance": {"workflow_version": "test", "policy_version": "test"},
            "stages": [],
            "policy": {"risk_tier": "T0", "decisions": []},
            "economics": {"model_cost_usd": 0.0, "budget_utilization": 0.0},
            "outcome": {"status": "pending", "measures": measures}
        });
        EvidenceRecord {
            seq,
            request_id: request_id.to_string(),
            prev_record_hash: "0".repeat(64),
            record_hash: format!("{seq:064x}"),
            envelope: serde_json::to_vec(&envelope).unwrap(),
        }
    }

    /// The merge sweep selects only accepted, published running-member
    /// takes whose chains carry no terminal merge evidence: a performed
    /// merge, a hold-for-human verdict, an unpublished take, and a
    /// non-accepted take are all excluded.
    #[test]
    fn merge_recovery_candidates_skip_terminal_hold_and_unaccepted_takes() {
        let make_take = |n: u8| RunningMemberTake {
            member_id: format!("MAMBO-1-0{n}"),
            planning_request_id: Uuid::now_v7(),
            execution_request_id: Uuid::now_v7(),
        };
        let clean = make_take(1);
        let held = make_take(2);
        let performed = make_take(3);
        let unpublished = make_take(4);
        let not_accepted = make_take(5);
        let takes = vec![
            clean.clone(),
            held.clone(),
            performed.clone(),
            unpublished.clone(),
            not_accepted.clone(),
        ];

        let mut records: BTreeMap<Uuid, Vec<EvidenceRecord>> = BTreeMap::new();
        records.insert(
            clean.execution_request_id,
            vec![accepted_execution_record(clean.execution_request_id, 1)],
        );
        records.insert(
            held.execution_request_id,
            vec![
                accepted_execution_record(held.execution_request_id, 1),
                merge_evidence_record(
                    held.execution_request_id,
                    2,
                    &["merge.event=verdict", "merge.decision=hold-for-human"],
                ),
            ],
        );
        records.insert(
            performed.execution_request_id,
            vec![
                accepted_execution_record(performed.execution_request_id, 1),
                merge_evidence_record(
                    performed.execution_request_id,
                    2,
                    &["merge.event=performed", "merge.commit=abc"],
                ),
            ],
        );
        records.insert(
            unpublished.execution_request_id,
            vec![accepted_execution_record(
                unpublished.execution_request_id,
                1,
            )],
        );
        records.insert(
            not_accepted.execution_request_id,
            vec![merge_evidence_record(
                not_accepted.execution_request_id,
                1,
                &[],
            )],
        );

        let published = BTreeSet::from([
            clean.execution_request_id,
            held.execution_request_id,
            performed.execution_request_id,
            not_accepted.execution_request_id,
        ]);
        assert_eq!(
            merge_recovery_candidates(&takes, &records, &published),
            vec![clean]
        );
    }

    /// Repeated sweeps are idempotent: the first poll attempts the take
    /// and records performed-merge evidence; later polls see that terminal
    /// evidence and do not attempt the take again.
    #[tokio::test]
    async fn program_dispatch_merge_recovery_is_idempotent_across_repeated_polls() {
        use std::sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        };

        let execution = Uuid::now_v7();
        let takes = vec![RunningMemberTake {
            member_id: "MAMBO-1-01".to_owned(),
            planning_request_id: Uuid::now_v7(),
            execution_request_id: execution,
        }];
        let published = BTreeSet::from([execution]);
        let records = Arc::new(Mutex::new(BTreeMap::from([(
            execution,
            vec![accepted_execution_record(execution, 1)],
        )])));
        let attempts = Arc::new(AtomicUsize::new(0));

        let snapshot = records.lock().unwrap().clone();
        let attempts_c = Arc::clone(&attempts);
        let records_c = Arc::clone(&records);
        let first =
            recover_merge_candidates_with(&takes, &snapshot, &published, |request_id| {
                let attempts = Arc::clone(&attempts_c);
                let records = Arc::clone(&records_c);
                async move {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    records.lock().unwrap().get_mut(&request_id).unwrap().push(
                        merge_evidence_record(
                            request_id,
                            2,
                            &["merge.event=performed", "merge.commit=abc"],
                        ),
                    );
                    crate::engine::AutoMergeTakeOutcome::Merged {
                        merge_commit: "abc".to_owned(),
                        sampled: false,
                    }
                }
            })
            .await;
        assert_eq!(first.len(), 1);
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        let snapshot = records.lock().unwrap().clone();
        let second = recover_merge_candidates_with(&takes, &snapshot, &published, |_| async {
            panic!("terminal merge evidence must prevent a second attempt")
        })
        .await;
        assert!(second.is_empty());
        assert_eq!(
            attempts.load(Ordering::SeqCst),
            1,
            "a repeated poll never re-attempts a recovered take"
        );
    }

    fn memory_store() -> RunStateStore {
        RunStateStore::Memory(run_state::MemoryRuns::default())
    }

    fn fixture_program_id() -> Uuid {
        Uuid::parse_str(PROGRAM).expect("fixture program id")
    }

    fn rearm_facts(paused: bool) -> ProgramDispatchFacts {
        use crate::program_authority::{PROGRAM_AUTHORITY_SCHEMA_VERSION, ProgramAuthority};
        let program_id = fixture_program_id();
        ProgramDispatchFacts {
            program_id,
            authority: ProgramAuthority {
                schema_version: PROGRAM_AUTHORITY_SCHEMA_VERSION.to_owned(),
                program_id,
                gate: "dag".to_owned(),
                approver: "operator/fixture".to_owned(),
                approval_id: "approval-row".to_owned(),
                approved_digest: format!("sha256:{}", "ab".repeat(32)),
                members: Vec::new(),
            },
            edges: Vec::new(),
            lineages: Vec::new(),
            envelope_budget_usd: 100.0,
            spent_usd: 0.0,
            paused,
            retry_grants: BTreeMap::new(),
            budget_grants: BTreeMap::new(),
            feature_tickets: Vec::new(),
            session_grants: BTreeMap::new(),
            member_deliverables: BTreeMap::new(),
        }
    }

    fn dispatch_run_key(program_id: Uuid) -> String {
        format!("{program_id}{DISPATCH_RUN_SUFFIX}")
    }

    /// Program, member planning and member execution requests all map to
    /// the ratified program; standalone requests map to none. The plan
    /// join is the envelope's `requester.parent_request_id`, and an
    /// execution joins through its planning request.
    #[tokio::test]
    async fn disposition_requests_map_through_run_payloads_to_their_program() {
        let store = memory_store();
        let program_id = fixture_program_id();
        let plan_id = Uuid::parse_str("01900000-0000-7000-8000-000000000401").expect("id");
        let execution_id = Uuid::parse_str("01900000-0000-7000-8000-000000000402").expect("id");
        let standalone_plan = Uuid::parse_str("01900000-0000-7000-8000-000000000403").expect("id");
        let standalone_execution =
            Uuid::parse_str("01900000-0000-7000-8000-000000000404").expect("id");

        store
            .enqueue(
                &program_id.to_string(),
                WorkflowKind::Program,
                &serde_json::json!({"program_id": program_id}),
            )
            .await
            .expect("program row");
        store
            .enqueue(
                &plan_id.to_string(),
                WorkflowKind::Plan,
                &serde_json::json!({
                    "request": {"request": {"requester": {"parent_request_id": program_id}}}
                }),
            )
            .await
            .expect("member plan row");
        store
            .enqueue(
                &execution_id.to_string(),
                WorkflowKind::Execution,
                &serde_json::json!({"planning_request_id": plan_id}),
            )
            .await
            .expect("member execution row");
        store
            .enqueue(
                &standalone_plan.to_string(),
                WorkflowKind::Plan,
                &serde_json::json!({
                    "request": {"request": {"requester": {"parent_request_id": null}}}
                }),
            )
            .await
            .expect("standalone plan row");
        store
            .enqueue(
                &standalone_execution.to_string(),
                WorkflowKind::Execution,
                &serde_json::json!({"planning_request_id": standalone_plan}),
            )
            .await
            .expect("standalone execution row");

        assert_eq!(
            program_for_disposition_request(&store, program_id)
                .await
                .expect("lookup"),
            Some(program_id)
        );
        assert_eq!(
            program_for_disposition_request(&store, plan_id)
                .await
                .expect("lookup"),
            Some(program_id)
        );
        assert_eq!(
            program_for_disposition_request(&store, execution_id)
                .await
                .expect("lookup"),
            Some(program_id)
        );
        assert_eq!(
            program_for_disposition_request(&store, standalone_plan)
                .await
                .expect("lookup"),
            None
        );
        assert_eq!(
            program_for_disposition_request(&store, standalone_execution)
                .await
                .expect("lookup"),
            None
        );
        assert_eq!(
            program_for_disposition_request(&store, Uuid::now_v7())
                .await
                .expect("lookup"),
            None
        );
    }

    /// A terminal dispatch row re-arms to in-flight exactly once.
    #[tokio::test]
    async fn terminal_dispatch_row_rearms_to_in_flight() {
        let store = memory_store();
        let program_id = fixture_program_id();
        let run_key = dispatch_run_key(program_id);
        store
            .enqueue(
                &run_key,
                WorkflowKind::ProgramDispatch,
                &serde_json::json!({}),
            )
            .await
            .expect("enqueue");
        store
            .complete(&run_key, run_state::RunStatus::Terminal, "dispatch-parked")
            .await
            .expect("terminal");

        let outcome = rearm_dispatch_row_for_program(&store, program_id, &rearm_facts(false))
            .await
            .expect("re-arm");
        assert_eq!(outcome, DispatchRearmOutcome::Rearmed);
        let row = store.find(&run_key).await.expect("find").expect("row");
        assert_eq!(row.status, run_state::RunStatus::InFlight);
        assert_eq!(row.step, DISPATCH_REARM_STEP);
        assert_eq!(row.attempts, 0);
        assert!(row.last_error.is_none());
    }

    /// A parked dispatch row re-arms to in-flight and clears the park
    /// error and attempt count.
    #[tokio::test]
    async fn parked_dispatch_row_rearms_to_in_flight() {
        let store = memory_store();
        let program_id = fixture_program_id();
        let run_key = dispatch_run_key(program_id);
        store
            .enqueue(
                &run_key,
                WorkflowKind::ProgramDispatch,
                &serde_json::json!({}),
            )
            .await
            .expect("enqueue");
        assert_eq!(
            store
                .record_failure(&run_key, "parked on escalation", 1)
                .await
                .expect("park"),
            run_state::RunStatus::Parked
        );

        let outcome = rearm_dispatch_row_for_program(&store, program_id, &rearm_facts(false))
            .await
            .expect("re-arm");
        assert_eq!(outcome, DispatchRearmOutcome::Rearmed);
        let row = store.find(&run_key).await.expect("find").expect("row");
        assert_eq!(row.status, run_state::RunStatus::InFlight);
        assert_eq!(row.step, DISPATCH_REARM_STEP);
        assert_eq!(row.attempts, 0);
        assert!(row.last_error.is_none());
    }

    /// The authoritative pause state is a complete no-op: a terminal (or
    /// parked) dispatch row is never touched while paused.
    #[tokio::test]
    async fn paused_program_performs_no_dispatch_row_update() {
        let store = memory_store();
        let program_id = fixture_program_id();
        let run_key = dispatch_run_key(program_id);
        store
            .enqueue(
                &run_key,
                WorkflowKind::ProgramDispatch,
                &serde_json::json!({}),
            )
            .await
            .expect("enqueue");
        store
            .complete(&run_key, run_state::RunStatus::Terminal, "dispatch-parked")
            .await
            .expect("terminal");

        let outcome = rearm_dispatch_row_for_program(&store, program_id, &rearm_facts(true))
            .await
            .expect("paused no-op");
        assert_eq!(outcome, DispatchRearmOutcome::Paused);
        let row = store.find(&run_key).await.expect("find").expect("row");
        assert_eq!(row.status, run_state::RunStatus::Terminal);
        assert_eq!(row.step, "dispatch-parked");
    }

    /// A repeated re-arm is a clean zero-row no-op, and an already
    /// in-flight row is never moved or double-enqueued.
    #[tokio::test]
    async fn repeated_and_in_flight_rearms_are_clean_noops() {
        let store = memory_store();
        let program_id = fixture_program_id();
        let run_key = dispatch_run_key(program_id);
        store
            .enqueue(
                &run_key,
                WorkflowKind::ProgramDispatch,
                &serde_json::json!({}),
            )
            .await
            .expect("enqueue");
        assert_eq!(
            rearm_dispatch_row_for_program(&store, program_id, &rearm_facts(false))
                .await
                .expect("in-flight no-op"),
            DispatchRearmOutcome::NoTransition
        );

        store
            .complete(&run_key, run_state::RunStatus::Terminal, "dispatch-parked")
            .await
            .expect("terminal");
        assert_eq!(
            rearm_dispatch_row_for_program(&store, program_id, &rearm_facts(false))
                .await
                .expect("first re-arm"),
            DispatchRearmOutcome::Rearmed
        );
        assert_eq!(
            rearm_dispatch_row_for_program(&store, program_id, &rearm_facts(false))
                .await
                .expect("repeat"),
            DispatchRearmOutcome::NoTransition
        );
        let row = store.find(&run_key).await.expect("find").expect("row");
        assert_eq!(row.status, run_state::RunStatus::InFlight);
    }

    /// Concurrent re-arm attempts race on the one conditional update:
    /// exactly one observes the transition and the rest see a clean
    /// no-op, so the dispatch row is never double-enqueued.
    #[tokio::test]
    async fn concurrent_rearms_transition_the_dispatch_row_exactly_once() {
        let store = memory_store();
        let program_id = fixture_program_id();
        let run_key = dispatch_run_key(program_id);
        store
            .enqueue(
                &run_key,
                WorkflowKind::ProgramDispatch,
                &serde_json::json!({}),
            )
            .await
            .expect("enqueue");
        store
            .complete(&run_key, run_state::RunStatus::Terminal, "dispatch-parked")
            .await
            .expect("terminal");

        let facts = rearm_facts(false);
        let mut handles = Vec::new();
        for _ in 0..8 {
            let store = store.clone();
            let facts = facts.clone();
            handles.push(tokio::spawn(async move {
                rearm_dispatch_row_for_program(&store, program_id, &facts).await
            }));
        }
        let mut rearmed = 0;
        let mut unchanged = 0;
        for handle in handles {
            match handle.await.expect("task").expect("outcome") {
                DispatchRearmOutcome::Rearmed => rearmed += 1,
                DispatchRearmOutcome::NoTransition => unchanged += 1,
                other => panic!("unexpected concurrent outcome: {other:?}"),
            }
        }
        assert_eq!(rearmed, 1, "exactly one caller re-arms the row");
        assert_eq!(unchanged, 7, "the rest see a zero-row no-op");
        let row = store.find(&run_key).await.expect("find").expect("row");
        assert_eq!(row.status, run_state::RunStatus::InFlight);
    }

    /// A store/database failure from the conditional update is returned
    /// to the caller, never swallowed into a retry loop.
    #[tokio::test]
    async fn rearm_database_errors_are_returned_to_the_caller() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(100))
            .connect_lazy("postgres://factory@127.0.0.1:1/factory")
            .expect("lazy pool");
        let store = RunStateStore::Postgres(pool);
        let error =
            rearm_dispatch_row_for_program(&store, fixture_program_id(), &rearm_facts(false))
                .await
                .expect_err("database failure is returned");
        assert!(
            error.contains("dispatch row re-arm failed"),
            "unexpected error: {error}"
        );
    }

    /// The concurrency knob defaults to 2, honours `1..=4`, and clamps
    /// anything outside the bounded range.
    #[test]
    fn program_max_concurrency_reads_default_and_caps_at_four() {
        assert_eq!(parse_program_max_concurrency(None), 2);
        assert_eq!(parse_program_max_concurrency(Some("")), 2);
        assert_eq!(parse_program_max_concurrency(Some("nonsense")), 2);
        assert_eq!(parse_program_max_concurrency(Some("1")), 1);
        assert_eq!(parse_program_max_concurrency(Some(" 2 ")), 2);
        assert_eq!(parse_program_max_concurrency(Some("3")), 3);
        assert_eq!(parse_program_max_concurrency(Some("4")), 4);
        assert_eq!(parse_program_max_concurrency(Some("5")), 4);
        assert_eq!(parse_program_max_concurrency(Some("0")), 1);
    }
}
