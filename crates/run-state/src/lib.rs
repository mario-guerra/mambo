//! The Postgres run-state projection and its store (ADR-0014 §S2).
//!
//! One row per workflow run, keyed by the run key the retired Restate
//! deployment used as the workflow key. The evidence chain remains the
//! system of record; this table is a queryable projection the resume loop
//! scans for in-flight work and the alerter scans for stuck runs.
//!
//! Crash-safety contract (the whole point of the table): a row is only
//! ever advanced strictly AFTER the durable writes it summarizes, so a
//! stale `in_flight` row causes a safe re-entry — never lost work and
//! never an invisible completion.

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row, postgres::PgRow};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

/// The workflow families the resume loop drives — exactly the services the
/// Restate endpoint used to register, as durable row discriminators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WorkflowKind {
    /// `PlanWorkflow` — one planning run per admitted plan request.
    Plan,
    /// `PlanResumeWorkflow` — gap #74 clarification resume of a plan run.
    PlanResume,
    /// `ProgramWorkflow` — one PRD run per admitted program request.
    Program,
    /// `ProgramDecompositionWorkflow` — the post-ratification run.
    ProgramDecomposition,
    /// `ProgramDispatchWorkflow` — the dependency-aware dispatch driver.
    ProgramDispatch,
    /// `ExecutionWorkflow` — one execution run per dispatched member.
    Execution,
    /// `ExecutionResumeWorkflow` — HumanVerdict-accepted execution resume.
    ExecutionResume,
}

impl WorkflowKind {
    pub const ALL: [Self; 7] = [
        Self::Plan,
        Self::PlanResume,
        Self::Program,
        Self::ProgramDecomposition,
        Self::ProgramDispatch,
        Self::Execution,
        Self::ExecutionResume,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::PlanResume => "plan-resume",
            Self::Program => "program",
            Self::ProgramDecomposition => "program-decomposition",
            Self::ProgramDispatch => "program-dispatch",
            Self::Execution => "execution",
            Self::ExecutionResume => "execution-resume",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == text)
    }
}

/// The run lifecycle the loop and the dashboard reason over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RunStatus {
    /// The resume loop owes this run a derivation step.
    InFlight,
    /// The run completed up to a human decision (escalation, T3 approval);
    /// a verdict path enqueues the follow-up run.
    AwaitingHuman,
    /// The loop exhausted its retry budget; an operator must look.
    Parked,
    /// The run finished; the terminal evidence names the outcome.
    Terminal,
}

impl RunStatus {
    pub const ALL: [Self; 4] = [
        Self::InFlight,
        Self::AwaitingHuman,
        Self::Parked,
        Self::Terminal,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InFlight => "in_flight",
            Self::AwaitingHuman => "awaiting_human",
            Self::Parked => "parked",
            Self::Terminal => "terminal",
        }
    }

    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == text)
    }
}

/// One projected run row.
#[derive(Debug, Clone, PartialEq)]
pub struct RunRow {
    pub run_key: String,
    pub workflow: WorkflowKind,
    pub payload: serde_json::Value,
    pub status: RunStatus,
    pub step: String,
    pub attempts: i32,
    pub last_error: Option<String>,
}

/// One stuck in-flight run (the alerter's view).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StuckRun {
    pub run_key: String,
    pub workflow: String,
    pub step: String,
    pub attempts: i32,
    pub last_error: Option<String>,
    /// Seconds since the row last advanced.
    pub stalled_secs: i64,
}

/// Store failures. Never interpreted as "row absent".
#[derive(Debug)]
pub struct RunStateError(pub String);

impl std::fmt::Display for RunStateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "run-state store error: {}", self.0)
    }
}

impl std::error::Error for RunStateError {}

impl From<sqlx::Error> for RunStateError {
    fn from(error: sqlx::Error) -> Self {
        Self(error.to_string())
    }
}

#[derive(Debug, Clone)]
struct MemoryRun {
    row: RunRow,
    updated_at: SystemTime,
}

/// Test-only in-process store (the `IntakeStore::Memory` precedent):
/// production configuration never constructs it.
#[derive(Clone, Default)]
pub struct MemoryRuns {
    runs: Arc<Mutex<BTreeMap<String, MemoryRun>>>,
}

/// The run-state projection store.
#[derive(Clone)]
pub enum RunStateStore {
    /// Test-only in-memory variant.
    Memory(MemoryRuns),
    /// The factory database via the runtime writer role.
    Postgres(PgPool),
}

/// Enqueues a run inside a caller-owned transaction or connection:
/// intake's atomic admission writes the intake record and the run row in
/// one transaction through this. `ON CONFLICT DO NOTHING` on the run key
/// is the exactly-once guarantee — a repeated enqueue attaches to the
/// existing run. Returns whether a new row was inserted.
///
/// # Errors
///
/// The underlying insert failing.
pub async fn enqueue_in<'e, E>(
    executor: E,
    run_key: &str,
    workflow: WorkflowKind,
    payload: &serde_json::Value,
) -> Result<bool, RunStateError>
where
    E: sqlx::PgExecutor<'e>,
{
    let payload = serde_json::to_string(payload)
        .map_err(|error| RunStateError(format!("run payload is not serializable JSON: {error}")))?;
    let result = sqlx::query(
        "INSERT INTO run_state (run_key, workflow, payload) \
         VALUES ($1, $2, $3::jsonb) ON CONFLICT (run_key) DO NOTHING",
    )
    .bind(run_key)
    .bind(workflow.as_str())
    .bind(payload)
    .execute(executor)
    .await?;
    Ok(result.rows_affected() == 1)
}

const ROW_COLUMNS: &str = "run_key, workflow, payload, status, step, attempts, last_error";

fn row_from_pg(row: &PgRow) -> Result<RunRow, RunStateError> {
    let workflow: String = row.try_get("workflow")?;
    let workflow = WorkflowKind::parse(&workflow)
        .ok_or_else(|| RunStateError(format!("unknown workflow kind: {workflow}")))?;
    let status: String = row.try_get("status")?;
    let status = RunStatus::parse(&status)
        .ok_or_else(|| RunStateError(format!("unknown run status: {status}")))?;
    let payload: serde_json::Value = row.try_get("payload")?;
    Ok(RunRow {
        run_key: row.try_get("run_key")?,
        workflow,
        payload,
        status,
        step: row.try_get("step")?,
        attempts: row.try_get("attempts")?,
        last_error: row.try_get("last_error")?,
    })
}

impl RunStateStore {
    /// Enqueues a run idempotently (exactly-once by run key); returns
    /// whether a new row was inserted.
    ///
    /// # Errors
    ///
    /// The underlying insert failing.
    pub async fn enqueue(
        &self,
        run_key: &str,
        workflow: WorkflowKind,
        payload: &serde_json::Value,
    ) -> Result<bool, RunStateError> {
        match self {
            Self::Memory(store) => {
                let mut runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                if runs.contains_key(run_key) {
                    return Ok(false);
                }
                runs.insert(
                    run_key.to_owned(),
                    MemoryRun {
                        row: RunRow {
                            run_key: run_key.to_owned(),
                            workflow,
                            payload: payload.clone(),
                            status: RunStatus::InFlight,
                            step: "enqueued".to_owned(),
                            attempts: 0,
                            last_error: None,
                        },
                        updated_at: SystemTime::now(),
                    },
                );
                Ok(true)
            }
            Self::Postgres(pool) => enqueue_in(pool, run_key, workflow, payload).await,
        }
    }

    /// Looks up one run row.
    ///
    /// # Errors
    ///
    /// The underlying select failing or a row with unknown discriminators.
    pub async fn find(&self, run_key: &str) -> Result<Option<RunRow>, RunStateError> {
        match self {
            Self::Memory(store) => Ok(store
                .runs
                .lock()
                .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?
                .get(run_key)
                .map(|run| run.row.clone())),
            Self::Postgres(pool) => {
                let row = sqlx::query(&format!(
                    "SELECT {ROW_COLUMNS} FROM run_state WHERE run_key = $1"
                ))
                .bind(run_key)
                .fetch_optional(pool)
                .await?;
                row.map(|row| row_from_pg(&row)).transpose()
            }
        }
    }

    /// The in-flight rows the resume loop owes a step, least recently
    /// advanced first, bounded by `limit`.
    ///
    /// # Errors
    ///
    /// The underlying select failing or a row with unknown discriminators.
    pub async fn in_flight(&self, limit: i64) -> Result<Vec<RunRow>, RunStateError> {
        match self {
            Self::Memory(store) => {
                let runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                let mut rows: Vec<&MemoryRun> = runs
                    .values()
                    .filter(|run| run.row.status == RunStatus::InFlight)
                    .collect();
                rows.sort_by_key(|run| run.updated_at);
                Ok(rows
                    .into_iter()
                    .take(usize::try_from(limit).unwrap_or(usize::MAX))
                    .map(|run| run.row.clone())
                    .collect())
            }
            Self::Postgres(pool) => {
                let rows = sqlx::query(&format!(
                    "SELECT {ROW_COLUMNS} FROM run_state WHERE status = 'in_flight' \
                     ORDER BY updated_at ASC LIMIT $1"
                ))
                .bind(limit)
                .fetch_all(pool)
                .await?;
                rows.iter().map(row_from_pg).collect()
            }
        }
    }

    /// Advances a run to a non-in-flight state, recording the step that
    /// got it there. Called strictly AFTER the durable writes the state
    /// summarizes (the crash-safety contract).
    ///
    /// # Errors
    ///
    /// The underlying update failing.
    pub async fn complete(
        &self,
        run_key: &str,
        status: RunStatus,
        step: &str,
    ) -> Result<(), RunStateError> {
        match self {
            Self::Memory(store) => {
                let mut runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                if let Some(run) = runs.get_mut(run_key) {
                    run.row.status = status;
                    run.row.step = step.to_owned();
                    run.row.last_error = None;
                    run.updated_at = SystemTime::now();
                }
                Ok(())
            }
            Self::Postgres(pool) => {
                sqlx::query(
                    "UPDATE run_state SET status = $2, step = $3, last_error = NULL, \
                     updated_at = clock_timestamp() WHERE run_key = $1",
                )
                .bind(run_key)
                .bind(status.as_str())
                .bind(step)
                .execute(pool)
                .await?;
                Ok(())
            }
        }
    }

    /// Re-arms a TERMINAL run at the given step so the engine polls it
    /// again: status back to in-flight, attempts reset, error cleared.
    /// Guarded — only a terminal row at `expected_step` re-arms (the
    /// deterministic-run-key resume for parked drivers whose underlying
    /// blocker an operator has since resolved); any other state returns
    /// `false` and changes nothing.
    ///
    /// # Errors
    ///
    /// The underlying update failing.
    pub async fn rearm_terminal(
        &self,
        run_key: &str,
        expected_step: &str,
        step: &str,
    ) -> Result<bool, RunStateError> {
        match self {
            Self::Memory(store) => {
                let mut runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                let Some(run) = runs.get_mut(run_key) else {
                    return Ok(false);
                };
                if run.row.status != RunStatus::Terminal || run.row.step != expected_step {
                    return Ok(false);
                }
                run.row.status = RunStatus::InFlight;
                run.row.step = step.to_owned();
                run.row.attempts = 0;
                run.row.last_error = None;
                run.updated_at = SystemTime::now();
                Ok(true)
            }
            Self::Postgres(pool) => {
                let result = sqlx::query(
                    "UPDATE run_state SET status = 'in_flight', step = $3, attempts = 0, \
                     last_error = NULL, updated_at = clock_timestamp() \
                     WHERE run_key = $1 AND status = 'terminal' AND step = $2",
                )
                .bind(run_key)
                .bind(expected_step)
                .bind(step)
                .execute(pool)
                .await?;
                Ok(result.rows_affected() == 1)
            }
        }
    }

    /// Re-arms a TERMINAL or PARKED run back to in-flight in ONE
    /// conditional update, resetting attempts and clearing the error. A
    /// row already in-flight (or awaiting human) is never touched, so two
    /// concurrent callers cannot double-enqueue the same workflow: exactly
    /// one observes `true`, the rest observe `false`.
    ///
    /// # Errors
    ///
    /// The underlying update failing.
    pub async fn rearm_terminal_or_parked(
        &self,
        run_key: &str,
        step: &str,
    ) -> Result<bool, RunStateError> {
        match self {
            Self::Memory(store) => {
                let mut runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                let Some(run) = runs.get_mut(run_key) else {
                    return Ok(false);
                };
                if !matches!(run.row.status, RunStatus::Terminal | RunStatus::Parked) {
                    return Ok(false);
                }
                run.row.status = RunStatus::InFlight;
                run.row.step = step.to_owned();
                run.row.attempts = 0;
                run.row.last_error = None;
                run.updated_at = SystemTime::now();
                Ok(true)
            }
            Self::Postgres(pool) => {
                let result = sqlx::query(
                    "UPDATE run_state SET status = 'in_flight', step = $2, attempts = 0, \
                     last_error = NULL, updated_at = clock_timestamp() \
                     WHERE run_key = $1 AND status IN ('terminal', 'parked')",
                )
                .bind(run_key)
                .bind(step)
                .execute(pool)
                .await?;
                Ok(result.rows_affected() == 1)
            }
        }
    }

    /// Records progress on a still-in-flight run (the dispatch driver's
    /// non-terminal derivation steps), bumping `updated_at` so the stuck
    /// check sees a live run.
    ///
    /// # Errors
    ///
    /// The underlying update failing.
    pub async fn progress(&self, run_key: &str, step: &str) -> Result<(), RunStateError> {
        match self {
            Self::Memory(store) => {
                let mut runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                if let Some(run) = runs.get_mut(run_key) {
                    run.row.step = step.to_owned();
                    run.row.last_error = None;
                    run.updated_at = SystemTime::now();
                }
                Ok(())
            }
            Self::Postgres(pool) => {
                sqlx::query(
                    "UPDATE run_state SET step = $2, last_error = NULL, \
                     updated_at = clock_timestamp() WHERE run_key = $1",
                )
                .bind(run_key)
                .bind(step)
                .execute(pool)
                .await?;
                Ok(())
            }
        }
    }

    /// Records a failed derivation attempt: increments the attempt count,
    /// stores the error, and parks the run once `park_after` attempts are
    /// exhausted. Returns the resulting status.
    ///
    /// # Errors
    ///
    /// The underlying update failing.
    pub async fn record_failure(
        &self,
        run_key: &str,
        error: &str,
        park_after: i32,
    ) -> Result<RunStatus, RunStateError> {
        match self {
            Self::Memory(store) => {
                let mut runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                let Some(run) = runs.get_mut(run_key) else {
                    return Ok(RunStatus::Parked);
                };
                run.row.attempts += 1;
                run.row.last_error = Some(error.to_owned());
                if run.row.attempts >= park_after {
                    run.row.status = RunStatus::Parked;
                }
                run.updated_at = SystemTime::now();
                Ok(run.row.status)
            }
            Self::Postgres(pool) => {
                let status: Option<String> = sqlx::query_scalar(
                    "UPDATE run_state SET attempts = attempts + 1, last_error = $2, \
                     status = CASE WHEN attempts + 1 >= $3 THEN 'parked' ELSE status END, \
                     updated_at = clock_timestamp() WHERE run_key = $1 RETURNING status",
                )
                .bind(run_key)
                .bind(error)
                .bind(park_after)
                .fetch_optional(pool)
                .await?;
                let status = status.unwrap_or_else(|| "parked".to_owned());
                RunStatus::parse(&status)
                    .ok_or_else(|| RunStateError(format!("unknown run status: {status}")))
            }
        }
    }

    /// Parks a run by operator intervention, recording the step that
    /// parked it and the stated reason as `last_error`. A terminal run is
    /// never reopened. Returns the status the row held BEFORE the park
    /// (`None` when no row exists under the key).
    ///
    /// # Errors
    ///
    /// The underlying update failing or a row with an unknown status.
    pub async fn park(
        &self,
        run_key: &str,
        step: &str,
        reason: &str,
    ) -> Result<Option<RunStatus>, RunStateError> {
        match self {
            Self::Memory(store) => {
                let mut runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                let Some(run) = runs.get_mut(run_key) else {
                    return Ok(None);
                };
                let prior = run.row.status;
                if prior != RunStatus::Terminal {
                    run.row.status = RunStatus::Parked;
                    run.row.step = step.to_owned();
                    run.row.last_error = Some(reason.to_owned());
                    run.updated_at = SystemTime::now();
                }
                Ok(Some(prior))
            }
            Self::Postgres(pool) => {
                let prior: Option<String> = sqlx::query_scalar(
                    "WITH prior AS (SELECT run_key, status FROM run_state \
                     WHERE run_key = $1 FOR UPDATE), \
                     parked AS (UPDATE run_state SET status = 'parked', step = $2, \
                     last_error = $3, updated_at = clock_timestamp() \
                     FROM prior WHERE run_state.run_key = prior.run_key \
                     AND prior.status <> 'terminal') \
                     SELECT status FROM prior",
                )
                .bind(run_key)
                .bind(step)
                .bind(reason)
                .fetch_optional(pool)
                .await?;
                prior
                    .map(|status| {
                        RunStatus::parse(&status)
                            .ok_or_else(|| RunStateError(format!("unknown run status: {status}")))
                    })
                    .transpose()
            }
        }
    }

    /// Every run correlated to one factory request key: the exact key
    /// itself plus the derived keys the CLI mints under it (the
    /// `{key}--suffix` dispatch/rework convention and the `{key}:flavor`
    /// resume convention).
    ///
    /// # Errors
    ///
    /// The underlying select failing or a row with unknown discriminators.
    pub async fn runs_for_request(&self, request_key: &str) -> Result<Vec<RunRow>, RunStateError> {
        match self {
            Self::Memory(store) => {
                let runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                Ok(runs
                    .values()
                    .filter(|run| {
                        let key = run.row.run_key.as_str();
                        key == request_key
                            || key.starts_with(&format!("{request_key}--"))
                            || key.starts_with(&format!("{request_key}:"))
                    })
                    .map(|run| run.row.clone())
                    .collect())
            }
            Self::Postgres(pool) => {
                let rows = sqlx::query(&format!(
                    "SELECT {ROW_COLUMNS} FROM run_state \
                     WHERE run_key = $1 OR run_key LIKE $2 OR run_key LIKE $3 \
                     ORDER BY run_key"
                ))
                .bind(request_key)
                .bind(format!("{request_key}--%"))
                .bind(format!("{request_key}:%"))
                .fetch_all(pool)
                .await?;
                rows.iter().map(row_from_pg).collect()
            }
        }
    }

    /// Every non-terminal run (the kill switch's `--all` discovery scan).
    ///
    /// # Errors
    ///
    /// The underlying select failing or a row with unknown discriminators.
    pub async fn non_terminal(&self) -> Result<Vec<RunRow>, RunStateError> {
        match self {
            Self::Memory(store) => {
                let runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                Ok(runs
                    .values()
                    .filter(|run| run.row.status != RunStatus::Terminal)
                    .map(|run| run.row.clone())
                    .collect())
            }
            Self::Postgres(pool) => {
                let rows = sqlx::query(&format!(
                    "SELECT {ROW_COLUMNS} FROM run_state WHERE status <> 'terminal' \
                     ORDER BY run_key"
                ))
                .fetch_all(pool)
                .await?;
                rows.iter().map(row_from_pg).collect()
            }
        }
    }

    /// In-flight runs that have not advanced within `threshold_secs` —
    /// the alerter's stuck-run condition (ADR-0014 §S2 item 5).
    ///
    /// # Errors
    ///
    /// The underlying select failing.
    pub async fn stuck(&self, threshold_secs: i64) -> Result<Vec<StuckRun>, RunStateError> {
        match self {
            Self::Memory(store) => {
                let runs = store
                    .runs
                    .lock()
                    .map_err(|_| RunStateError("memory store is poisoned".to_owned()))?;
                let now = SystemTime::now();
                let threshold = Duration::from_secs(u64::try_from(threshold_secs).unwrap_or(0));
                Ok(runs
                    .values()
                    .filter(|run| run.row.status == RunStatus::InFlight)
                    .filter_map(|run| {
                        let stalled = now.duration_since(run.updated_at).ok()?;
                        (stalled >= threshold).then(|| StuckRun {
                            run_key: run.row.run_key.clone(),
                            workflow: run.row.workflow.as_str().to_owned(),
                            step: run.row.step.clone(),
                            attempts: run.row.attempts,
                            last_error: run.row.last_error.clone(),
                            stalled_secs: i64::try_from(stalled.as_secs()).unwrap_or(i64::MAX),
                        })
                    })
                    .collect())
            }
            Self::Postgres(pool) => {
                let rows = sqlx::query(
                    "SELECT run_key, workflow, step, attempts, last_error, \
                     (extract(epoch FROM (clock_timestamp() - updated_at)))::bigint \
                     AS stalled_secs \
                     FROM run_state WHERE status = 'in_flight' \
                     AND updated_at < clock_timestamp() - make_interval(secs => $1::bigint) \
                     ORDER BY updated_at ASC",
                )
                .bind(threshold_secs)
                .fetch_all(pool)
                .await?;
                rows.iter()
                    .map(|row| {
                        Ok(StuckRun {
                            run_key: row.try_get("run_key")?,
                            workflow: row.try_get("workflow")?,
                            step: row.try_get("step")?,
                            attempts: row.try_get("attempts")?,
                            last_error: row.try_get("last_error")?,
                            stalled_secs: row.try_get("stalled_secs")?,
                        })
                    })
                    .collect()
            }
        }
    }
}

/// The process-wide advisory lock key claiming "the one resume loop".
/// Session-scoped: hold the acquiring connection for the loop's lifetime.
pub const ENGINE_LOCK_KEY: i64 = 9_014_001;

/// Tries to claim the single-resume-loop advisory lock on a dedicated
/// connection. The lock lives exactly as long as the connection.
///
/// # Errors
///
/// The lock query failing.
pub async fn try_engine_lock(connection: &mut sqlx::PgConnection) -> Result<bool, RunStateError> {
    let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1)")
        .bind(ENGINE_LOCK_KEY)
        .fetch_one(connection)
        .await?;
    Ok(locked)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn memory() -> RunStateStore {
        RunStateStore::Memory(MemoryRuns::default())
    }

    #[tokio::test]
    async fn enqueue_is_exactly_once_by_run_key() {
        let store = memory();
        let payload = json!({"request": {"id": "r-1"}});
        assert!(
            store
                .enqueue("r-1", WorkflowKind::Plan, &payload)
                .await
                .unwrap()
        );
        assert!(
            !store
                .enqueue("r-1", WorkflowKind::Plan, &payload)
                .await
                .unwrap()
        );
        let row = store.find("r-1").await.unwrap().expect("enqueued row");
        assert_eq!(row.workflow, WorkflowKind::Plan);
        assert_eq!(row.status, RunStatus::InFlight);
        assert_eq!(row.payload, payload);
        assert_eq!(store.in_flight(10).await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn complete_removes_the_run_from_the_in_flight_scan() {
        let store = memory();
        store
            .enqueue("r-1", WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        store
            .complete("r-1", RunStatus::Terminal, "converged")
            .await
            .unwrap();
        assert!(store.in_flight(10).await.unwrap().is_empty());
        let row = store.find("r-1").await.unwrap().expect("row");
        assert_eq!(row.status, RunStatus::Terminal);
        assert_eq!(row.step, "converged");
    }

    /// Re-arm is guarded: only a terminal row at the expected step reopens;
    /// a live run and a differently-terminal run both stay untouched.
    #[tokio::test]
    async fn rearm_terminal_reopens_only_the_expected_terminal_step() {
        let store = memory();
        store
            .enqueue("r-1", WorkflowKind::ProgramDispatch, &json!({}))
            .await
            .unwrap();
        assert!(
            !store
                .rearm_terminal("r-1", "dispatch-parked", "dispatch-rearmed")
                .await
                .unwrap()
        );
        store
            .complete("r-1", RunStatus::Terminal, "dispatch-complete")
            .await
            .unwrap();
        assert!(
            !store
                .rearm_terminal("r-1", "dispatch-parked", "dispatch-rearmed")
                .await
                .unwrap()
        );
        store
            .complete("r-1", RunStatus::Terminal, "dispatch-parked")
            .await
            .unwrap();
        assert!(
            store
                .rearm_terminal("r-1", "dispatch-parked", "dispatch-rearmed")
                .await
                .unwrap()
        );
        let row = store.find("r-1").await.unwrap().expect("row");
        assert_eq!(row.status, RunStatus::InFlight);
        assert_eq!(row.step, "dispatch-rearmed");
        assert_eq!(row.attempts, 0);
        assert!(row.last_error.is_none());
    }

    /// The dispatch re-arm moves exactly the terminal or parked row back
    /// to in-flight; a live row, a missing row and a repeated call are
    /// all clean no-ops.
    #[tokio::test]
    async fn rearm_terminal_or_parked_reopens_terminal_and_parked_rows_once() {
        let store = memory();
        store
            .enqueue("r-1", WorkflowKind::ProgramDispatch, &json!({}))
            .await
            .unwrap();
        assert!(
            !store
                .rearm_terminal_or_parked("r-1", "dispatch-rearmed")
                .await
                .unwrap(),
            "an already in-flight row is not re-armed"
        );

        store
            .complete("r-1", RunStatus::Terminal, "dispatch-parked")
            .await
            .unwrap();
        assert!(
            store
                .rearm_terminal_or_parked("r-1", "dispatch-rearmed")
                .await
                .unwrap()
        );
        let row = store.find("r-1").await.unwrap().expect("row");
        assert_eq!(row.status, RunStatus::InFlight);
        assert_eq!(row.step, "dispatch-rearmed");
        assert_eq!(row.attempts, 0);
        assert!(row.last_error.is_none());
        assert!(
            !store
                .rearm_terminal_or_parked("r-1", "dispatch-rearmed")
                .await
                .unwrap(),
            "a repeated call after the re-arm is a zero-row no-op"
        );

        store
            .complete("r-1", RunStatus::Parked, "dispatch-parked")
            .await
            .unwrap();
        assert!(
            store
                .rearm_terminal_or_parked("r-1", "dispatch-rearmed")
                .await
                .unwrap()
        );
        assert_eq!(
            store.find("r-1").await.unwrap().expect("row").status,
            RunStatus::InFlight
        );
        assert!(
            !store
                .rearm_terminal_or_parked("missing-row", "dispatch-rearmed")
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn repeated_failures_park_the_run_at_the_attempt_cap() {
        let store = memory();
        store
            .enqueue("r-1", WorkflowKind::Program, &json!({}))
            .await
            .unwrap();
        assert_eq!(
            store.record_failure("r-1", "boom", 2).await.unwrap(),
            RunStatus::InFlight
        );
        assert_eq!(
            store.record_failure("r-1", "boom again", 2).await.unwrap(),
            RunStatus::Parked
        );
        let row = store.find("r-1").await.unwrap().expect("row");
        assert_eq!(row.attempts, 2);
        assert_eq!(row.last_error.as_deref(), Some("boom again"));
        assert!(store.in_flight(10).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn stuck_reports_only_stalled_in_flight_runs() {
        let store = memory();
        store
            .enqueue("stalled", WorkflowKind::Plan, &json!({}))
            .await
            .unwrap();
        store
            .enqueue("done", WorkflowKind::Plan, &json!({}))
            .await
            .unwrap();
        store
            .complete("done", RunStatus::Terminal, "accepted")
            .await
            .unwrap();
        // Threshold zero: every in-flight row is stalled by definition.
        let stuck = store.stuck(0).await.unwrap();
        assert_eq!(stuck.len(), 1);
        assert_eq!(stuck[0].run_key, "stalled");
        assert_eq!(stuck[0].workflow, "plan");
        // A generous threshold reports nothing.
        assert!(store.stuck(3600).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn park_records_the_reason_and_never_reopens_a_terminal_run() {
        let store = memory();
        store
            .enqueue("r-1", WorkflowKind::Execution, &json!({}))
            .await
            .unwrap();
        // Parking an in-flight run records the step and the stated reason.
        assert_eq!(
            store
                .park(
                    "r-1",
                    "operator-kill",
                    "operator kill by operator/mario-guerra"
                )
                .await
                .unwrap(),
            Some(RunStatus::InFlight)
        );
        let row = store.find("r-1").await.unwrap().expect("row");
        assert_eq!(row.status, RunStatus::Parked);
        assert_eq!(row.step, "operator-kill");
        assert_eq!(
            row.last_error.as_deref(),
            Some("operator kill by operator/mario-guerra")
        );
        // Parking again is idempotent and reports the prior parked status.
        assert_eq!(
            store.park("r-1", "operator-kill", "again").await.unwrap(),
            Some(RunStatus::Parked)
        );
        // A terminal run is never reopened.
        store
            .complete("r-1", RunStatus::Terminal, "converged")
            .await
            .unwrap();
        assert_eq!(
            store
                .park("r-1", "operator-kill", "too late")
                .await
                .unwrap(),
            Some(RunStatus::Terminal)
        );
        let row = store.find("r-1").await.unwrap().expect("row");
        assert_eq!(row.status, RunStatus::Terminal);
        assert_eq!(row.step, "converged");
        // An absent run parks nothing.
        assert_eq!(
            store.park("missing", "operator-kill", "n/a").await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn runs_for_request_correlates_exact_and_derived_keys_only() {
        let store = memory();
        let request = "0194e100-0000-7000-8000-000000000001";
        let other = "0194e100-0000-7000-8000-000000000002";
        for (key, kind) in [
            (request.to_owned(), WorkflowKind::Plan),
            (
                format!("{request}--decomposition-1"),
                WorkflowKind::ProgramDecomposition,
            ),
            (
                format!("{request}:rearm:sha256:aa"),
                WorkflowKind::ExecutionResume,
            ),
            (other.to_owned(), WorkflowKind::Plan),
        ] {
            store.enqueue(&key, kind, &json!({})).await.unwrap();
        }
        let correlated = store.runs_for_request(request).await.unwrap();
        let keys: Vec<&str> = correlated.iter().map(|row| row.run_key.as_str()).collect();
        assert_eq!(correlated.len(), 3);
        assert!(keys.contains(&request));
        assert!(!keys.contains(&other));
    }

    #[tokio::test]
    async fn non_terminal_reports_every_status_except_terminal() {
        let store = memory();
        for (key, status) in [
            ("in-flight", None),
            ("awaiting", Some(RunStatus::AwaitingHuman)),
            ("parked", Some(RunStatus::Parked)),
            ("done", Some(RunStatus::Terminal)),
        ] {
            store
                .enqueue(key, WorkflowKind::Plan, &json!({}))
                .await
                .unwrap();
            if let Some(status) = status {
                store.complete(key, status, "step").await.unwrap();
            }
        }
        let keys: Vec<String> = store
            .non_terminal()
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.run_key)
            .collect();
        assert_eq!(keys.len(), 3);
        assert!(!keys.contains(&"done".to_owned()));
    }

    #[test]
    fn discriminators_round_trip_their_wire_strings() {
        for kind in WorkflowKind::ALL {
            assert_eq!(WorkflowKind::parse(kind.as_str()), Some(kind));
        }
        for status in RunStatus::ALL {
            assert_eq!(RunStatus::parse(status.as_str()), Some(status));
        }
        assert_eq!(WorkflowKind::parse("unknown"), None);
        assert_eq!(RunStatus::parse("unknown"), None);
    }
}
