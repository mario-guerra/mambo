//! The Postgres state machine + resume loop (ADR-0014 §S2).
//!
//! This module replaces the Restate driver: durable run state lives in the
//! `run_state` projection (the evidence chain remains the system of
//! record), and a single resume loop scans for in-flight runs at startup
//! and on a poll interval, re-entering the next step by calling the SAME
//! stage-machine logic the Restate handlers called.
//!
//! Crash-safety discipline (N1): every durable effect behind a drive —
//! approval consumption, operation rows, claims, planning-operation
//! completion reuse (B1), terminal evidence appends — is idempotent under
//! the durable request identity, and the run-state row is advanced
//! strictly AFTER those writes. A crash at any point leaves the row
//! `in_flight`; the next pass re-derives from durable records and
//! converges on byte-identical evidence, re-buying at most one stage.
//!
//! Exactly-once starts: rows are enqueued `ON CONFLICT DO NOTHING` under
//! the same run keys the Restate deployment used as workflow keys, in the
//! same transaction as (intake) or derived deterministically from (the
//! dispatch driver) the durable records that authorize them.

use crate::{
    DurablePlanRequest, DurableProgramRequest, ProgramDispatchWorkflowRequest, autonomy,
    decomposition::{DecompositionMachine, validate_terminal_decomposition_envelope_for_mode},
    execution, plan_resume,
    program::{ProgramMachine, validate_terminal_program_envelope},
    program_dispatch,
    workflow::{PlanningMachine, TrustedRuntimeConfig, validate_terminal_envelope},
};
use artifact_store::ArtifactStore;
use evidence::{EvidenceStore, telemetry::Telemetry};
use run_state::{RunRow, RunStateStore, RunStatus, WorkflowKind};
use std::{sync::Arc, time::Duration};

/// Default poll interval between scans (ADR-0014 §S2: ~5-15 s).
pub const DEFAULT_POLL_SECONDS: u64 = 10;
/// Default failed-derivation budget before a run parks for an operator.
pub const DEFAULT_PARK_AFTER_ATTEMPTS: i32 = 20;
/// Rows considered per pass; the workload is human-paced, the loop is one
/// sequential worker, and a short pass keeps row claims fresh.
const SCAN_LIMIT: i64 = 32;

/// Everything one drive needs: the trusted runtime, the process-wide
/// artifact store (one pool, like the Restate endpoint held), and the
/// optional telemetry handle.
#[derive(Clone)]
pub struct EngineEnv {
    pub runtime: TrustedRuntimeConfig,
    pub store: ArtifactStore,
    pub telemetry: Arc<Option<Telemetry>>,
}

/// The outcome of one derivation step over one run row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriveOutcome {
    /// The run finished (or reached a human decision); the row leaves the
    /// in-flight scan with this status and step summary.
    Done { status: RunStatus, step: String },
    /// The run took a non-terminal step (the dispatch driver awaiting a
    /// member); the row stays in flight and the loop re-enters next pass.
    InProgress { step: String },
    /// The derivation failed; the row stays in flight (bounded by the
    /// park-after attempt budget) and the next pass retries — safe because
    /// every durable effect is idempotent, cheap because completions are
    /// reused.
    Retry { error: String },
}

impl DriveOutcome {
    fn terminal(step: impl Into<String>) -> Self {
        Self::Done {
            status: RunStatus::Terminal,
            step: step.into(),
        }
    }

    fn awaiting_human(step: impl Into<String>) -> Self {
        Self::Done {
            status: RunStatus::AwaitingHuman,
            step: step.into(),
        }
    }

    fn retry(error: impl Into<String>) -> Self {
        Self::Retry {
            error: error.into(),
        }
    }
}

/// Appends validated terminal evidence through the factory writer
/// environment — the plain-function form of the retired
/// `EvidenceAppendService` handlers, preserving their idempotency modes
/// and the `MAMBO_EVIDENCE_COMMIT_FAILPOINT` fault-injection hook.
async fn append_evidence(bytes: &[u8], latest: bool) -> Result<(i64, String), String> {
    let url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let pool = sqlx::PgPool::connect(&url)
        .await
        .map_err(|error| format!("evidence database connect failed: {error}"))?;
    let store = EvidenceStore::new(pool.clone());
    let result = if latest {
        store.append_latest_idempotent(bytes).await
    } else {
        store.append_idempotent(bytes).await
    }
    .map_err(|error| error.to_string());
    pool.close().await;
    let (seq, hash) = result?;
    if !latest && let Ok(path) = std::env::var("MAMBO_EVIDENCE_COMMIT_FAILPOINT") {
        std::fs::write(path, b"committed").map_err(|error| error.to_string())?;
        tokio::time::sleep(Duration::from_secs(8)).await;
    }
    Ok((seq, hash))
}

/// MAMBO-5-03 (gap #75): the plan-convergence autonomy hook, shared by the
/// plan and plan-resume drives. A pending terminal gets the risk-tiers.v0
/// plan-approval decision applied server-side; an auto-approved dispatch is
/// enqueued as an execution run under its deterministic request id (the
/// exactly-once key), a T3 or already-advanced plan parks awaiting the
/// human whose verdict path enqueues the follow-up.
async fn drive_plan_convergence(
    env: &EngineEnv,
    run_state: &RunStateStore,
    envelope: &contracts::EvidenceEnvelope,
) -> Result<DriveOutcome, String> {
    if envelope.outcome.status != contracts::OutcomeStatus::Pending {
        return Ok(DriveOutcome::terminal(format!(
            "plan-{}",
            envelope.outcome.status.as_str()
        )));
    }
    let planning_id = envelope.request_id.to_string();
    let dispatch =
        autonomy::drive_pending_terminal(&env.runtime.repository_root, &planning_id).await?;
    match dispatch {
        Some(request) => {
            let key = request.request_id.to_string();
            let payload = serde_json::to_value(&request)
                .map_err(|error| format!("execution request is not serializable: {error}"))?;
            run_state
                .enqueue(&key, WorkflowKind::Execution, &payload)
                .await
                .map_err(|error| error.to_string())?;
            Ok(DriveOutcome::terminal(format!(
                "execution-dispatched:{key}"
            )))
        }
        None => Ok(DriveOutcome::awaiting_human("plan-pending")),
    }
}

/// Drives one plan run to its terminal — the `PlanWorkflow` handler body
/// with the journal removed: the machine re-derives every step and B1
/// completion reuse replays already-paid stages instead of re-buying them.
async fn drive_plan(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: DurablePlanRequest = serde_json::from_value(payload)
        .map_err(|error| format!("plan payload did not deserialize: {error}"))?;
    let mut machine = if let Some(basis) = request.revision.clone() {
        let facts =
            plan_resume::plan_revision_facts_from_env(request.request, &basis, &env.runtime)
                .await?;
        PlanningMachine::resume(facts.request, &env.runtime, facts.seed)
            .map_err(|error| error.to_string())?
    } else {
        PlanningMachine::new(request.request, &env.runtime).map_err(|error| error.to_string())?
    };
    while let Some(stage_request) = machine.stage_request() {
        let response = crate::execute_landed_stage(stage_request, env.store.clone()).await;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_envelope(&envelope).map_err(|error| error.to_string())?;
    append_evidence(&bytes, false).await?;
    drive_plan_convergence(env, run_state, &envelope).await
}

/// Drives one plan-resume run (gap #74) — the `PlanResumeWorkflow` body:
/// facts re-assemble deterministically from durable evidence and CAS
/// content, the resumed machine drives the standard stages, and the
/// terminal appends under latest-record idempotency.
async fn drive_plan_resume(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: plan_resume::PlanResumeRequest = serde_json::from_value(payload)
        .map_err(|error| format!("plan-resume payload did not deserialize: {error}"))?;
    let facts = plan_resume::plan_resume_facts_from_env(&request, &env.runtime).await?;
    let mut machine = PlanningMachine::resume(facts.request, &env.runtime, facts.seed)
        .map_err(|error| error.to_string())?;
    while let Some(stage_request) = machine.stage_request() {
        let response = crate::execute_landed_stage(stage_request, env.store.clone()).await;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_envelope(&envelope).map_err(|error| error.to_string())?;
    append_evidence(&bytes, true).await?;
    drive_plan_convergence(env, run_state, &envelope).await
}

/// Drives one program (PRD) run — the `ProgramWorkflow` body.
async fn drive_program(
    env: &EngineEnv,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: DurableProgramRequest = serde_json::from_value(payload)
        .map_err(|error| format!("program payload did not deserialize: {error}"))?;
    let mut machine =
        ProgramMachine::new(request.request, &env.runtime).map_err(|error| error.to_string())?;
    while let Some(stage_request) = machine.stage_request() {
        let response = crate::execute_landed_program_stage(stage_request, env.store.clone()).await;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_program_envelope(&envelope).map_err(|error| error.to_string())?;
    append_evidence(&bytes, true).await?;
    Ok(DriveOutcome::terminal(format!(
        "program-{}",
        envelope.outcome.status.as_str()
    )))
}

/// Drives one decomposition run — the `ProgramDecompositionWorkflow` body.
async fn drive_program_decomposition(
    env: &EngineEnv,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: crate::DurableDecompositionRequest = serde_json::from_value(payload)
        .map_err(|error| format!("decomposition payload did not deserialize: {error}"))?;
    let mode = request.request.mode;
    let mut machine = DecompositionMachine::new(request.request, &env.runtime)
        .map_err(|error| error.to_string())?;
    while let Some(stage_request) = machine.stage_request() {
        let response =
            crate::execute_landed_decomposition_stage(stage_request, env.store.clone()).await?;
        machine
            .apply_response(response)
            .map_err(|error| error.to_string())?;
    }
    let envelope = machine.finish().map_err(|error| error.to_string())?;
    let bytes = validate_terminal_decomposition_envelope_for_mode(&envelope, mode)
        .map_err(|error| error.to_string())?;
    append_evidence(&bytes, true).await?;
    Ok(DriveOutcome::terminal(format!(
        "decomposition-{}",
        envelope.outcome.status.as_str()
    )))
}

/// Drives one execution run — the `ExecutionWorkflow` body. Safe to
/// replay: approval consumption, operation rows, claims, and the terminal
/// append are all idempotent under the durable request identity.
async fn drive_execution_run(
    env: &EngineEnv,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: execution::ExecutionRequest = serde_json::from_value(payload)
        .map_err(|error| format!("execution payload did not deserialize: {error}"))?;
    let response =
        execution::wiring::drive_execution(&request, env.telemetry.as_ref().as_ref()).await?;
    Ok(execution_outcome(&response))
}

/// Drives one execution-resume run — the `ExecutionResumeWorkflow` body,
/// selecting the same three resume flavors by the same request flags.
async fn drive_execution_resume_run(
    env: &EngineEnv,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: execution::resume::ExecutionResumeRequest = serde_json::from_value(payload)
        .map_err(|error| format!("execution-resume payload did not deserialize: {error}"))?;
    let telemetry = env.telemetry.as_ref().as_ref();
    let response = if request.granted_review_budget {
        execution::wiring::drive_review_budget_resume(&request, telemetry).await?
    } else if request.granted_review_loops.is_some() {
        execution::wiring::drive_fix_resume(&request, telemetry).await?
    } else {
        execution::wiring::drive_test_resume(&request, telemetry).await?
    };
    Ok(execution_outcome(&response))
}

/// An escalated execution parks awaiting the human verdict whose accept
/// enqueues the resume run; everything else is terminal.
fn execution_outcome(response: &execution::wiring::ExecutionDispatchResponse) -> DriveOutcome {
    let step = format!("execution-{}", response.status);
    if response.status == "escalated" {
        DriveOutcome::awaiting_human(step)
    } else {
        DriveOutcome::terminal(step)
    }
}

/// Takes ONE dispatch derivation step — the `ProgramDispatchWorkflow` body
/// with the journal and the in-handler sleep removed: the resume loop's
/// poll interval is the re-derivation cadence, and every step is a fresh
/// derivation from durable evidence (the driver keeps no queue of its
/// own). Member submissions enqueue under their deterministic request ids,
/// so a repeated derivation attaches instead of double-dispatching.
async fn drive_program_dispatch(
    env: &EngineEnv,
    run_state: &RunStateStore,
    payload: serde_json::Value,
) -> Result<DriveOutcome, String> {
    let request: ProgramDispatchWorkflowRequest = serde_json::from_value(payload)
        .map_err(|error| format!("program-dispatch payload did not deserialize: {error}"))?;
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let step = program_dispatch::driver::dispatch_once(
        &writer_url,
        &env.runtime.artifact_database_url,
        request.program_id,
        Some(&env.runtime.repository_root),
        env.runtime.local_publish_repository.as_deref(),
    )
    .await?;
    if let Some(submission) = step.submission {
        let key = submission.request.request.id.to_string();
        let payload = serde_json::to_value(&submission)
            .map_err(|error| format!("plan submission is not serializable: {error}"))?;
        run_state
            .enqueue(&key, WorkflowKind::Plan, &payload)
            .await
            .map_err(|error| error.to_string())?;
    }
    if let Some(request) = step.execution_submission {
        let key = request.request_id.to_string();
        let payload = serde_json::to_value(&request)
            .map_err(|error| format!("execution submission is not serializable: {error}"))?;
        run_state
            .enqueue(&key, WorkflowKind::Execution, &payload)
            .await
            .map_err(|error| error.to_string())?;
    }
    if step.state.is_terminal() {
        Ok(DriveOutcome::terminal(format!(
            "dispatch-{}",
            step.state.as_str()
        )))
    } else {
        Ok(DriveOutcome::InProgress {
            step: format!("dispatch-{}", step.state.as_str()),
        })
    }
}

/// One derivation step over one run row, routed by workflow kind. Every
/// error is a retry: effects are idempotent (re-entry is safe), and the
/// attempt budget parks persistent failures for an operator.
pub async fn drive(env: &EngineEnv, run_state: &RunStateStore, row: &RunRow) -> DriveOutcome {
    let payload = row.payload.clone();
    let result = match row.workflow {
        WorkflowKind::Plan => drive_plan(env, run_state, payload).await,
        WorkflowKind::PlanResume => drive_plan_resume(env, run_state, payload).await,
        WorkflowKind::Program => drive_program(env, payload).await,
        WorkflowKind::ProgramDecomposition => drive_program_decomposition(env, payload).await,
        WorkflowKind::ProgramDispatch => drive_program_dispatch(env, run_state, payload).await,
        WorkflowKind::Execution => drive_execution_run(env, payload).await,
        WorkflowKind::ExecutionResume => drive_execution_resume_run(env, payload).await,
    };
    match result {
        Ok(outcome) => outcome,
        Err(error) => DriveOutcome::retry(error),
    }
}

/// Applies a drive outcome to the run row — strictly AFTER the durable
/// writes the drive performed (the crash-safety ordering: a crash before
/// this update leaves the row in flight and the next pass re-enters).
async fn apply_outcome(
    run_state: &RunStateStore,
    row: &RunRow,
    outcome: DriveOutcome,
    park_after: i32,
) -> Result<(), String> {
    match outcome {
        DriveOutcome::Done { status, step } => run_state
            .complete(&row.run_key, status, &step)
            .await
            .map_err(|error| error.to_string()),
        DriveOutcome::InProgress { step } => run_state
            .progress(&row.run_key, &step)
            .await
            .map_err(|error| error.to_string()),
        DriveOutcome::Retry { error } => {
            eprintln!(
                "engine: run {} ({}) derivation failed (attempt {}): {error}",
                row.run_key,
                row.workflow.as_str(),
                row.attempts + 1
            );
            run_state
                .record_failure(&row.run_key, &error, park_after)
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        }
    }
}

/// One pass of the resume loop over an injected driver — the testable
/// core (N1 fault injection drives this with scripted derivations): scan
/// the in-flight rows, take one derivation step each, and advance each row
/// only after its drive completed. Returns how many rows were driven.
///
/// A shutdown request (gap #108) is honored strictly BETWEEN rows: the
/// row being driven always finishes its drive AND its row update before
/// the request is observed, so a graceful stop can never orphan completed
/// stage work behind a stale `dispatched` operation or in-flight row.
/// Rows not yet started are left untouched for the next boot's startup
/// pass.
///
/// # Errors
///
/// The in-flight scan or a row update failing (drive failures are
/// recorded on the row, never returned).
pub async fn run_once_guarded_with<F, Fut>(
    run_state: &RunStateStore,
    park_after: i32,
    shutdown: &tokio::sync::watch::Receiver<bool>,
    driver: F,
) -> Result<usize, String>
where
    F: Fn(RunRow) -> Fut,
    Fut: Future<Output = DriveOutcome>,
{
    let rows = run_state
        .in_flight(SCAN_LIMIT)
        .await
        .map_err(|error| error.to_string())?;
    let mut driven = 0;
    for row in rows {
        if *shutdown.borrow() {
            break;
        }
        let outcome = driver(row.clone()).await;
        apply_outcome(run_state, &row, outcome, park_after).await?;
        driven += 1;
    }
    Ok(driven)
}

/// [`run_once_guarded_with`] without a shutdown request: every scanned
/// row is driven.
///
/// # Errors
///
/// The in-flight scan or a row update failing (drive failures are
/// recorded on the row, never returned).
pub async fn run_once_with<F, Fut>(
    run_state: &RunStateStore,
    park_after: i32,
    driver: F,
) -> Result<usize, String>
where
    F: Fn(RunRow) -> Fut,
    Fut: Future<Output = DriveOutcome>,
{
    let (_tx, rx) = tokio::sync::watch::channel(false);
    run_once_guarded_with(run_state, park_after, &rx, driver).await
}

/// One production pass: every in-flight run takes one derivation step
/// against the real collaborators.
///
/// # Errors
///
/// The in-flight scan or a row update failing.
pub async fn run_once(
    env: &EngineEnv,
    run_state: &RunStateStore,
    park_after: i32,
) -> Result<usize, String> {
    run_once_with(run_state, park_after, |row| async move {
        drive(env, run_state, &row).await
    })
    .await
}

/// Default and hard-capped worker concurrency for [`run_loop`]. Mirrors
/// `program_dispatch`'s `MAMBO_PROGRAM_MAX_CONCURRENCY` knob so enqueued
/// parallel DAG lanes actually execute concurrently rather than serially.
const DEFAULT_ENGINE_MAX_CONCURRENCY: usize = 2;
const HARD_CAP_ENGINE_MAX_CONCURRENCY: usize = 4;

fn engine_max_concurrency() -> usize {
    std::env::var("MAMBO_PROGRAM_MAX_CONCURRENCY")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .map(|n| n.clamp(1, HARD_CAP_ENGINE_MAX_CONCURRENCY))
        .unwrap_or(DEFAULT_ENGINE_MAX_CONCURRENCY)
}

/// Bounded-concurrency worker loop driving up to `max_concurrency` distinct
/// in-flight `run_state` rows concurrently via a `tokio::task::JoinSet`.
///
/// SIGTERM/SIGINT (via `shutdown`) stops spawning new rows, drains every
/// currently running task and persists its outcome, then returns cleanly.
pub async fn run_loop_concurrent_with<F, Fut>(
    run_state: &RunStateStore,
    poll_interval: Duration,
    park_after: i32,
    max_concurrency: usize,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    driver: F,
) where
    F: Fn(RunRow) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = DriveOutcome> + Send + 'static,
{
    let max_concurrency = max_concurrency.max(1);
    let driver = Arc::new(driver);
    let mut join_set: tokio::task::JoinSet<(RunRow, DriveOutcome)> = tokio::task::JoinSet::new();
    let mut active_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    loop {
        while let Some(joined) = join_set.try_join_next() {
            match joined {
                Ok((row, outcome)) => {
                    active_keys.remove(&row.run_key);
                    if let Err(error) = apply_outcome(run_state, &row, outcome, park_after).await {
                        eprintln!("engine: apply_outcome failed for {}: {error}", row.run_key);
                    }
                }
                Err(error) => eprintln!("engine: worker task panicked: {error}"),
            }
        }

        if *shutdown.borrow() {
            while let Some(joined) = join_set.join_next().await {
                match joined {
                    Ok((row, outcome)) => {
                        active_keys.remove(&row.run_key);
                        if let Err(error) =
                            apply_outcome(run_state, &row, outcome, park_after).await
                        {
                            eprintln!("engine: apply_outcome failed for {}: {error}", row.run_key);
                        }
                    }
                    Err(error) => eprintln!("engine: worker task panicked: {error}"),
                }
            }
            println!("engine: graceful stop — remaining rows resume on next boot");
            return;
        }

        if active_keys.len() < max_concurrency {
            match run_state.in_flight(SCAN_LIMIT).await {
                Ok(rows) => {
                    let mut spawned = 0usize;
                    for row in rows {
                        if active_keys.len() >= max_concurrency || *shutdown.borrow() {
                            break;
                        }
                        if !active_keys.insert(row.run_key.clone()) {
                            continue;
                        }
                        let driver = Arc::clone(&driver);
                        join_set.spawn(async move {
                            let outcome = driver(row.clone()).await;
                            (row, outcome)
                        });
                        spawned += 1;
                    }
                    if spawned > 0 {
                        println!(
                            "engine: spawned {spawned} in-flight run(s) ({}/{max_concurrency} active)",
                            active_keys.len()
                        );
                    }
                }
                Err(error) => eprintln!("engine: in-flight scan failed: {error}"),
            }
        }

        if join_set.is_empty() {
            tokio::select! {
                () = tokio::time::sleep(poll_interval) => {}
                _ = shutdown.changed() => {}
            }
        } else {
            tokio::select! {
                Some(joined) = join_set.join_next() => {
                    match joined {
                        Ok((row, outcome)) => {
                            active_keys.remove(&row.run_key);
                            if let Err(error) = apply_outcome(run_state, &row, outcome, park_after).await {
                                eprintln!("engine: apply_outcome failed for {}: {error}", row.run_key);
                            }
                        }
                        Err(error) => eprintln!("engine: worker task panicked: {error}"),
                    }
                }
                () = tokio::time::sleep(poll_interval) => {}
                _ = shutdown.changed() => {}
            }
        }
    }
}

/// The resume loop: an immediate startup pass (N1 — in-flight work found
/// on boot is re-entered without waiting), then continuous bounded-concurrent
/// execution (up to `MAMBO_PROGRAM_MAX_CONCURRENCY`, default 2, cap 4).
///
/// SIGTERM/SIGINT request a graceful stop (gap #108): every row currently
/// being driven finishes its drive and its row update, remaining rows are
/// left for the next boot, and the loop exits cleanly.
pub async fn run_loop(
    env: &EngineEnv,
    run_state: &RunStateStore,
    poll_interval: Duration,
    park_after: i32,
) {
    let (shutdown_tx, shutdown) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut sigterm), Ok(mut sigint)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) else {
            eprintln!("engine: signal handler setup failed; graceful stop unavailable");
            return;
        };
        tokio::select! {
            _ = sigterm.recv() => {}
            _ = sigint.recv() => {}
        }
        println!("engine: shutdown requested — finishing active row(s), then stopping");
        let _ = shutdown_tx.send(true);
    });
    let max_concurrency = engine_max_concurrency();
    println!("engine: worker concurrency set to {max_concurrency}");
    let env_owned = env.clone();
    let run_state_owned = run_state.clone();
    run_loop_concurrent_with(
        run_state,
        poll_interval,
        park_after,
        max_concurrency,
        shutdown,
        move |row| {
            let env = env_owned.clone();
            let run_state = run_state_owned.clone();
            async move { drive(&env, &run_state, &row).await }
        },
    )
    .await;
}

/// Boots the resume loop from the environment: trusted runtime config,
/// one artifact pool, the run-state store over the factory writer
/// database, optional telemetry, and the single-engine advisory lock held
/// on a dedicated connection for the process lifetime.
///
/// # Errors
///
/// Missing configuration, unreachable databases, or another engine
/// already holding the lock.
pub async fn run_from_env() -> Result<(), String> {
    let runtime = TrustedRuntimeConfig::from_env().map_err(|error| error.to_string())?;
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .map_err(|_| "FACTORY_WRITER_DATABASE_URL is not set".to_owned())?;
    let telemetry = Arc::new(crate::telemetry_from_env()?);
    // One engine per factory: the advisory lock lives on this dedicated
    // connection; losing the connection releases the lock.
    use sqlx::Connection as _;
    let mut lock_connection = sqlx::PgConnection::connect(&writer_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    if !run_state::try_engine_lock(&mut lock_connection)
        .await
        .map_err(|error| error.to_string())?
    {
        return Err("another resume loop already holds the engine lock".to_owned());
    }
    let pool = sqlx::PgPool::connect(&writer_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    let artifact_pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let env = EngineEnv {
        runtime,
        store: ArtifactStore::new(artifact_pool),
        telemetry,
    };
    let run_state = RunStateStore::Postgres(pool);
    let poll_interval = Duration::from_secs(
        std::env::var("MAMBO_ENGINE_POLL_SECONDS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(DEFAULT_POLL_SECONDS),
    );
    let park_after = std::env::var("MAMBO_ENGINE_MAX_ATTEMPTS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(DEFAULT_PARK_AFTER_ATTEMPTS);
    println!(
        "engine: resume loop up (poll {}s, park after {} attempts)",
        poll_interval.as_secs(),
        park_after
    );
    run_loop(&env, &run_state, poll_interval, park_after).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use run_state::MemoryRuns;
    use serde_json::json;
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    fn memory() -> RunStateStore {
        RunStateStore::Memory(MemoryRuns::default())
    }

    /// A deterministic two-step workflow fixture with B1-style completion
    /// reuse: each step's durable side effect is recorded exactly once
    /// under its completion key; a re-entered step recalls the recorded
    /// completion instead of re-executing — the planning_ops
    /// `CompletionKey` discipline in miniature.
    #[derive(Clone, Default)]
    struct DurableLedger {
        /// Completion store: (run_key, step) → recorded completion.
        completions: Arc<Mutex<BTreeMap<(String, String), String>>>,
        /// Every PAID side effect, in order (what must never duplicate).
        side_effects: Arc<Mutex<Vec<String>>>,
    }

    impl DurableLedger {
        /// Executes one step idempotently: a recorded completion replays
        /// free; a fresh step pays its side effect and records it.
        fn step(&self, run_key: &str, step: &str) -> String {
            let key = (run_key.to_owned(), step.to_owned());
            let mut completions = self.completions.lock().unwrap();
            if let Some(recorded) = completions.get(&key) {
                return recorded.clone();
            }
            let effect = format!("{run_key}:{step}");
            self.side_effects.lock().unwrap().push(effect.clone());
            completions.insert(key, effect.clone());
            effect
        }

        fn side_effects(&self) -> Vec<String> {
            self.side_effects.lock().unwrap().clone()
        }
    }

    /// The scripted drive: stage then terminal-append, both through the
    /// idempotent ledger — the same derive-from-durable-records shape the
    /// production drives have.
    fn scripted_drive(ledger: &DurableLedger, row: &RunRow) -> DriveOutcome {
        ledger.step(&row.run_key, "stage:product");
        let terminal = ledger.step(&row.run_key, "terminal-append");
        DriveOutcome::terminal(format!("accepted:{terminal}"))
    }

    /// N1 fault injection (ADR-0014 §S2 cutover criterion): a crash
    /// mid-run — AFTER the durable stage and terminal writes, BEFORE the
    /// run-state row advanced — leaves an in-flight row with persisted
    /// durable records. The restarted loop's single pass re-enters the
    /// run, completion reuse replays the already-paid steps without
    /// duplicating any side effect, and the row converges to terminal.
    #[tokio::test]
    async fn crash_mid_run_reenters_and_converges_without_duplicate_side_effects() {
        let run_state = memory();
        let ledger = DurableLedger::default();
        run_state
            .enqueue(
                "01900000-plan",
                WorkflowKind::Plan,
                &json!({"fixture": true}),
            )
            .await
            .unwrap();

        // First attempt: the drive performs its durable writes, then the
        // process crashes before the row update (we simulate the crash by
        // never applying an outcome — exactly the state a kill -9 leaves).
        let row = run_state.in_flight(10).await.unwrap().remove(0);
        let crashed = scripted_drive(&ledger, &row);
        assert!(matches!(crashed, DriveOutcome::Done { .. }));
        assert_eq!(
            ledger.side_effects(),
            vec![
                "01900000-plan:stage:product",
                "01900000-plan:terminal-append"
            ],
            "the crashed attempt paid each durable effect exactly once"
        );
        let stale = run_state.find("01900000-plan").await.unwrap().unwrap();
        assert_eq!(
            stale.status,
            RunStatus::InFlight,
            "the crash left a stale in-flight row — the safe re-entry state"
        );

        // Restart: one pass of the resume loop re-enters the run.
        let driven = run_once_with(&run_state, 3, |row| {
            let ledger = ledger.clone();
            async move { scripted_drive(&ledger, &row) }
        })
        .await
        .unwrap();
        assert_eq!(driven, 1, "the startup scan re-entered the stale run");

        // Convergence: no duplicated side effects (completion reuse made
        // the re-entry free) and the row is terminal.
        assert_eq!(
            ledger.side_effects(),
            vec![
                "01900000-plan:stage:product",
                "01900000-plan:terminal-append"
            ],
            "re-entry reused recorded completions instead of re-paying"
        );
        let converged = run_state.find("01900000-plan").await.unwrap().unwrap();
        assert_eq!(converged.status, RunStatus::Terminal);
        assert_eq!(converged.step, "accepted:01900000-plan:terminal-append");

        // Idle loop: nothing left in flight.
        let driven = run_once_with(&run_state, 3, |row| {
            let ledger = ledger.clone();
            async move { scripted_drive(&ledger, &row) }
        })
        .await
        .unwrap();
        assert_eq!(driven, 0);
    }

    /// Gap #108: a shutdown request is honored strictly between rows —
    /// the row whose drive raised it still gets its row update (no
    /// orphaned completed work), and rows not yet started stay in flight
    /// untouched for the next boot's startup pass.
    #[tokio::test]
    async fn shutdown_finishes_the_current_row_and_leaves_the_rest_for_next_boot() {
        let run_state = memory();
        run_state
            .enqueue("run-a", WorkflowKind::Plan, &json!({}))
            .await
            .unwrap();
        run_state
            .enqueue("run-b", WorkflowKind::Plan, &json!({}))
            .await
            .unwrap();

        // SIGTERM arrives while run-a is mid-drive: run-a still completes
        // (drive AND row update), run-b is never started.
        let (shutdown_tx, shutdown) = tokio::sync::watch::channel(false);
        let shutdown_tx = Arc::new(shutdown_tx);
        let driven = run_once_guarded_with(&run_state, 3, &shutdown, |row| {
            let shutdown_tx = Arc::clone(&shutdown_tx);
            async move {
                let _ = shutdown_tx.send(true);
                DriveOutcome::terminal(format!("done:{}", row.run_key))
            }
        })
        .await
        .unwrap();
        assert_eq!(
            driven, 1,
            "the in-progress row finished; no new row started"
        );
        let finished = run_state.find("run-a").await.unwrap().unwrap();
        assert_eq!(finished.status, RunStatus::Terminal);
        let untouched = run_state.find("run-b").await.unwrap().unwrap();
        assert_eq!(
            untouched.status,
            RunStatus::InFlight,
            "the unstarted row is left for the next boot"
        );

        // A pre-signalled shutdown drives nothing at all.
        let driven = run_once_guarded_with(&run_state, 3, &shutdown, |row| async move {
            DriveOutcome::terminal(format!("done:{}", row.run_key))
        })
        .await
        .unwrap();
        assert_eq!(driven, 0);
        let untouched = run_state.find("run-b").await.unwrap().unwrap();
        assert_eq!(untouched.status, RunStatus::InFlight);
    }

    /// A failing derivation stays in flight (retried next pass) until the
    /// attempt budget parks it for an operator — never silently dropped.
    #[tokio::test]
    async fn persistent_failures_retry_then_park_at_the_attempt_budget() {
        let run_state = memory();
        run_state
            .enqueue("bad-run", WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        run_once_with(&run_state, 2, |_| async {
            DriveOutcome::retry("collaborator down")
        })
        .await
        .unwrap();
        let row = run_state.find("bad-run").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::InFlight, "first failure retries");
        assert_eq!(row.attempts, 1);
        assert_eq!(row.last_error.as_deref(), Some("collaborator down"));
        run_once_with(&run_state, 2, |_| async {
            DriveOutcome::retry("collaborator still down")
        })
        .await
        .unwrap();
        let row = run_state.find("bad-run").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::Parked, "budget exhaustion parks");
        assert!(run_state.in_flight(10).await.unwrap().is_empty());
    }

    /// A non-terminal dispatch derivation keeps the row in flight with a
    /// fresh step marker (the loop is the poll cadence), and a terminal
    /// one completes it — the `ProgramDispatchWorkflow` loop flattened
    /// onto the resume loop.
    #[tokio::test]
    async fn dispatch_progress_stays_in_flight_until_terminal() {
        let run_state = memory();
        run_state
            .enqueue("prog-1", WorkflowKind::ProgramDispatch, &json!({}))
            .await
            .unwrap();
        run_once_with(&run_state, 3, |_| async {
            DriveOutcome::InProgress {
                step: "dispatch-await".to_owned(),
            }
        })
        .await
        .unwrap();
        let row = run_state.find("prog-1").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::InFlight);
        assert_eq!(row.step, "dispatch-await");
        run_once_with(&run_state, 3, |_| async {
            DriveOutcome::terminal("dispatch-complete")
        })
        .await
        .unwrap();
        let row = run_state.find("prog-1").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::Terminal);
        assert_eq!(row.step, "dispatch-complete");
    }

    /// An escalated run parks awaiting the human whose verdict enqueues
    /// the follow-up resume run — the loop never spins on it.
    #[tokio::test]
    async fn escalations_await_a_human_instead_of_respinning() {
        let run_state = memory();
        run_state
            .enqueue("exec-1", WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        run_once_with(&run_state, 3, |_| async {
            DriveOutcome::awaiting_human("execution-escalated")
        })
        .await
        .unwrap();
        let row = run_state.find("exec-1").await.unwrap().unwrap();
        assert_eq!(row.status, RunStatus::AwaitingHuman);
        assert!(run_state.in_flight(10).await.unwrap().is_empty());
    }

    /// The execution outcome mapping mirrors the dispatch response
    /// statuses the Restate workflows returned.
    #[test]
    fn execution_outcomes_map_escalations_to_awaiting_human() {
        let response = |status: &str| execution::wiring::ExecutionDispatchResponse {
            status: status.to_owned(),
            envelope: json!({}),
            evidence_seq: 1,
            evidence_hash: "sha256:00".to_owned(),
        };
        assert_eq!(
            execution_outcome(&response("converged")),
            DriveOutcome::terminal("execution-converged")
        );
        assert_eq!(
            execution_outcome(&response("escalated")),
            DriveOutcome::awaiting_human("execution-escalated")
        );
        assert_eq!(
            execution_outcome(&response("refused")),
            DriveOutcome::terminal("execution-refused")
        );
    }

    #[tokio::test]
    async fn run_loop_drives_independent_rows_concurrently() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let run_state = RunStateStore::Memory(MemoryRuns::default());
        run_state
            .enqueue("row-1", run_state::WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        run_state
            .enqueue("row-2", run_state::WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();

        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let done = Arc::new(AtomicUsize::new(0));
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

        let a = Arc::clone(&active);
        let p = Arc::clone(&peak);
        let d = Arc::clone(&done);
        let tx = shutdown_tx.clone();
        run_loop_concurrent_with(
            &run_state,
            Duration::from_millis(10),
            5,
            2,
            shutdown_rx,
            move |_row| {
                let a = Arc::clone(&a);
                let p = Arc::clone(&p);
                let d = Arc::clone(&d);
                let tx = tx.clone();
                async move {
                    let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                    p.fetch_max(cur, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    a.fetch_sub(1, Ordering::SeqCst);
                    if d.fetch_add(1, Ordering::SeqCst) + 1 >= 2 {
                        let _ = tx.send(true);
                    }
                    DriveOutcome::terminal("done")
                }
            },
        )
        .await;

        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert!(run_state.in_flight(10).await.unwrap().is_empty());
    }
}
