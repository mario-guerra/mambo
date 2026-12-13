//! Run-state submissions (ADR-0014 §S2): every CLI dispatch that used to
//! POST the Restate ingress now enqueues a run row the resume loop drives.
//!
//! Exactly-once stays the admission write's uniqueness: `enqueue` is
//! `ON CONFLICT DO NOTHING` on the run key, so a resubmission attaches to
//! the existing run — and the disposition reports that honestly ("already
//! in flight" / "already terminal") instead of pretending a fresh dispatch
//! happened.

use run_state::{RunStateStore, RunStatus, WorkflowKind};

use crate::CommandFailure;

/// The honest outcome of one idempotent run enqueue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SubmitDisposition {
    /// A new run row was inserted; the engine owes it a derivation step.
    Enqueued,
    /// The run key already exists; nothing was inserted.
    AlreadyExists { status: RunStatus, step: String },
}

impl SubmitDisposition {
    /// One legible clause describing what the enqueue did, suitable after
    /// a "run {key} …" prefix (e.g. "dispatched to the run-state engine"
    /// or "already in flight (step plan-pending)").
    pub(crate) fn describe(&self) -> String {
        match self {
            Self::Enqueued => "dispatched to the run-state engine".to_owned(),
            Self::AlreadyExists { status, step } => {
                let label = match status {
                    RunStatus::InFlight => "already in flight",
                    RunStatus::AwaitingHuman => "already awaiting a human verdict",
                    RunStatus::Parked => "already parked",
                    RunStatus::Terminal => "already terminal",
                };
                format!("{label} (step {step})")
            }
        }
    }
}

/// Enqueues one run idempotently and classifies the outcome against the
/// existing row when the key was already taken.
pub(crate) async fn submit_run(
    store: &RunStateStore,
    run_key: &str,
    workflow: WorkflowKind,
    payload: &serde_json::Value,
) -> Result<SubmitDisposition, CommandFailure> {
    let inserted = store
        .enqueue(run_key, workflow, payload)
        .await
        .map_err(|error| CommandFailure::new(format!("run enqueue failed: {error}")))?;
    if inserted {
        return Ok(SubmitDisposition::Enqueued);
    }
    let row = store
        .find(run_key)
        .await
        .map_err(|error| CommandFailure::new(format!("run lookup failed: {error}")))?
        .ok_or_else(|| {
            CommandFailure::new(format!(
                "run {run_key} reported an enqueue conflict but no row exists"
            ))
        })?;
    Ok(SubmitDisposition::AlreadyExists {
        status: row.status,
        step: row.step,
    })
}

/// The run-state store over the CLI's existing writer pool
/// (`FACTORY_WRITER_DATABASE_URL` — the same database the engine polls).
pub(crate) fn store_for(pool: &sqlx::PgPool) -> RunStateStore {
    RunStateStore::Postgres(pool.clone())
}

#[cfg(test)]
mod tests {
    use run_state::MemoryRuns;
    use serde_json::json;

    use super::*;

    fn memory() -> RunStateStore {
        RunStateStore::Memory(MemoryRuns::default())
    }

    /// Resubmission of an existing run key stays idempotent and reports
    /// honestly instead of narrating a fresh dispatch.
    #[tokio::test]
    async fn resubmission_reports_the_existing_run_honestly() {
        let store = memory();
        let payload = json!({"request_id": "r-1"});
        let first = submit_run(&store, "r-1", WorkflowKind::Execution, &payload)
            .await
            .expect("enqueue runs");
        assert_eq!(first, SubmitDisposition::Enqueued);
        assert_eq!(first.describe(), "dispatched to the run-state engine");

        let second = submit_run(&store, "r-1", WorkflowKind::Execution, &payload)
            .await
            .expect("enqueue runs");
        assert_eq!(second.describe(), "already in flight (step enqueued)");

        store
            .complete("r-1", RunStatus::Terminal, "execution-accepted")
            .await
            .expect("complete");
        let third = submit_run(&store, "r-1", WorkflowKind::Execution, &payload)
            .await
            .expect("enqueue runs");
        assert_eq!(
            third.describe(),
            "already terminal (step execution-accepted)"
        );
    }

    #[tokio::test]
    async fn awaiting_human_and_parked_runs_are_named_for_the_operator() {
        let store = memory();
        store
            .enqueue("r-2", WorkflowKind::Plan, &json!({}))
            .await
            .expect("enqueue");
        store
            .complete("r-2", RunStatus::AwaitingHuman, "plan-pending")
            .await
            .expect("complete");
        let disposition = submit_run(&store, "r-2", WorkflowKind::Plan, &json!({}))
            .await
            .expect("enqueue runs");
        assert_eq!(
            disposition.describe(),
            "already awaiting a human verdict (step plan-pending)"
        );

        store
            .park("r-2", "operator-kill", "operator kill")
            .await
            .expect("park");
        let disposition = submit_run(&store, "r-2", WorkflowKind::Plan, &json!({}))
            .await
            .expect("enqueue runs");
        assert_eq!(
            disposition.describe(),
            "already parked (step operator-kill)"
        );
    }
}
