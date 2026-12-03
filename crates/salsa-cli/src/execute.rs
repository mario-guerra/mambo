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
use gh::persistence::PublicationLedger;
use identity::Action;
use orchestration::{
    consumption::consume_verified,
    execution::{
        ExecutionRequest,
        admission::parse_sole_target,
        closure::{
            self, ClosureDecision, GateReleaseFact, MemberExecution, MemberFacts, MemberOutcome,
            PlanFacts, PublicationFact, parse_execution_consumer_key,
        },
        tickets,
    },
};
use uuid::Uuid;

use crate::{
    CommandFailure, DATABASE_URL_ENV, LatestEnvelope, PLAN_APPROVAL_GATE, identity_check,
    parse_request_records, plan_digest_at_or_before,
};

pub(crate) const INGRESS_URL_ENV: &str = "SALSA_RESTATE_INGRESS_URL";

/// Durable facts assembled for one converged plan, ready for the pure
/// sequencer plus the dispatch-specific identities `execute` needs.
pub(crate) struct PlanClosureContext {
    planning_request_id: Uuid,
    pub(crate) facts: PlanFacts,
    decomposition_digest: String,
    parent_ticket_id: String,
}

pub(crate) fn execute_command(request_id: &str, no_watch: bool) -> ExitCode {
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
        let result = execute_inner(&pool, &ingress_url, request_id).await;
        pool.close().await;
        result
    });
    match result {
        Ok(execution_request_id) => {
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
pub(crate) async fn execute_inner(
    pool: &sqlx::PgPool,
    ingress_url: &str,
    request_id: &str,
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

    // Exactly one reserved dispatch approval matching planning request,
    // dispatch gate, and derived plan digest — never chosen by recency
    // (plan T2 §2). The CLI itself never reserves or consumes.
    let approvals = Approvals::new(pool.clone());
    let rows = approvals
        .for_request(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    let approval_id =
        select_reserved_dispatch_approval(&rows, PLAN_APPROVAL_GATE, &context.facts.plan_digest)?;

    let target_refs = planning_target_refs(pool, &context.planning_request_id).await?;
    parse_sole_target(&target_refs)
        .map_err(|error| CommandFailure::new(format!("invalid pinned targets: {error}")))?;

    let execution_request_id = Uuid::now_v7();
    let request = ExecutionRequest {
        request_id: execution_request_id,
        planning_request_id: context.planning_request_id,
        approval_id: approval_id.clone(),
        asserted_plan_digest: context.facts.plan_digest.clone(),
        decomposition_digest: context.decomposition_digest.clone(),
        ticket_index,
        parent_ticket_id: context.parent_ticket_id.clone(),
        target_refs,
    };
    println!("planning request: {}", context.planning_request_id);
    println!("plan digest:      {}", context.facts.plan_digest);
    println!("member:           {member_id} (index {ticket_index})");
    println!("approval id:      {approval_id}");
    println!("consumer key:     {}", request.consumer_key());
    // Printed before submission: on an uncertain outcome the operator
    // reconciles under this durable identity instead of re-dispatching.
    println!("request id:       {execution_request_id}");

    // SALSA-3-33: dispatch-time runs-index visibility before the ingress
    // call — the run is observable (`dispatched-awaiting-evidence`) from
    // the moment it is submitted, not from its first evidence record.
    // Fail closed: a run that cannot be made visible is not submitted.
    orchestration::execution::dispatch::record_dispatch(
        pool,
        execution_request_id,
        context.planning_request_id,
    )
    .await
    .map_err(|error| CommandFailure::new(format!("dispatch-visibility write failed: {error}")))?;

    submit(ingress_url, &request).await?;
    println!("disposition:      submitted to ExecutionWorkflow ingress");
    Ok(execution_request_id)
}

/// Submits the request to the durable async ingress form. Restate keys the
/// workflow by the request id, so resubmitting the identical body is
/// idempotent; the handler rejects any body/key mismatch (discovery §3).
async fn submit(ingress_url: &str, request: &ExecutionRequest) -> Result<(), CommandFailure> {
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
            disposition_resolved,
        } => format!(
            "escalation parked: member {member_id} (index {ticket_index}, execution \
             {execution_request_id}) escalated at gate {gate} \
             (disposition resolved: {disposition_resolved}); plan execution cannot continue \
             past an escalated member"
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

/// The exact-match dispatch approval selection: `state == reserved`,
/// dispatch gate, derived plan digest. Zero or multiple matches refuse.
fn select_reserved_dispatch_approval(
    rows: &[ApprovalRow],
    gate: &str,
    plan_digest: &str,
) -> Result<String, CommandFailure> {
    let matching: Vec<&ApprovalRow> = rows
        .iter()
        .filter(|row| {
            row.state == ApprovalState::Reserved
                && row.gate == gate
                && row.approved_digest == plan_digest
        })
        .collect();
    match matching.as_slice() {
        [] => Err(CommandFailure::new(format!(
            "no reserved dispatch approval matches gate {gate} and plan digest {plan_digest}; \
             reserve one with `salsa approve plan <planning-request-id> --approver <principal>`"
        ))),
        [row] => Ok(row.approval_id.clone()),
        many => Err(CommandFailure::new(format!(
            "{} reserved dispatch approvals match gate {gate} and plan digest {plan_digest}; \
             ambiguous — revoke the surplus with `salsa approve revoke` before dispatching",
            many.len()
        ))),
    }
}

/// The pinned `repo@sha` targets resolved at first admission — the durable
/// target authority for any dispatch of the same request
/// (`intake_records.target_refs`).
async fn planning_target_refs(
    pool: &sqlx::PgPool,
    planning_request_id: &Uuid,
) -> Result<Vec<String>, CommandFailure> {
    let row: Option<(String,)> =
        sqlx::query_as("SELECT target_refs::text FROM intake_records WHERE request_id = $1::uuid")
            .bind(planning_request_id.to_string())
            .fetch_optional(pool)
            .await
            .map_err(|error| CommandFailure::new(format!("intake record read failed: {error}")))?;
    let Some((json_text,)) = row else {
        return Err(CommandFailure::not_found(format!(
            "planning request {planning_request_id} has no intake record; its pinned targets \
             cannot be derived"
        )));
    };
    decode_target_refs(&json_text).map_err(CommandFailure::new)
}

/// Decodes the `target_refs` JSONB column: a JSON array of strings.
fn decode_target_refs(json_text: &str) -> Result<Vec<String>, String> {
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

/// Assembles every durable fact the sequencer needs for one plan: the
/// converged planning terminal, verified decomposition, parsed members and
/// gates, execution lineage from consumption narrations, execution
/// terminals, publication records, and gate-GO releases.
pub(crate) async fn assemble_plan_facts(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<PlanClosureContext, CommandFailure> {
    let planning_request_id = Uuid::parse_str(request_id)
        .map_err(|_| CommandFailure::new(format!("invalid request UUID: {request_id}")))?;
    let evidence = EvidenceStore::new(pool.clone());
    let records = evidence
        .get_by_request_id(request_id)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Err(CommandFailure::not_found(format!(
            "evidence request id not found: {request_id}"
        )));
    }
    let history = parse_request_records(&records).map_err(CommandFailure::new)?;
    // The planning terminal is the first record (`append_idempotent`
    // invariant); narrations and grants follow with empty stage lists, so
    // the backward digest scan over the whole history locates the same
    // plan-producing stage the approval bound.
    let plan_digest =
        plan_digest_at_or_before(&history, history.len() - 1).map_err(CommandFailure::new)?;
    let terminal = &history
        .first()
        .expect("non-empty history has a first record")
        .envelope;
    let decomposition_digest = tickets_stage_digest(terminal).map_err(CommandFailure::new)?;

    let artifacts = ArtifactStore::new(pool.clone());
    let decomposition = artifacts
        .get(&decomposition_digest)
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?
        .ok_or_else(|| {
            CommandFailure::new(format!(
                "decomposition artifact {decomposition_digest} is not in the artifact store"
            ))
        })?;
    let parent_ticket_id = tickets::preamble_parent_id(&decomposition.content)
        .map_err(|error| CommandFailure::new(format!("invalid decomposition: {error}")))?;
    let ticket_members = tickets::members(&parent_ticket_id, &decomposition.content)
        .map_err(|error| CommandFailure::new(format!("invalid decomposition: {error}")))?;
    let mut members = Vec::with_capacity(ticket_members.len());
    for member in &ticket_members {
        let gate = tickets::member_gate(&member.bytes).map_err(|error| {
            CommandFailure::new(format!(
                "invalid gate declaration in member {}: {error}",
                member.id
            ))
        })?;
        members.push(MemberFacts {
            ticket_index: u32::try_from(member.index)
                .map_err(|_| CommandFailure::new("member index exceeds u32".to_owned()))?,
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

    let ledger = PublicationLedger::new(pool.clone());
    let mut publications = Vec::new();
    for execution in &mut executions {
        execution.outcome = execution_outcome(&evidence, execution.request_id).await?;
        if let Some(record) = ledger
            .get(execution.request_id)
            .await
            .map_err(|error| CommandFailure::new(error.to_string()))?
        {
            publications.push(PublicationFact {
                request_id: record.request_id,
                result_tree_digest: record.result_tree_digest,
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

/// The durable terminal outcome of one dispatched execution: `None` while
/// no evidence exists yet (in-doubt), `Converged` with the exact accepted
/// result-tree digest, or `Escalated` with its gate. Any other terminal
/// (killed, rejected) fails closed as an explicit refusal.
async fn execution_outcome(
    evidence: &EvidenceStore,
    execution_request_id: Uuid,
) -> Result<Option<MemberOutcome>, CommandFailure> {
    let records = evidence
        .get_by_request_id(&execution_request_id.to_string())
        .await
        .map_err(|error| CommandFailure::new(error.to_string()))?;
    if records.is_empty() {
        return Ok(None);
    }
    let history = parse_request_records(&records).map_err(|error| {
        CommandFailure::new(format!("execution {execution_request_id}: {error}"))
    })?;
    let terminal = &history
        .first()
        .expect("non-empty history has a first record")
        .envelope;
    match terminal.outcome_status() {
        contracts::OutcomeStatus::Accepted => {
            let digest = result_tree_measure(outcome_measures(terminal)).ok_or_else(|| {
                CommandFailure::new(format!(
                    "execution {execution_request_id} is accepted but its terminal carries no \
                     result-tree.v1 measure"
                ))
            })?;
            Ok(Some(MemberOutcome::Converged {
                result_tree_digest: digest,
            }))
        }
        contracts::OutcomeStatus::Escalated => {
            let gate = terminal
                .escalation_diagnosis()
                .map_or_else(|| "(unrecorded)".to_owned(), |(gate, _, _)| gate.to_owned());
            // A later accepted disposition-resolution record marks the
            // escalation operator-resolved; it still parks the plan.
            let disposition_resolved = history.iter().any(|record| {
                record.envelope.disposition().is_some()
                    && record.envelope.outcome_status() == contracts::OutcomeStatus::Accepted
            });
            Ok(Some(MemberOutcome::Escalated {
                gate,
                disposition_resolved,
            }))
        }
        other => Err(CommandFailure::new(format!(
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
fn consumption_entries(envelope: &LatestEnvelope) -> &[contracts::EvidenceConsumptionV2] {
    match envelope {
        LatestEnvelope::V0(_) | LatestEnvelope::V1(_) => &[],
        LatestEnvelope::V2(envelope) => envelope.consumptions.as_deref().unwrap_or_default(),
    }
}

/// The outcome measures of a terminal envelope, any version.
fn outcome_measures(envelope: &LatestEnvelope) -> &[String] {
    match envelope {
        LatestEnvelope::V0(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
        LatestEnvelope::V1(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
        LatestEnvelope::V2(envelope) => envelope.outcome.measures.as_deref().unwrap_or_default(),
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
}
