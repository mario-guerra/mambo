//! `mambo execute <planning-request-id>` and `mambo approve gate` —
//! sequential plan-execution closure (SALSA-3-24).
//!
//! Both verbs assemble the same immutable durable facts (planning evidence
//! chain, decomposition artifact, execution evidence chains, publication
//! ledger, gate-GO narrations) and ask the pure sequencer
//! [`orchestration::execution::closure`] for exactly one disposition.
//! Nothing here persists progression state.
//!
//! Boundaries (ticket §6 Amendment + discovery §§3–5):
//! - `execute` submits directly to the existing `ExecutionWorkflow`
//!   Restate ingress (`POST …/execute/send`), the SALSA-2-15 precedent;
//!   it never routes through intake and never creates a workflow type.
//! - The CLI never reserves, consumes, or self-authorizes a dispatch
//!   approval — execution admission owns consumption.
//! - `approve gate` reserves and consumes a distinct gate-GO approval
//!   through the blessed `consume_verified` path under the deterministic
//!   consumer key, reconciling idempotently on reruns.

use std::process::ExitCode;

use approvals::{ApprovalRow, ApprovalState, Approvals};
use artifact_store::ArtifactStore;
use evidence::EvidenceStore;
use identity::Action;
use orchestration::{
    autonomy::{
        LatestEnvelope, PLAN_APPROVAL_GATE, PlanClosureContext, approve_plan_inner,
        assemble_plan_facts, current_tier, member_execution_request_id, prepare_member_dispatch,
    },
    consumption::consume_verified,
    execution::{
        ExecutionRequest, RETRY_MEASURE_CHECKPOINT, RETRY_MEASURE_CHECKPOINT_BRANCH,
        RETRY_MEASURE_PRIOR_TAKE_FINDING,
        checkpoint::{CheckpointRef, parse_checkpoint_note},
        closure::{self, ClosureDecision, EscalationDisposition},
        resume::{REVIEW_HOLD_EXHAUSTION_MARKER, TEST_FAIL_EXHAUSTION_MARKER},
    },
};
use uuid::Uuid;

use crate::{CommandFailure, DATABASE_URL_ENV, identity_check, parse_request_records};
use orchestration::autonomy::live_terminal_index;

/// The Restate ingress URL every dispatch submits through.
pub const INGRESS_URL_ENV: &str = "MAMBO_RESTATE_INGRESS_URL";

/// The stage-contract directory (the server driver's existing
/// `MAMBO_STAGE_CONTRACT_ROOT` convention). The budget-class re-arm
/// (gap #93) reads the CURRENT exhausted-stage ceiling from
/// `<root>/<stage>.v0.json`; when the variable is unset the CLI falls
/// back to `contracts/stages` under the repository root.
pub const STAGE_CONTRACT_ROOT_ENV: &str = "MAMBO_STAGE_CONTRACT_ROOT";

/// The stage-contract directory of record for this process: the explicit
/// environment override, else `contracts/stages` under the enclosing git
/// repository. `None` when neither resolves — the budget re-arm lane then
/// refuses legibly; every other lane never needs it.
#[must_use]
pub fn stage_contract_root() -> Option<std::path::PathBuf> {
    if let Ok(root) = std::env::var(STAGE_CONTRACT_ROOT_ENV) {
        return Some(std::path::PathBuf::from(root));
    }
    let cwd = std::env::current_dir().ok()?;
    identity_check::repository_root(&cwd)
        .ok()
        .map(|root| root.join("contracts/stages"))
}

/// Where dispatch narration lines go: the CLI prints them to stdout; the
/// MCP operator server collects them into the tool result, because its
/// stdout carries the MCP protocol stream and must stay silent.
pub type NarrationSink<'a> = &'a mut (dyn FnMut(String) + Send);

pub(crate) fn execute_command(request_id: &str, no_watch: bool, retry: bool) -> ExitCode {
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("execute failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let ingress_url = match std::env::var(INGRESS_URL_ENV) {
        Ok(url) => url,
        Err(_) => {
            eprintln!("execute failed: {INGRESS_URL_ENV} must be set");
            return ExitCode::FAILURE;
        }
    };
    // The retry path can mint a policy approval, so it fails closed
    // before any store is touched when no identity policy loads.
    let identity = if retry {
        match identity_check::load_repository_policy() {
            Ok(policy) => Some(policy),
            Err(error) => {
                eprintln!("execute failed: {error}");
                return ExitCode::FAILURE;
            }
        }
    } else {
        None
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("execute failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let mut narrate = |line: String| println!("{line}");
        let result = match &identity {
            Some(identity) => {
                let contract_root = stage_contract_root();
                execute_retry_inner(
                    &pool,
                    identity,
                    &ingress_url,
                    request_id,
                    contract_root.as_deref(),
                    &mut narrate,
                )
                .await
            }
            None => execute_inner(&pool, &ingress_url, request_id, &mut narrate)
                .await
                .map(RetryOutcome::Dispatched),
        };
        pool.close().await;
        result
    });
    match result {
        Ok(RetryOutcome::AwaitingHuman { tier }) => {
            println!(
                "re-arm parked: tier {} requires an accountable human per {}; run `mambo \
                 approve plan {request_id} --approver <principal>`, then re-run `mambo \
                 execute {request_id} --retry`",
                tier.as_str(),
                policy::POLICY_VERSION
            );
            ExitCode::SUCCESS
        }
        Ok(RetryOutcome::Dispatched(execution_request_id)) => {
            if no_watch {
                return ExitCode::SUCCESS;
            }
            match runtime.block_on(crate::plan::watch(
                &database_url,
                &execution_request_id.to_string(),
            )) {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("execute failed for {request_id}: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Err(failure) => {
            eprintln!("execute failed for {request_id}: {}", failure.message);
            failure.code
        }
    }
}

/// Derives the next eligible member, selects the exact pre-reserved
/// dispatch approval, and submits one `ExecutionRequest` to the Restate
/// ingress. Returns the minted execution request id.
pub async fn execute_inner(
    pool: &sqlx::PgPool,
    ingress_url: &str,
    request_id: &str,
    narrate: NarrationSink<'_>,
) -> Result<Uuid, CommandFailure> {
    let context = assemble_plan_facts(pool, request_id).await?;
    let (ticket_index, member_id) = match closure::derive(&context.facts) {
        Ok(ClosureDecision::NextMember {
            ticket_index,
            member_id,
        }) => (ticket_index, member_id),
        Ok(other) => return Err(CommandFailure::new(render_non_eligible(&other))),
        Err(refusal) => return Err(CommandFailure::new(format!("invalid lineage: {refusal}"))),
    };
    // The deterministic member identity (MAMBO-5-03): the manual verb
    // converges on the same Restate workflow key as the server-side
    // driver, so `execute` against an already-driven run is a no-op.
    let evidence = EvidenceStore::new(pool.clone());
    let execution_request_id = member_execution_request_id(
        &evidence,
        context.planning_request_id,
        ticket_index,
        &context.facts.plan_digest,
    )
    .await?;
    dispatch_member(
        pool,
        ingress_url,
        &context,
        ticket_index,
        &member_id,
        execution_request_id,
        None,
        Vec::new(),
        narrate,
    )
    .await
}

/// The CLI tail of `execute` and `execute --retry`: the shared driver
/// prepares the request (exact approval selection, pinned-target
/// validation, dispatch-time visibility), then this submits it to the
/// Restate ingress and narrates each durable identity. `retry_of`
/// threads gap #62 lineage into the request so the execution terminal
/// carries `execution.retry_of=<id>`; `retry_measures` threads the
/// gap #93 budget-raise facts in beside it as free-form measures.
#[allow(clippy::too_many_arguments)]
async fn dispatch_member(
    pool: &sqlx::PgPool,
    ingress_url: &str,
    context: &PlanClosureContext,
    ticket_index: u32,
    member_id: &str,
    execution_request_id: Uuid,
    retry_of: Option<Uuid>,
    retry_measures: Vec<String>,
    narrate: NarrationSink<'_>,
) -> Result<Uuid, CommandFailure> {
    let request = prepare_member_dispatch(
        pool,
        context,
        ticket_index,
        execution_request_id,
        retry_of,
        retry_measures,
    )
    .await?;
    narrate(format!("planning request: {}", context.planning_request_id));
    narrate(format!("plan digest:      {}", context.facts.plan_digest));
    narrate(format!(
        "member:           {member_id} (index {ticket_index})"
    ));
    narrate(format!("approval id:      {}", request.approval_id));
    narrate(format!("consumer key:     {}", request.consumer_key()));
    if let Some(dead) = retry_of {
        narrate(format!("retry of:         {dead}"));
    }
    // Narrated before submission: on an uncertain outcome the operator
    // reconciles under this durable identity instead of re-dispatching.
    narrate(format!("request id:       {execution_request_id}"));

    submit(ingress_url, &request).await?;
    narrate("disposition:      submitted to ExecutionWorkflow ingress".to_owned());
    Ok(execution_request_id)
}

/// The disposition of one `execute` / `execute --retry` invocation.
#[derive(Debug)]
pub enum RetryOutcome {
    /// An execution request was submitted to the ingress.
    Dispatched(Uuid),
    /// risk-tiers.v0 requires a human grant before the re-arm proceeds.
    AwaitingHuman {
        /// The tier whose policy decision requires the human grant.
        tier: contracts::RiskTier,
    },
}

/// Re-arms a converged plan after a rejected execution whose defects
/// impeach the environment (gap #62), the code take (gap #77), or an
/// exhausted stage budget (gap #93) — never the plan: verifies the parked
/// escalation carries an accountable REJECT disposition and only
/// re-armable defects, mints a fresh dispatch approval under the same
/// risk-tiers.v0 rules as initial auto-approval, and dispatches a new
/// execution whose request id is derived deterministically from the dead
/// execution id so a concurrent second re-arm converges on the same
/// Restate workflow key. Every lane dispatches the identical fresh
/// request: a quality re-arm is a new code take against the same
/// converged plan with a FULL review-hold budget, not a continuation of
/// the dead one; a budget re-arm additionally requires the exhausted
/// stage's CURRENT contract ceiling to exceed the figure the dead take
/// exhausted, and records the verified raise facts beside the
/// `execution.retry_of` lineage.
pub async fn execute_retry_inner(
    pool: &sqlx::PgPool,
    identity: &identity::IdentityPolicy,
    ingress_url: &str,
    request_id: &str,
    stage_contract_root: Option<&std::path::Path>,
    narrate: NarrationSink<'_>,
) -> Result<RetryOutcome, CommandFailure> {
    let context = assemble_plan_facts(pool, request_id).await?;
    let decision = closure::derive(&context.facts)
        .map_err(|refusal| CommandFailure::new(format!("invalid lineage: {refusal}")))?;
    let (ticket_index, member_id, dead_execution_id) =
        rearm_target(&decision).map_err(CommandFailure::new)?;

    // Requirement: only environment, quality, or budget faults re-arm —
    // tooling failures impeach the environment, quality failures impeach
    // the code take, budget stops impeach an exhausted ceiling, and none
    // impeaches the converged plan. Anything else (in-doubt markers,
    // admission refusals, unrecognized taxonomy tokens, or an absent
    // diagnosis) refuses legibly.
    let diagnosis = dead_execution_diagnosis(pool, dead_execution_id).await?;
    let (gate, defects) = match diagnosis {
        Some((gate, defects)) => (Some(gate), defects),
        None => (None, Vec::new()),
    };
    let lane = rearm_defect_class(dead_execution_id, &defects).map_err(CommandFailure::new)?;
    narrate(format!(
        "re-arm lane:      {}",
        match lane {
            RearmLane::Environment => "environment (Tooling stage failure)",
            RearmLane::Quality => "quality (fresh code take, full review-hold budget)",
            RearmLane::Budget => "budget (fresh take, gated on a verified stage-budget raise)",
        }
    ));

    // Budget-raise precondition (gap #93): the retry must not march into
    // the same wall. The dead terminal's envelope carries the spend; the
    // CURRENT stage contract carries the ceiling; the verified facts are
    // narrated here and recorded in the evidence beside the
    // `execution.retry_of` lineage via the request's free-form measures.
    let mut retry_measures = if lane == RearmLane::Budget {
        let gate = gate.expect("a budget-class lane always has a diagnosed gate");
        let position = dead_execution_budget_position(pool, dead_execution_id).await?;
        let raise = verify_budget_raise(dead_execution_id, &gate, position, stage_contract_root)
            .map_err(CommandFailure::new)?;
        narrate(format!(
            "budget raise:     stage {} ceiling ${:.2} -> ${:.2} (spend at death ${:.2})",
            raise.stage, raise.old_ceiling_usd, raise.new_ceiling_usd, raise.spend_usd
        ));
        let mut measures = raise.measures();
        // MAMBO-6-04: the dead take's budget-stop checkpoint (preserved by
        // the stage runner, carried in the escalation defect detail) rides
        // the same free-form measures; the retried code stage resumes over
        // it instead of rebuilding from the fresh base.
        match budget_checkpoint_from_defects(&defects) {
            Some(checkpoint) => {
                narrate(format!(
                    "checkpoint:       resume over {} (branch {})",
                    checkpoint.sha, checkpoint.branch
                ));
                measures.push(format!("{RETRY_MEASURE_CHECKPOINT}={}", checkpoint.sha));
                measures.push(format!(
                    "{RETRY_MEASURE_CHECKPOINT_BRANCH}={}",
                    checkpoint.branch
                ));
            }
            None => narrate(
                "checkpoint:       none recorded by the dead take; \
                 the retry rebuilds from the fresh base"
                    .to_owned(),
            ),
        }
        measures
    } else {
        Vec::new()
    };

    // MAMBO-3-52 (gap #104): forward the rejected take's sealed review
    // findings into the fresh take's code stage, on every re-arm lane.
    // The digests ride the same free-form retry measures as the budget
    // facts — recorded in the new execution's terminal evidence beside
    // `execution.retry_of` — and the dispatch wiring materializes the
    // artifacts as advisory code-stage input. A rejected take that sealed
    // no review stage forwards nothing, and the re-arm proceeds unchanged.
    let forwarded = forwarded_prior_take_findings(pool, dead_execution_id).await?;
    if forwarded.is_empty() {
        narrate("prior findings:   none sealed by the rejected take; nothing forwarded".to_owned());
    } else {
        narrate(format!(
            "prior findings:   forwarding {} review-findings artifact(s) from the rejected take",
            forwarded.len()
        ));
    }
    retry_measures.extend(
        forwarded
            .iter()
            .map(|digest| format!("{RETRY_MEASURE_PRIOR_TAKE_FINDING}={digest}")),
    );

    // Idempotency is derived from the dead execution request id: the same
    // dead execution always re-arms to the same v7 request id, so a second
    // concurrent re-arm either trips this lineage guard or attaches to the
    // identical Restate workflow key instead of double-dispatching.
    let retry_id = retry_execution_request_id(dead_execution_id);
    let lineage: Vec<Uuid> = context
        .facts
        .executions
        .iter()
        .map(|execution| execution.request_id)
        .collect();
    ensure_first_rearm(&lineage, dead_execution_id, retry_id).map_err(CommandFailure::new)?;

    // Mint a fresh approval for the same plan digest under the same
    // policy rules as initial auto-approval: reconcile-first (an existing
    // reserved grant, including a human T3 grant, is reused), then T0-T2
    // auto-mints as the policy principal and T3 parks awaiting a human.
    let rows = Approvals::new(pool.clone())
        .for_request(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let already_reserved = rows.iter().any(|row| {
        row.state == ApprovalState::Reserved
            && row.gate == PLAN_APPROVAL_GATE
            && row.approved_digest == context.facts.plan_digest
    });
    if !already_reserved {
        let tier = current_tier(pool, request_id).await?;
        if policy::plan_approval_decision(tier)
            == contracts::PolicyDecisionValue::HumanApprovalRequired
        {
            return Ok(RetryOutcome::AwaitingHuman { tier });
        }
        approve_plan_inner(
            pool,
            identity,
            request_id,
            policy::POLICY_PRINCIPAL,
            false,
            None,
        )
        .await?;
    }

    let dispatched = dispatch_member(
        pool,
        ingress_url,
        &context,
        ticket_index,
        &member_id,
        retry_id,
        Some(dead_execution_id),
        retry_measures,
        narrate,
    )
    .await?;
    Ok(RetryOutcome::Dispatched(dispatched))
}

/// The re-arm candidate of a converged plan: the dead execution its
/// closure parks on an escalation (MAMBO-5-09 `retry_execution`
/// eligibility input). Unlike the full retry path this does not yet
/// require the REJECT disposition: the MCP server derives eligibility
/// from the dead execution's own diagnosis FIRST, so a refusal names the
/// taxonomy-correct alternative path before any disposition-state check.
pub async fn rearm_candidate(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<Uuid, CommandFailure> {
    let context = assemble_plan_facts(pool, request_id).await?;
    let decision = closure::derive(&context.facts)
        .map_err(|refusal| CommandFailure::new(format!("invalid lineage: {refusal}")))?;
    match decision {
        ClosureDecision::EscalationParked {
            execution_request_id,
            ..
        } => Ok(execution_request_id),
        ClosureDecision::NextMember {
            ticket_index,
            member_id,
        } => Err(CommandFailure::new(format!(
            "cannot re-arm: no execution is parked on a rejected escalation; the next action \
             is dispatching member {member_id} (index {ticket_index}) via `mambo execute` \
             (without --retry)"
        ))),
        other => Err(CommandFailure::new(format!(
            "cannot re-arm: {}",
            render_non_eligible(&other)
        ))),
    }
}

/// Maps the sequencer's disposition to the one re-armable shape: an
/// escalation parked with an accountable REJECT disposition. Every other
/// disposition refuses with the invariant it protects (gap #62).
fn rearm_target(decision: &ClosureDecision) -> Result<(u32, String, Uuid), String> {
    match decision {
        ClosureDecision::EscalationParked {
            ticket_index,
            member_id,
            execution_request_id,
            disposition: EscalationDisposition::Rejected,
            ..
        } => Ok((*ticket_index, member_id.clone(), *execution_request_id)),
        ClosureDecision::EscalationParked {
            execution_request_id,
            disposition: EscalationDisposition::Accepted,
            ..
        } => Err(format!(
            "cannot re-arm: the escalation of execution {execution_request_id} was ACCEPTED by \
             an accountable human; an accepted disposition stands and is never re-armed"
        )),
        ClosureDecision::EscalationParked {
            execution_request_id,
            disposition: EscalationDisposition::Unresolved,
            ..
        } => Err(format!(
            "cannot re-arm: the escalation of execution {execution_request_id} has no \
             accountable disposition; resolve it first with `mambo escalation resolve \
             {execution_request_id} --decision reject ...`"
        )),
        ClosureDecision::NextMember {
            ticket_index,
            member_id,
        } => Err(format!(
            "cannot re-arm: no execution is parked on a rejected escalation; the next action \
             is dispatching member {member_id} (index {ticket_index}) via `mambo execute` \
             (without --retry)"
        )),
        other => Err(format!("cannot re-arm: {}", render_non_eligible(other))),
    }
}

/// The `(gate, defects)` diagnosis of the dead execution's terminal
/// escalation, read from its durable evidence — the exact record the
/// `--retry` taxonomy reasons over, shared with the MCP server's
/// pre-dispatch eligibility probe (MAMBO-5-09). `None` when the terminal
/// carries no escalation diagnosis.
pub async fn dead_execution_diagnosis(
    pool: &sqlx::PgPool,
    dead_execution_id: Uuid,
) -> Result<Option<(String, Vec<String>)>, CommandFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(&dead_execution_id.to_string())
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "execution {dead_execution_id} has no evidence records"
        )));
    }
    let history = parse_request_records(&records)
        .map_err(|error| CommandFailure::new(format!("execution {dead_execution_id}: {error}")))?;
    // The dead take's facts live on its NEWEST staged terminal: a
    // review-loop grant (gap #73) resumes the same request, so a later
    // escalated terminal supersedes the first one.
    let Some(terminal) = live_terminal_index(&history).map(|index| &history[index].envelope) else {
        return Ok(None);
    };
    Ok(terminal
        .escalation_diagnosis()
        .map(|(gate, _, defects)| (gate.to_owned(), defects.to_vec())))
}

/// MAMBO-3-52 (gap #104): the review-findings artifact digests the dead
/// execution sealed, in stage order, read from its durable terminal
/// envelope and classified by fetched content. Advisory fail-open on
/// facts: no sealed review stages, a missing artifact, or an
/// unclassifiable review record each forward nothing (never a re-arm
/// failure); only an infrastructure read error propagates.
async fn forwarded_prior_take_findings(
    pool: &sqlx::PgPool,
    dead_execution_id: Uuid,
) -> Result<Vec<String>, CommandFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(&dead_execution_id.to_string())
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let history = parse_request_records(&records)
        .map_err(|error| CommandFailure::new(format!("execution {dead_execution_id}: {error}")))?;
    // Newest staged terminal: see `dead_execution_diagnosis`.
    let Some(terminal) = live_terminal_index(&history).map(|index| &history[index]) else {
        return Ok(Vec::new());
    };
    let rounds = sealed_review_artifact_digests(&terminal.envelope);
    if rounds.is_empty() {
        return Ok(Vec::new());
    }
    let store = ArtifactStore::new(pool.clone());
    let mut bytes_by_digest = std::collections::BTreeMap::new();
    for digest in rounds.iter().flatten() {
        if let Some(artifact) = store
            .get(digest)
            .await
            .map_err(|error| CommandFailure::new(error.to_string()))?
        {
            bytes_by_digest.insert(digest.clone(), artifact.content);
        }
    }
    Ok(select_review_findings(&rounds, &bytes_by_digest))
}

/// The artifact digests of every sealed review stage in the dead take's
/// terminal envelope, one list per review round in stage order. Execution
/// terminals are `evidence-envelope.v2`; anything else (or a review
/// record without artifacts) contributes nothing.
fn sealed_review_artifact_digests(terminal: &LatestEnvelope) -> Vec<Vec<String>> {
    let LatestEnvelope::V2(envelope) = terminal else {
        return Vec::new();
    };
    envelope
        .stages
        .iter()
        .filter(|stage| stage.name == contracts::StageNameV1::Review)
        .map(|stage| stage.artifacts.clone().unwrap_or_default())
        .collect()
}

/// Picks each review round's findings artifact by content: a review stage
/// seals `review.v1` (markdown prose) and `review-findings.v1` (the JSON
/// verdict/findings document), recorded as bare digests — so the findings
/// artifact is the one whose fetched bytes parse as a JSON object with a
/// `findings` array. A round with no classifiable artifact forwards
/// nothing from that round.
fn select_review_findings(
    rounds: &[Vec<String>],
    bytes_by_digest: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Vec<String> {
    rounds
        .iter()
        .filter_map(|artifacts| {
            artifacts
                .iter()
                .find(|digest| {
                    bytes_by_digest
                        .get(*digest)
                        .is_some_and(|bytes| is_review_findings_json(bytes))
                })
                .cloned()
        })
        .collect()
}

/// Whether the bytes are a `review-findings.v1`-shaped JSON document: an
/// object carrying a `findings` array. The prose `review.v1` artifact is
/// markdown and never parses as such.
fn is_review_findings_json(bytes: &[u8]) -> bool {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .as_ref()
        .and_then(serde_json::Value::as_object)
        .is_some_and(|object| {
            object
                .get("findings")
                .is_some_and(serde_json::Value::is_array)
        })
}

/// The re-armable lane a dead execution's defects select (gap #77): what
/// a failure impeaches decides the lane, and neither lane impeaches the
/// converged plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RearmLane {
    /// Every defect is an environment (Tooling) stage failure (gap #62).
    Environment,
    /// Every defect is re-armable and at least one impeaches the code
    /// take: a Substantive/Format stage failure or a review-hold
    /// exhaustion. The re-arm is a fresh take with a FULL review-hold
    /// budget — a new execution request, never a continuation.
    Quality,
    /// Every defect is a budget-class stop (gap #93): the recorded
    /// taxonomy token is one of the engine's `Budget*` termination
    /// reasons (turn cap, mid-stage cost refusal, wall-clock cap, …) —
    /// never a prose match. Eligible only after a verified raise of the
    /// exhausted stage's contract budget; mixed budget+non-budget sets
    /// refuse exactly as before this lane existed.
    Budget,
}

/// The fail-closed defect classification (gap #77, gap #93). The engine
/// writes stage failures as `stage-failure (<taxonomy>): <detail>` with
/// the runner's taxonomy Debug token; tokens are compared
/// case-insensitively because some wiring fallbacks lowercase them.
/// Exhaustive over one defect set with an explicit refusing default:
/// - `Tooling` → environment lane (exactly as today);
/// - `Substantive`/`Format`, `review-hold-exhaustion:`, and
///   `test-fail-exhaustion:` defects → quality lane (both exhaustion
///   markers impeach the take at a gate, never the converged plan; a
///   fresh take with full budgets re-enters both lanes);
/// - in-doubt markers, admission refusals, an absent diagnosis, any
///   unrecognized taxonomy token, and free-text defects each refuse with
///   their own message — an unclassifiable defect re-arms nothing.
///
/// A mixed environment+quality set re-arms via the quality lane (every
/// defect is individually re-armable and a fresh take also re-enters the
/// environment); any single non-re-armable defect refuses the whole set.
///
/// Gap #93 amendment: a defect set that is EXCLUSIVELY budget-class —
/// every taxonomy token is one of the engine's recorded `Budget*`
/// termination reasons — selects the budget lane, whose re-arm is gated
/// downstream on a verified raise of the exhausted stage budget. A mixed
/// set (budget + anything accountable that is not budget) falls through
/// to the pre-existing loop and refuses with exactly the message it
/// produced before this lane existed.
fn rearm_defect_class(dead_execution_id: Uuid, defects: &[String]) -> Result<RearmLane, String> {
    if defects.is_empty() {
        return Err(format!(
            "cannot re-arm: execution {dead_execution_id} records no escalation defects, so \
             the failure class cannot be established; resubmit the ticket instead"
        ));
    }
    if defects.iter().all(|defect| budget_class_defect(defect)) {
        return Ok(RearmLane::Budget);
    }
    let mut lane = RearmLane::Environment;
    for defect in defects {
        if defect.starts_with(REVIEW_HOLD_EXHAUSTION_MARKER)
            || defect.starts_with(TEST_FAIL_EXHAUSTION_MARKER)
        {
            lane = RearmLane::Quality;
            continue;
        }
        if let Some(taxonomy) = defect
            .strip_prefix("stage-failure (")
            .and_then(|rest| rest.split_once(')'))
            .map(|(taxonomy, _)| taxonomy)
        {
            if taxonomy.eq_ignore_ascii_case("tooling") {
                continue;
            }
            if taxonomy.eq_ignore_ascii_case("substantive")
                || taxonomy.eq_ignore_ascii_case("format")
            {
                lane = RearmLane::Quality;
                continue;
            }
            // The explicit refusing default: an unrecognized taxonomy
            // token re-arms nothing.
            return Err(format!(
                "cannot re-arm: execution {dead_execution_id} defect carries taxonomy \
                 {taxonomy}, which is neither environment (Tooling) nor quality \
                 (Substantive/Format) class: {defect}; an unrecognized taxonomy re-arms \
                 nothing; resubmit the ticket instead"
            ));
        }
        if defect.starts_with("in-doubt-operation:") {
            return Err(format!(
                "cannot re-arm: execution {dead_execution_id} defect leaves an operation in \
                 doubt: {defect}; nothing may be re-armed until the in-doubt operation is \
                 reconciled; resubmit the ticket instead"
            ));
        }
        if defect.starts_with("admission-refused:") {
            return Err(format!(
                "cannot re-arm: execution {dead_execution_id} was refused at admission: \
                 {defect}; an admission refusal impeaches the request, not the environment \
                 or the take; resubmit the ticket instead"
            ));
        }
        return Err(format!(
            "cannot re-arm: execution {dead_execution_id} defect is neither an environment \
             (Tooling) nor a quality (Substantive/Format/review-hold-exhaustion/\
             test-fail-exhaustion) failure: {defect}; re-arm applies only to environment \
             and quality faults; resubmit the ticket instead"
        ));
    }
    Ok(lane)
}

/// Whether one defect string records a budget-class termination reason:
/// the engine grammar `stage-failure (<taxonomy>): <detail>` with a
/// taxonomy token starting `Budget` (the runner's `BudgetTurnCap`,
/// `BudgetMidStageRefused` — today's `MidStageInputCostExceedsRemaining`
/// stop — `BudgetWallTimeCap`, and kin). Case-insensitive because some
/// wiring fallbacks lowercase the token; never a match on defect prose.
fn budget_class_defect(defect: &str) -> bool {
    defect
        .strip_prefix("stage-failure (")
        .and_then(|rest| rest.split_once(')'))
        .is_some_and(|(taxonomy, _)| taxonomy.to_ascii_lowercase().starts_with("budget"))
}

/// MAMBO-6-04: the budget-stop checkpoint the dead take's stage runner
/// preserved, parsed from its budget-class escalation defects (the runner
/// appends the [`parse_checkpoint_note`] grammar to the stage-failure
/// detail). `None` — a fresh-base retry — when no defect carries a
/// well-formed note, including the explicit clean-workspace
/// `no budget-stop checkpoint` disposition.
fn budget_checkpoint_from_defects(defects: &[String]) -> Option<CheckpointRef> {
    defects
        .iter()
        .filter(|defect| budget_class_defect(defect))
        .find_map(|defect| parse_checkpoint_note(defect))
}

/// The dead take's budget position, read from its terminal envelope's
/// economics facts: `(spend at death, ceiling at death)`. The envelope
/// records `budget_utilization = spend / ceiling`, so the ceiling the
/// take ran under is recovered as `spend / utilization`; when the
/// envelope records zero utilization the spend itself is the only
/// durable figure and stands in for the ceiling.
async fn dead_execution_budget_position(
    pool: &sqlx::PgPool,
    dead_execution_id: Uuid,
) -> Result<BudgetPosition, CommandFailure> {
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(&dead_execution_id.to_string())
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let history = parse_request_records(&records)
        .map_err(|error| CommandFailure::new(format!("execution {dead_execution_id}: {error}")))?;
    // Newest staged terminal: see `dead_execution_diagnosis`. A resumed
    // take's terminal carries the whole take's accumulated economics.
    let economics = live_terminal_index(&history)
        .map(|index| &history[index])
        .ok_or_else(|| {
            CommandFailure::not_found(format!(
                "execution {dead_execution_id} has no evidence records"
            ))
        })?
        .envelope
        .economics();
    let spend_usd = economics.model_cost_usd;
    let old_ceiling_usd = if economics.budget_utilization > 0.0 {
        economics.model_cost_usd / economics.budget_utilization
    } else {
        spend_usd
    };
    Ok(BudgetPosition {
        spend_usd,
        old_ceiling_usd,
    })
}

/// The dead take's durable budget facts at death.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BudgetPosition {
    /// Model spend recorded on the terminal envelope.
    spend_usd: f64,
    /// The ceiling the take ran under, recovered from the envelope.
    old_ceiling_usd: f64,
}

/// One verified budget raise (gap #93): the exhausted stage, the figures
/// the comparison reasoned over, and the measure lines that record them
/// in the evidence beside `execution.retry_of`.
#[derive(Debug, Clone, PartialEq)]
pub struct BudgetRaise {
    /// The exhausted stage (the dead take's escalation gate).
    pub stage: String,
    /// The ceiling the dead take ran under, from its terminal envelope.
    pub old_ceiling_usd: f64,
    /// Model spend at death, from the terminal envelope's economics.
    pub spend_usd: f64,
    /// The CURRENT `cost_usd` ceiling in the stage contract file.
    pub new_ceiling_usd: f64,
}

impl BudgetRaise {
    /// The raise facts as free-form evidence measures, the exact grammar
    /// family of `execution.retry_of=<id>` — no schema change.
    #[must_use]
    pub fn measures(&self) -> Vec<String> {
        vec![
            format!("execution.budget_rearm.stage={}", self.stage),
            format!(
                "execution.budget_rearm.old_ceiling_usd={:.2}",
                self.old_ceiling_usd
            ),
            format!(
                "execution.budget_rearm.spend_at_death_usd={:.2}",
                self.spend_usd
            ),
            format!(
                "execution.budget_rearm.new_ceiling_usd={:.2}",
                self.new_ceiling_usd
            ),
        ]
    }
}

/// The gap #93 raise precondition, fail closed: the CURRENT stage
/// contract's `cost_usd` for the exhausted stage must exceed the figure
/// the dead take exhausted (the larger of its spend at death and the
/// ceiling it ran under) — otherwise the retry would march into the same
/// wall, and the refusal names the stage, the exhausted figure, and the
/// exact file to edit.
fn verify_budget_raise(
    dead_execution_id: Uuid,
    gate: &str,
    position: BudgetPosition,
    stage_contract_root: Option<&std::path::Path>,
) -> Result<BudgetRaise, String> {
    let contract_file = format!("contracts/stages/{gate}.v0.json");
    let Some(root) = stage_contract_root else {
        return Err(format!(
            "cannot re-arm: execution {dead_execution_id} died on a budget stop at stage \
             {gate}, and the raise precondition cannot be verified because no stage-contract \
             directory is resolvable; set {STAGE_CONTRACT_ROOT_ENV} to the contracts/stages \
             directory and re-run"
        ));
    };
    let path = root.join(format!("{gate}.v0.json"));
    let bytes = std::fs::read(&path).map_err(|error| {
        format!(
            "cannot re-arm: execution {dead_execution_id} died on a budget stop at stage \
             {gate}, and the current stage contract {} is not readable: {error}",
            path.display()
        )
    })?;
    let contract: contracts::StageContract = serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "cannot re-arm: execution {dead_execution_id} died on a budget stop at stage \
             {gate}, and the current stage contract {} is invalid: {error}",
            path.display()
        )
    })?;
    let exhausted_usd = position.spend_usd.max(position.old_ceiling_usd);
    let Some(new_ceiling_usd) = contract.budgets.cost_usd else {
        return Err(format!(
            "cannot re-arm: execution {dead_execution_id} died on a budget stop at stage \
             {gate} after exhausting ${exhausted_usd:.2}, and {contract_file} declares no \
             cost_usd budget to compare against; set cost_usd above ${exhausted_usd:.2} in \
             {contract_file}, then re-run `mambo execute <planning-request-id> --retry`"
        ));
    };
    if new_ceiling_usd <= exhausted_usd {
        return Err(format!(
            "cannot re-arm: execution {dead_execution_id} died on a budget stop at stage \
             {gate} after exhausting ${exhausted_usd:.2} (spend at death \
             ${:.2}, ceiling at death ${:.2}), and the current cost_usd \
             ${new_ceiling_usd:.2} in {contract_file} does not exceed that figure; raise \
             cost_usd above ${exhausted_usd:.2} in {contract_file}, then re-run `mambo \
             execute <planning-request-id> --retry`",
            position.spend_usd, position.old_ceiling_usd
        ));
    }
    Ok(BudgetRaise {
        stage: gate.to_owned(),
        old_ceiling_usd: position.old_ceiling_usd,
        spend_usd: position.spend_usd,
        new_ceiling_usd,
    })
}

/// The deterministic re-arm request id: a UUIDv7-shaped digest of the dead
/// execution request id. One dead execution maps to exactly one retry id,
/// so concurrent re-arms collide on the Restate workflow key instead of
/// double-dispatching, and the lineage guard can detect a completed
/// re-arm durably.
fn retry_execution_request_id(dead_execution_id: Uuid) -> Uuid {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(format!("execution-retry.v1:{dead_execution_id}"));
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    // Admission requires UUIDv7 request ids: stamp version and variant.
    bytes[6] = (bytes[6] & 0x0f) | 0x70;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes)
}

/// Refuses a second re-arm of the same dead execution: once the derived
/// retry id appears in the plan's execution lineage, the re-arm already
/// happened and its outcome governs.
fn ensure_first_rearm(
    lineage: &[Uuid],
    dead_execution_id: Uuid,
    retry_id: Uuid,
) -> Result<(), String> {
    if lineage.contains(&retry_id) {
        return Err(format!(
            "cannot re-arm: execution {dead_execution_id} was already re-armed as execution \
             {retry_id}; a dead execution is re-armed at most once; inspect it with `mambo \
             evidence {retry_id}`"
        ));
    }
    Ok(())
}

/// Submits the request to the durable async ingress form. Restate keys the
/// workflow by the request id, so resubmitting the identical body is
/// idempotent; the handler rejects any body/key mismatch (discovery §3).
/// MAMBO-5-05: the version-skew guard runs first — `ExecutionRequest` is a
/// versioned ingress shape, and a wire-newer CLI refuses fail-closed.
async fn submit(ingress_url: &str, request: &ExecutionRequest) -> Result<(), CommandFailure> {
    crate::skew::preflight(ingress_url).await?;
    let url = format!(
        "{}/ExecutionWorkflow/{}/execute/send",
        ingress_url.trim_end_matches('/'),
        request.request_id
    );
    let response = reqwest::Client::new()
        .post(&url)
        .json(request)
        .send()
        .await
        .map_err(|error| {
            CommandFailure::new(format!(
                "ingress submission failed: {error}; the submission outcome is uncertain — \
                 wait for the consumption narration (`mambo runs show {}`) before re-running \
                 execute; never dispatch a replacement request",
                request.planning_request_id
            ))
        })?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(CommandFailure::new(format!(
            "ingress returned HTTP {status}: {body}"
        )));
    }
    Ok(())
}

/// Renders every non-eligible sequencer disposition as an actionable
/// refusal (plan T2 §3).
pub(crate) fn render_non_eligible(decision: &ClosureDecision) -> String {
    match decision {
        ClosureDecision::NextMember { .. } => unreachable!("eligible decision is not a refusal"),
        ClosureDecision::PublicationParked {
            ticket_index,
            member_id,
            execution_request_id,
            result_tree_digest,
        } => format!(
            "publication parked: member {member_id} (index {ticket_index}, execution \
             {execution_request_id}) is accepted but its result tree {result_tree_digest} has \
             no exact-match publication record; run `mambo publish {execution_request_id}`"
        ),
        ClosureDecision::GateParked {
            ticket_index,
            member_id,
            gate,
            execution_request_id,
            result_tree_digest,
            expected_consumer_key,
        } => format!(
            "gate parked: member {member_id} (index {ticket_index}, execution \
             {execution_request_id}) declares gate {gate} and awaits a consumed gate-GO \
             approval bound to {result_tree_digest} under consumer key \
             {expected_consumer_key}; run `mambo approve gate <planning-request-id> \
             --approver <principal>`"
        ),
        ClosureDecision::EscalationParked {
            ticket_index,
            member_id,
            execution_request_id,
            gate,
            disposition,
        } => format!(
            "escalation parked: member {member_id} (index {ticket_index}, execution \
             {execution_request_id}) escalated at gate {gate} \
             (disposition: {}); plan execution cannot continue past an escalated member{}",
            disposition.as_str(),
            if *disposition == EscalationDisposition::Rejected {
                "; an environment-, quality-, or budget-class failure can be re-armed with \
                 `mambo execute <planning-request-id> --retry`"
            } else {
                ""
            }
        ),
        ClosureDecision::InDoubt {
            ticket_index,
            member_id,
            execution_request_id,
        } => format!(
            "in doubt: member {member_id} (index {ticket_index}) has a consumed dispatch \
             approval for execution {execution_request_id} but no terminal evidence; the \
             execution may still be running — wait or inspect `mambo evidence \
             {execution_request_id}`"
        ),
        ClosureDecision::Complete => {
            "plan execution is already complete: every member is accepted, published, and \
             released"
                .to_owned()
        }
    }
}

pub(crate) fn approve_gate_command(request_id: &str, approver: &str) -> ExitCode {
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("gate approval failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    // Fail closed before any store is touched: no policy, no command.
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("gate approval failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("gate approval failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| CommandFailure::new(format!("database connection failed: {error}")))?;
        let result = approve_gate_inner(&pool, &policy, request_id, approver).await;
        pool.close().await;
        result
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            eprintln!("gate approval failed for {request_id}: {}", failure.message);
            failure.code
        }
    }
}

/// Gate-GO flow (plan T3): the member identity, gate, and bound digest are
/// all derived from durable facts — the caller supplies only the planning
/// request and their principal. Reconcile-first: an existing consumption
/// under the deterministic key replays idempotently; an existing reserved
/// row is consumed; otherwise reserve-then-consume. Never a replacement
/// authorization under a different identity.
async fn approve_gate_inner(
    pool: &sqlx::PgPool,
    policy: &identity::IdentityPolicy,
    request_id: &str,
    approver: &str,
) -> Result<(), CommandFailure> {
    if !approvals::is_principal(approver) {
        return Err(CommandFailure::new(format!(
            "approver must be a canonical principal (v1 form): {approver}"
        )));
    }
    policy
        .require(approver, Action::Approve)
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let context = assemble_plan_facts(pool, request_id).await?;
    let (ticket_index, member_id, gate, result_tree_digest, consumer_key) =
        match closure::derive(&context.facts) {
            Ok(ClosureDecision::GateParked {
                ticket_index,
                member_id,
                gate,
                result_tree_digest,
                expected_consumer_key,
                ..
            }) => (
                ticket_index,
                member_id,
                gate,
                result_tree_digest,
                expected_consumer_key,
            ),
            Ok(other) => {
                return Err(CommandFailure::new(format!(
                    "no member is gate parked; {}",
                    render_gate_ineligible(&other)
                )));
            }
            Err(refusal) => return Err(CommandFailure::new(format!("invalid lineage: {refusal}"))),
        };

    let approvals_store = Approvals::new(pool.clone());
    let rows = approvals_store
        .for_request(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let matching: Vec<&ApprovalRow> = rows
        .iter()
        .filter(|row| row.gate == gate && row.approved_digest == result_tree_digest)
        .collect();
    // Reconcile-first under the deterministic identity: a row already
    // consumed by this exact consumer key replays idempotently (healing a
    // crash between CAS and narration); exactly one reserved row consumes;
    // multiple reserved rows are ambiguous; none reserves fresh.
    let approval_id = if let Some(consumed) = matching.iter().find(|row| {
        row.state == ApprovalState::Consumed && row.consumer_key.as_deref() == Some(&*consumer_key)
    }) {
        consumed.approval_id.clone()
    } else {
        let reserved: Vec<&ApprovalRow> = matching
            .iter()
            .filter(|row| row.state == ApprovalState::Reserved)
            .copied()
            .collect();
        match reserved.as_slice() {
            [] => approvals_store
                .reserve(
                    policy,
                    Action::Approve,
                    request_id,
                    &gate,
                    &result_tree_digest,
                    approver,
                )
                .await
                .map_err(|error| CommandFailure::new(error.to_string()))?,
            [row] => row.approval_id.clone(),
            many => {
                return Err(CommandFailure::new(format!(
                    "{} reserved approvals match gate {gate} and digest {result_tree_digest}; \
                     ambiguous — revoke the surplus with `mambo approve revoke`",
                    many.len()
                )));
            }
        }
    };

    let artifacts = ArtifactStore::new(pool.clone());
    let evidence = EvidenceStore::new(pool.clone());
    let consumed = consume_verified(
        &approvals_store,
        &artifacts,
        &evidence,
        &approval_id,
        &consumer_key,
        &result_tree_digest,
    )
    .await
    .map_err(|error| CommandFailure::new(error.to_string()))?;

    println!("gate approval: {approval_id}");
    println!("gate:          {gate}");
    println!("member:        {member_id} (index {ticket_index})");
    println!("bound digest:  {result_tree_digest}");
    println!("consumer key:  {consumer_key}");
    println!(
        "narration seq: {}{}",
        consumed.narration.seq,
        match consumed.outcome {
            approvals::ConsumeOutcome::Consumed => "",
            approvals::ConsumeOutcome::Replayed => " (replayed consumption)",
        }
    );
    Ok(())
}

/// The gate verb's counterpart of [`render_non_eligible`]: names what the
/// plan is actually waiting on when no member is gate parked.
fn render_gate_ineligible(decision: &ClosureDecision) -> String {
    match decision {
        ClosureDecision::NextMember {
            ticket_index,
            member_id,
        } => format!(
            "the next action is dispatching member {member_id} (index {ticket_index}) via \
             `mambo execute`"
        ),
        ClosureDecision::GateParked { .. } => {
            unreachable!("gate-parked is the eligible disposition")
        }
        other => render_non_eligible(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orchestration::execution::machine::{
        CompletedStageRecord, EnvelopeIdentity, ExecStage, NamedDigest, TerminalOutcome,
        build_terminal_envelope,
    };

    const DIGEST_A: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn dead_id() -> Uuid {
        Uuid::parse_str("01900000-0000-7000-8000-00000000dead").unwrap()
    }

    fn parked(disposition: EscalationDisposition) -> ClosureDecision {
        ClosureDecision::EscalationParked {
            ticket_index: 1,
            member_id: "SALSA-X-02".to_owned(),
            execution_request_id: dead_id(),
            gate: "code".to_owned(),
            disposition,
        }
    }

    /// MAMBO-6-04 AC2→AC3 plumbing: a budget-class defect carrying the
    /// runner's checkpoint note yields the checkpoint ref; clean-workspace
    /// dispositions, malformed notes, and non-budget defects yield the
    /// fresh-base `None`.
    #[test]
    fn budget_checkpoint_parses_only_wellformed_budget_defect_notes() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let branch = "checkpoint/01900000-0000-7000-8000-00000000dead";
        let defects = vec![format!(
            "stage-failure (BudgetTurnCap): agent exited with 1: boom; \
             budget-stop checkpoint {sha} on branch {branch}"
        )];
        let found = budget_checkpoint_from_defects(&defects).expect("checkpoint parsed");
        assert_eq!(found.sha, sha);
        assert_eq!(found.branch, branch);

        // Clean-workspace disposition: explicit no-checkpoint note.
        let clean = vec![
            "stage-failure (BudgetMidStageRefused): agent exited with 1: stop; \
             no budget-stop checkpoint: the workspace held no work-in-progress \
             beyond the stage baseline"
                .to_owned(),
        ];
        assert_eq!(budget_checkpoint_from_defects(&clean), None);

        // A note on a non-budget defect never selects a checkpoint.
        let non_budget = vec![format!(
            "stage-failure (Substantive): review refused; \
             budget-stop checkpoint {sha} on branch {branch}"
        )];
        assert_eq!(budget_checkpoint_from_defects(&non_budget), None);

        // Malformed sha parses as no checkpoint.
        let malformed = vec![
            "stage-failure (BudgetTurnCap): x; budget-stop checkpoint deadbeef on branch b"
                .to_owned(),
        ];
        assert_eq!(budget_checkpoint_from_defects(&malformed), None);
    }

    /// One sealed stage record for a hand-built terminal envelope.
    fn sealed(
        stage: ExecStage,
        verdict: contracts::StageVerdict,
        artifacts: &[(&str, &str)],
    ) -> CompletedStageRecord {
        CompletedStageRecord {
            stage,
            stage_id: Uuid::now_v7(),
            attempt: 1,
            verdict,
            started_at: Default::default(),
            ended_at: Default::default(),
            inputs: Vec::new(),
            artifacts: artifacts
                .iter()
                .map(|(name, digest)| NamedDigest::new(name, digest))
                .collect(),
            invocations: Vec::new(),
            performer: None,
        }
    }

    /// A rejected take's terminal envelope, wrapped the way the durable
    /// evidence read hands it back.
    fn terminal_envelope(stages: &[CompletedStageRecord]) -> LatestEnvelope {
        let identity = EnvelopeIdentity {
            request_id: dead_id(),
            planning_request_id: Uuid::now_v7(),
            workflow_version: "wf-1".to_owned(),
            policy_version: "pol-1".to_owned(),
            target_refs: vec!["repo@0000000000000000000000000000000000000000".to_owned()],
            risk_tier: contracts::RiskTier::T1,
            budget_usd: 10.0,
            binding_measures: Vec::new(),
            consumption: None,
        };
        let outcome = TerminalOutcome::Escalated {
            gate: "review".to_owned(),
            iterations: 1,
            defects: vec!["stage-failure (Substantive): review refused".to_owned()],
        };
        LatestEnvelope::V2(Box::new(build_terminal_envelope(
            &identity, stages, &outcome,
        )))
    }

    fn hex_digest(fill: char) -> String {
        format!("sha256:{}", fill.to_string().repeat(64))
    }

    /// MAMBO-3-52: each sealed review round's findings artifact is picked
    /// by content — the JSON object carrying a `findings` array — from the
    /// round's bare digests, in the rejected take's stage order; the prose
    /// `review.v1` markdown is never selected, and non-review stages
    /// contribute nothing.
    #[test]
    fn forwarded_findings_select_each_review_rounds_json_by_content() {
        let (md_1, json_1) = (hex_digest('1'), hex_digest('2'));
        let (md_2, json_2) = (hex_digest('3'), hex_digest('4'));
        let code_out = hex_digest('5');
        let envelope = terminal_envelope(&[
            sealed(
                ExecStage::Code,
                contracts::StageVerdict::Report,
                &[("patch.v1", &code_out)],
            ),
            sealed(
                ExecStage::Review,
                contracts::StageVerdict::Hold,
                &[("review.v1", &md_1), ("review-findings.v1", &json_1)],
            ),
            sealed(
                ExecStage::Fix,
                contracts::StageVerdict::Report,
                &[("patch.v1", &code_out)],
            ),
            sealed(
                ExecStage::Review,
                contracts::StageVerdict::Hold,
                &[("review.v1", &md_2), ("review-findings.v1", &json_2)],
            ),
        ]);
        let rounds = sealed_review_artifact_digests(&envelope);
        assert_eq!(rounds.len(), 2, "one digest list per sealed review round");

        let bytes: std::collections::BTreeMap<String, Vec<u8>> = [
            (md_1, b"## Review\nProse, not JSON.\n".to_vec()),
            (
                json_1.clone(),
                br#"{"verdict": "HOLD", "findings": [{"id": 1}]}"#.to_vec(),
            ),
            (md_2, b"## Review\nSecond round prose.\n".to_vec()),
            (
                json_2.clone(),
                br#"{"verdict": "HOLD", "findings": [{"id": 2}]}"#.to_vec(),
            ),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            select_review_findings(&rounds, &bytes),
            vec![json_1, json_2],
            "findings artifacts, by content, in stage order"
        );
    }

    /// MAMBO-3-52 criterion 4: a rejected take that never sealed a review
    /// stage forwards nothing — and an unclassifiable review round (its
    /// artifacts missing from the store or none parsing as a findings
    /// document) is skipped without failing, while classifiable rounds
    /// still forward.
    #[test]
    fn rearm_without_sealed_review_findings_forwards_nothing() {
        // No review stage sealed at all (died at the code gate).
        let envelope = terminal_envelope(&[sealed(
            ExecStage::Code,
            contracts::StageVerdict::Report,
            &[("patch.v1", &hex_digest('5'))],
        )]);
        assert!(sealed_review_artifact_digests(&envelope).is_empty());
        assert!(
            select_review_findings(&[], &std::collections::BTreeMap::new()).is_empty(),
            "nothing to forward is an empty set, never an error"
        );

        // One round's artifacts are unfetchable, another parses as prose
        // only; the one classifiable round still forwards.
        let good = hex_digest('6');
        let rounds = vec![vec![hex_digest('7')], vec![hex_digest('8'), good.clone()]];
        let bytes: std::collections::BTreeMap<String, Vec<u8>> = [
            (hex_digest('8'), b"not json at all".to_vec()),
            (
                good.clone(),
                br#"{"verdict": "GO", "findings": []}"#.to_vec(),
            ),
        ]
        .into_iter()
        .collect();
        assert_eq!(select_review_findings(&rounds, &bytes), vec![good]);
    }

    /// The findings classifier: a JSON object with a `findings` array and
    /// nothing else-shaped — markdown prose, non-array `findings`, and
    /// top-level arrays all refuse.
    #[test]
    fn review_findings_are_classified_by_shape() {
        assert!(is_review_findings_json(
            br#"{"verdict": "HOLD", "findings": [{"id": 1}]}"#
        ));
        assert!(is_review_findings_json(br#"{"findings": []}"#));
        assert!(!is_review_findings_json(b"## Review\nSolid work.\n"));
        assert!(!is_review_findings_json(br#"{"findings": "none"}"#));
        assert!(!is_review_findings_json(br#"[{"findings": []}]"#));
        assert!(!is_review_findings_json(b""));
    }

    /// Gap #62 invariants 2 and 3: only an escalation with an accountable
    /// REJECT disposition re-arms; an accepted disposition stands forever
    /// and an unresolved escalation demands its disposition first.
    #[test]
    fn rearm_requires_a_rejected_disposition() {
        let (index, member, dead) = rearm_target(&parked(EscalationDisposition::Rejected)).unwrap();
        assert_eq!((index, member.as_str(), dead), (1, "SALSA-X-02", dead_id()));

        let accepted = rearm_target(&parked(EscalationDisposition::Accepted)).unwrap_err();
        assert!(accepted.contains("ACCEPTED"), "{accepted}");
        assert!(accepted.contains("never re-armed"), "{accepted}");

        let unresolved = rearm_target(&parked(EscalationDisposition::Unresolved)).unwrap_err();
        assert!(
            unresolved.contains("no accountable disposition"),
            "{unresolved}"
        );
        assert!(unresolved.contains("escalation resolve"), "{unresolved}");
    }

    /// Gap #62 invariant 1: a plan whose latest execution succeeded is
    /// never re-armed. A successful execution leaves the sequencer at
    /// NextMember, PublicationParked, GateParked, or Complete, and every
    /// one of those refuses the retry verb.
    #[test]
    fn rearm_refuses_when_the_latest_execution_succeeded() {
        let next = rearm_target(&ClosureDecision::NextMember {
            ticket_index: 2,
            member_id: "SALSA-X-03".to_owned(),
        })
        .unwrap_err();
        assert!(next.contains("without --retry"), "{next}");

        let published = rearm_target(&ClosureDecision::PublicationParked {
            ticket_index: 1,
            member_id: "SALSA-X-02".to_owned(),
            execution_request_id: dead_id(),
            result_tree_digest: DIGEST_A.to_owned(),
        })
        .unwrap_err();
        assert!(published.contains("publication parked"), "{published}");

        let complete = rearm_target(&ClosureDecision::Complete).unwrap_err();
        assert!(complete.contains("already complete"), "{complete}");

        let in_doubt = rearm_target(&ClosureDecision::InDoubt {
            ticket_index: 1,
            member_id: "SALSA-X-02".to_owned(),
            execution_request_id: dead_id(),
        })
        .unwrap_err();
        assert!(in_doubt.contains("in doubt"), "{in_doubt}");
    }

    /// Gap #62: pure environment faults keep today's lane — every defect a
    /// Tooling stage failure (either taxonomy casing the engine and its
    /// wiring fallbacks produce) classifies as [`RearmLane::Environment`].
    #[test]
    fn tooling_defects_classify_as_the_environment_lane() {
        let dead = dead_id();
        assert_eq!(
            rearm_defect_class(
                dead,
                &["stage-failure (Tooling): sandbox image missing".to_owned()]
            ),
            Ok(RearmLane::Environment)
        );
        assert_eq!(
            rearm_defect_class(
                dead,
                &[
                    "stage-failure (tooling): docker daemon unreachable".to_owned(),
                    "stage-failure (Tooling): registry timeout".to_owned(),
                ]
            ),
            Ok(RearmLane::Environment)
        );
    }

    /// Gap #77 (AC2, quality half): Substantive and Format stage failures
    /// and the review-hold-exhaustion marker classify as the quality lane,
    /// in any casing; a mixed tooling+quality set is still fully
    /// re-armable and takes the quality lane.
    #[test]
    fn quality_defects_classify_as_the_quality_lane() {
        let dead = dead_id();
        for quality in [
            "stage-failure (Substantive): acceptance criterion unmet".to_owned(),
            "stage-failure (substantive): acceptance criterion unmet".to_owned(),
            "stage-failure (Format): diff did not apply".to_owned(),
            "stage-failure (format): diff did not apply".to_owned(),
            "review-hold-exhaustion: review loops exhausted at attempt 3".to_owned(),
            "test-fail-exhaustion: test failed 2 times; latest report sha256:abc".to_owned(),
        ] {
            assert_eq!(
                rearm_defect_class(dead, std::slice::from_ref(&quality)),
                Ok(RearmLane::Quality),
                "{quality}"
            );
            assert_eq!(
                rearm_defect_class(
                    dead,
                    &[
                        "stage-failure (Tooling): sandbox image missing".to_owned(),
                        quality.clone(),
                    ]
                ),
                Ok(RearmLane::Quality),
                "mixed with {quality}"
            );
        }
    }

    /// Gap #77 (AC2, fail-closed half): everything outside the two lanes
    /// refuses with a distinct, category-naming message — in-doubt
    /// markers, admission refusals, free text, an unrecognized taxonomy
    /// token (the explicit refusing default), and an empty diagnosis. One
    /// such defect poisons an otherwise re-armable set.
    #[test]
    fn non_rearmable_defects_refuse_with_distinct_messages() {
        let dead = dead_id();
        let tooling = "stage-failure (Tooling): sandbox image missing".to_owned();

        for (defect, marker) in [
            (
                "in-doubt-operation: sandbox outcome unknown".to_owned(),
                "in doubt",
            ),
            (
                "admission-refused: approval already consumed".to_owned(),
                "refused at admission",
            ),
            (
                "stage-failure (ModelOutput): plan diverged".to_owned(),
                "unrecognized taxonomy",
            ),
            ("free-text defect".to_owned(), "neither an environment"),
        ] {
            let error = rearm_defect_class(dead, std::slice::from_ref(&defect)).unwrap_err();
            assert!(error.contains(marker), "{marker}: {error}");
            assert!(error.contains("resubmit the ticket"), "{error}");
            let mixed = rearm_defect_class(dead, &[tooling.clone(), defect.clone()]).unwrap_err();
            assert!(mixed.contains(&defect), "{mixed}");
        }

        let empty = rearm_defect_class(dead, &[]).unwrap_err();
        assert!(empty.contains("cannot be established"), "{empty}");
        assert!(empty.contains("resubmit the ticket"), "{empty}");
    }

    /// Gap #77 (AC1): a quality-classified rejection re-arms through the
    /// SAME pure pipeline as the environment lane — eligibility via
    /// [`rearm_target`], the deterministic retry identity, and the
    /// at-most-once lineage guard — and never touches planning: the only
    /// submission URL in this module is the `ExecutionWorkflow` ingress
    /// (see `submit`), so no planning re-run can occur (gap #62
    /// precedent).
    #[test]
    fn quality_rearm_shares_the_environment_rearm_machinery() {
        let (_, _, dead) = rearm_target(&parked(EscalationDisposition::Rejected)).unwrap();
        let lane = rearm_defect_class(
            dead,
            &["stage-failure (Substantive): acceptance criterion unmet".to_owned()],
        )
        .unwrap();
        assert_eq!(lane, RearmLane::Quality);
        let retry_id = retry_execution_request_id(dead);
        assert_ne!(retry_id, dead);
        assert!(ensure_first_rearm(&[dead], dead, retry_id).is_ok());
        let second = ensure_first_rearm(&[dead, retry_id], dead, retry_id).unwrap_err();
        assert!(second.contains("already re-armed"), "{second}");
    }

    /// Gap #62 invariant 4 (first half): the retry request id is a pure
    /// function of the dead execution id with UUIDv7 shape, so concurrent
    /// re-arms converge on one Restate workflow key and admission accepts
    /// the id.
    #[test]
    fn retry_request_id_is_deterministic_and_v7_shaped() {
        let first = retry_execution_request_id(dead_id());
        let second = retry_execution_request_id(dead_id());
        assert_eq!(first, second);
        assert_eq!(first.get_version_num(), 7);
        assert_ne!(first, dead_id());
        let other = retry_execution_request_id(
            Uuid::parse_str("01900000-0000-7000-8000-00000000beef").unwrap(),
        );
        assert_ne!(first, other);
    }

    /// Gap #62 invariant 4 (second half): once the derived retry id is in
    /// the plan's execution lineage, a second re-arm of the same dead
    /// execution refuses instead of double-dispatching.
    #[test]
    fn second_rearm_of_the_same_dead_execution_refuses() {
        let dead = dead_id();
        let retry_id = retry_execution_request_id(dead);
        assert!(ensure_first_rearm(&[dead], dead, retry_id).is_ok());
        let error = ensure_first_rearm(&[dead, retry_id], dead, retry_id).unwrap_err();
        assert!(error.contains("already re-armed"), "{error}");
        assert!(error.contains("at most once"), "{error}");
    }

    /// Gap #93 (classifier honesty): a defect set that is EXCLUSIVELY
    /// budget-class — every recorded taxonomy token is one of the
    /// engine's `Budget*` termination reasons, in any casing — selects
    /// the budget lane. The detection reads the recorded token, never the
    /// defect prose: prose mentioning a budget does not qualify.
    #[test]
    fn exclusively_budget_defects_select_the_budget_lane() {
        let dead = dead_id();
        for budget in [
            "stage-failure (BudgetTurnCap): review exhausted its turn cap",
            "stage-failure (BudgetMidStageRefused): input cost exceeds remaining",
            "stage-failure (BudgetWallTimeCap): wall clock stop",
            "stage-failure (budgetdailyceiling): lowercase wiring fallback",
        ] {
            assert_eq!(
                rearm_defect_class(dead, &[budget.to_owned()]),
                Ok(RearmLane::Budget),
                "{budget}"
            );
        }
        assert_eq!(
            rearm_defect_class(
                dead,
                &[
                    "stage-failure (BudgetTurnCap): turn cap".to_owned(),
                    "stage-failure (BudgetWallTimeCap): wall clock".to_owned(),
                ]
            ),
            Ok(RearmLane::Budget)
        );
        // Prose is not a termination reason: a free-text defect that talks
        // about budgets stays non-re-armable.
        let prose = rearm_defect_class(
            dead,
            &["the run exceeded its budget and should be retried".to_owned()],
        )
        .unwrap_err();
        assert!(prose.contains("resubmit the ticket"), "{prose}");
    }

    /// Gap #93 (mixed-class half): budget + accountable non-budget stays
    /// ineligible with EXACTLY the refusal bytes this set produced before
    /// the budget lane existed — the budget token falls through to the
    /// pre-existing unrecognized-taxonomy default.
    #[test]
    fn mixed_budget_sets_refuse_with_the_preexisting_message() {
        let dead = dead_id();
        let budget = "stage-failure (BudgetTurnCap): review exhausted its turn cap".to_owned();
        for other in [
            "stage-failure (Tooling): sandbox image missing".to_owned(),
            "stage-failure (Substantive): acceptance criterion unmet".to_owned(),
        ] {
            let error = rearm_defect_class(dead, &[other.clone(), budget.clone()]).unwrap_err();
            assert_eq!(
                error,
                format!(
                    "cannot re-arm: execution {dead} defect carries taxonomy BudgetTurnCap, \
                     which is neither environment (Tooling) nor quality (Substantive/Format) \
                     class: {budget}; an unrecognized taxonomy re-arms nothing; resubmit the \
                     ticket instead"
                ),
                "mixed with {other}"
            );
        }
    }

    /// Gap #93 (raise precondition): the verification reads the CURRENT
    /// stage contract file — a ceiling at or below the exhausted figure
    /// refuses naming the stage, the figure, and the file to edit; a
    /// raised ceiling verifies and renders the three raise facts as
    /// free-form evidence measures beside `execution.retry_of`.
    #[test]
    fn budget_raise_is_verified_against_the_current_stage_contract() {
        let dead = dead_id();
        let position = BudgetPosition {
            spend_usd: 19.75,
            old_ceiling_usd: 20.0,
        };
        let root = std::env::temp_dir().join(format!(
            "mambo-budget-rearm-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("contract root");
        let contract = |cost: f64| {
            format!(
                r#"{{"schema_version":"stage-contract.v0",
                     "stage_id":"01900000-0000-7000-8000-000000000008",
                     "request_id":"01900000-0000-7000-8000-000000000000",
                     "name":"review","kind":"probabilistic",
                     "skill_ref":{{"path":".agent/workflows/stage-review.md",
                                   "content_hash":"sha256:{zeros}"}},
                     "model_route":{{"tier":"standard","independence":"none"}},
                     "inputs":[],"expected_outputs":[],
                     "verdict_spec":{{"kind":"pass-fail"}},
                     "budgets":{{"wall_time_seconds":3600,"cost_usd":{cost}}},
                     "retry":{{"class":"transport-only","max_attempts":2,
                               "max_format_repairs":1}},
                     "idempotency_key":"request:review:verdict:v1",
                     "tool_allowlist":[]}}"#,
                zeros = "0".repeat(64),
            )
        };

        // No resolvable contract directory: fail closed, name the knob.
        let unset = verify_budget_raise(dead, "review", position, None).unwrap_err();
        assert!(unset.contains(STAGE_CONTRACT_ROOT_ENV), "{unset}");

        // Ceiling not raised (equal to the exhausted figure): refuse,
        // naming stage, figure, and the file to edit.
        std::fs::write(root.join("review.v0.json"), contract(20.0)).unwrap();
        let refused = verify_budget_raise(dead, "review", position, Some(&root)).unwrap_err();
        assert!(refused.contains("stage review"), "{refused}");
        assert!(refused.contains("$20.00"), "{refused}");
        assert!(
            refused.contains("contracts/stages/review.v0.json"),
            "{refused}"
        );
        assert!(refused.contains("--retry"), "{refused}");

        // Raised ceiling: verified, and the three raise facts render as
        // the exact free-form measures the dispatch binds into evidence.
        std::fs::write(root.join("review.v0.json"), contract(40.0)).unwrap();
        let raise = verify_budget_raise(dead, "review", position, Some(&root)).unwrap();
        assert_eq!(
            raise.measures(),
            vec![
                "execution.budget_rearm.stage=review".to_owned(),
                "execution.budget_rearm.old_ceiling_usd=20.00".to_owned(),
                "execution.budget_rearm.spend_at_death_usd=19.75".to_owned(),
                "execution.budget_rearm.new_ceiling_usd=40.00".to_owned(),
            ]
        );
    }
}
