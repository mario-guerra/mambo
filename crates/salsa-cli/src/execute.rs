//! `salsa execute <planning-request-id>` and `salsa approve gate` —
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
        PLAN_APPROVAL_GATE, PlanClosureContext, approve_plan_inner, assemble_plan_facts,
        current_tier, member_execution_request_id, prepare_member_dispatch,
    },
    consumption::consume_verified,
    execution::{
        ExecutionRequest,
        closure::{self, ClosureDecision, EscalationDisposition},
        resume::REVIEW_HOLD_EXHAUSTION_MARKER,
    },
};
use uuid::Uuid;

use crate::{CommandFailure, DATABASE_URL_ENV, identity_check, parse_request_records};

/// The Restate ingress URL every dispatch submits through.
pub const INGRESS_URL_ENV: &str = "SALSA_RESTATE_INGRESS_URL";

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
                execute_retry_inner(&pool, identity, &ingress_url, request_id, &mut narrate).await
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
                "re-arm parked: tier {} requires an accountable human per {}; run `salsa \
                 approve plan {request_id} --approver <principal>`, then re-run `salsa \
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
        narrate,
    )
    .await
}

/// The CLI tail of `execute` and `execute --retry`: the shared driver
/// prepares the request (exact approval selection, pinned-target
/// validation, dispatch-time visibility), then this submits it to the
/// Restate ingress and narrates each durable identity. `retry_of`
/// threads gap #62 lineage into the request so the execution terminal
/// carries `execution.retry_of=<id>`.
#[allow(clippy::too_many_arguments)]
async fn dispatch_member(
    pool: &sqlx::PgPool,
    ingress_url: &str,
    context: &PlanClosureContext,
    ticket_index: u32,
    member_id: &str,
    execution_request_id: Uuid,
    retry_of: Option<Uuid>,
    narrate: NarrationSink<'_>,
) -> Result<Uuid, CommandFailure> {
    let request =
        prepare_member_dispatch(pool, context, ticket_index, execution_request_id, retry_of)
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
/// impeach the environment (gap #62) or the code take (gap #77) — never
/// the plan: verifies the parked escalation carries an accountable REJECT
/// disposition and only re-armable defects, mints a fresh dispatch
/// approval under the same risk-tiers.v0 rules as initial auto-approval,
/// and dispatches a new execution whose request id is derived
/// deterministically from the dead execution id so a concurrent second
/// re-arm converges on the same Restate workflow key. Both lanes dispatch
/// the identical fresh request: a quality re-arm is a new code take
/// against the same converged plan with a FULL review-hold budget, not a
/// continuation of the dead one.
pub async fn execute_retry_inner(
    pool: &sqlx::PgPool,
    identity: &identity::IdentityPolicy,
    ingress_url: &str,
    request_id: &str,
    narrate: NarrationSink<'_>,
) -> Result<RetryOutcome, CommandFailure> {
    let context = assemble_plan_facts(pool, request_id).await?;
    let decision = closure::derive(&context.facts)
        .map_err(|refusal| CommandFailure::new(format!("invalid lineage: {refusal}")))?;
    let (ticket_index, member_id, dead_execution_id) =
        rearm_target(&decision).map_err(CommandFailure::new)?;

    // Requirement: only environment or quality faults re-arm — tooling
    // failures impeach the environment, quality failures impeach the code
    // take, and neither impeaches the converged plan. Anything else
    // (in-doubt markers, admission refusals, unrecognized taxonomy tokens,
    // or an absent diagnosis) refuses legibly.
    let defects = dead_execution_defects(pool, dead_execution_id).await?;
    let lane = rearm_defect_class(dead_execution_id, &defects).map_err(CommandFailure::new)?;
    narrate(format!(
        "re-arm lane:      {}",
        match lane {
            RearmLane::Environment => "environment (Tooling stage failure)",
            RearmLane::Quality => "quality (fresh code take, full review-hold budget)",
        }
    ));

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
             is dispatching member {member_id} (index {ticket_index}) via `salsa execute` \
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
             accountable disposition; resolve it first with `salsa escalation resolve \
             {execution_request_id} --decision reject ...`"
        )),
        ClosureDecision::NextMember {
            ticket_index,
            member_id,
        } => Err(format!(
            "cannot re-arm: no execution is parked on a rejected escalation; the next action \
             is dispatching member {member_id} (index {ticket_index}) via `salsa execute` \
             (without --retry)"
        )),
        other => Err(format!("cannot re-arm: {}", render_non_eligible(other))),
    }
}

/// The defect strings of the dead execution's terminal escalation. An
/// escalated terminal without a diagnosis refuses: the failure class
/// cannot be established.
async fn dead_execution_defects(
    pool: &sqlx::PgPool,
    dead_execution_id: Uuid,
) -> Result<Vec<String>, CommandFailure> {
    Ok(dead_execution_diagnosis(pool, dead_execution_id)
        .await?
        .map(|(_, defects)| defects)
        .unwrap_or_default())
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
    let terminal = &history
        .first()
        .expect("non-empty history has a first record")
        .envelope;
    Ok(terminal
        .escalation_diagnosis()
        .map(|(gate, _, defects)| (gate.to_owned(), defects.to_vec())))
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
}

/// The three-way, fail-closed defect classification (gap #77). The engine
/// writes stage failures as `stage-failure (<taxonomy>): <detail>` with
/// the runner's taxonomy Debug token; tokens are compared
/// case-insensitively because some wiring fallbacks lowercase them.
/// Exhaustive over one defect set with an explicit refusing default:
/// - `Tooling` → environment lane (exactly as today);
/// - `Substantive`/`Format` and `review-hold-exhaustion:` defects →
///   quality lane;
/// - in-doubt markers, admission refusals, an absent diagnosis, any
///   unrecognized taxonomy token, and free-text defects each refuse with
///   their own message — an unclassifiable defect re-arms nothing.
///
/// A mixed environment+quality set re-arms via the quality lane (every
/// defect is individually re-armable and a fresh take also re-enters the
/// environment); any single non-re-armable defect refuses the whole set.
fn rearm_defect_class(dead_execution_id: Uuid, defects: &[String]) -> Result<RearmLane, String> {
    if defects.is_empty() {
        return Err(format!(
            "cannot re-arm: execution {dead_execution_id} records no escalation defects, so \
             the failure class cannot be established; resubmit the ticket instead"
        ));
    }
    let mut lane = RearmLane::Environment;
    for defect in defects {
        if defect.starts_with(REVIEW_HOLD_EXHAUSTION_MARKER) {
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
             (Tooling) nor a quality (Substantive/Format/review-hold-exhaustion) failure: \
             {defect}; re-arm applies only to environment and quality faults; resubmit the \
             ticket instead"
        ));
    }
    Ok(lane)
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
             {retry_id}; a dead execution is re-armed at most once; inspect it with `salsa \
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
                 wait for the consumption narration (`salsa runs show {}`) before re-running \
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
             no exact-match publication record; run `salsa publish {execution_request_id}`"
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
             {expected_consumer_key}; run `salsa approve gate <planning-request-id> \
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
                "; an environment- or quality-class failure can be re-armed with `salsa \
                 execute <planning-request-id> --retry`"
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
             execution may still be running — wait or inspect `salsa evidence \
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
                     ambiguous — revoke the surplus with `salsa approve revoke`",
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
             `salsa execute`"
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
            (
                "stage-failure (BudgetDailyCeiling): daily ceiling".to_owned(),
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
}
