//! Stuck-run check (MAMBO-5-05 gap #76, re-based by ADR-0014 §S2): a run
//! the engine's resume loop has not advanced within the threshold becomes
//! an alert instead of durable-but-invisible state. The gap-#76 incident
//! class — a workflow that died quietly out of the operator's watch
//! window — now surfaces from the `run_state` projection itself: an
//! `in_flight` row whose `updated_at` is older than the threshold means
//! the loop is down, crash-looping on the run, or wedged on a
//! collaborator. The check replaces the retired Restate admin-API
//! introspection while keeping the alert condition, file format, and
//! semantics.
//!
//! Read-only: one SQL query over the run-state projection, writes nothing.

use serde_json::{Value, json};

use run_state::RunStateStore;
pub use run_state::StuckRun;

use crate::state::Observation;

/// How many stuck runs the alert detail enumerates; the count is always
/// exact.
const DETAIL_LIMIT: usize = 10;

/// Bounds one error text in the alert detail.
const ERROR_LIMIT: usize = 240;

/// Queries the run-state projection for in-flight runs that have not
/// advanced within `threshold_secs`. The returned error strings are
/// unredacted — the caller redacts before use.
///
/// # Errors
///
/// An unreachable database or a failed query (both surface as
/// `check_failed:invocations`).
pub async fn run(pool: &sqlx::PgPool, threshold_secs: u64) -> Result<Vec<StuckRun>, String> {
    RunStateStore::Postgres(pool.clone())
        .stuck(i64::try_from(threshold_secs).unwrap_or(i64::MAX))
        .await
        .map_err(|error| format!("run-state stuck query failed: {error}"))
}

/// Derives the `invocation_failed` observation: active with an exact
/// count and a bounded enumeration while any stuck run exists, inactive
/// otherwise.
#[must_use]
pub fn condition(stuck: &[StuckRun]) -> (String, Observation) {
    let observation = if stuck.is_empty() {
        Observation::Inactive
    } else {
        let runs: Vec<Value> = stuck
            .iter()
            .take(DETAIL_LIMIT)
            .map(|run| {
                json!({
                    "run_key": run.run_key,
                    "workflow": run.workflow,
                    "step": run.step,
                    "attempts": run.attempts,
                    "stalled_secs": run.stalled_secs,
                    "error": run.last_error.as_deref().map(truncated),
                })
            })
            .collect();
        Observation::Active(json!({
            "count": stuck.len(),
            "runs": runs,
        }))
    };
    (crate::event::INVOCATION_FAILED.to_owned(), observation)
}

/// Bounds one error text so collaborator failures never flood the alert
/// detail.
fn truncated(error: &str) -> String {
    if error.len() <= ERROR_LIMIT {
        error.trim().to_owned()
    } else {
        let mut end = ERROR_LIMIT;
        while !error.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", error[..end].trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stuck_run(run_key: &str, workflow: &str, error: Option<&str>) -> StuckRun {
        StuckRun {
            run_key: run_key.to_owned(),
            workflow: workflow.to_owned(),
            step: "enqueued".to_owned(),
            attempts: 3,
            last_error: error.map(str::to_owned),
            stalled_secs: 9_000,
        }
    }

    #[test]
    fn a_stuck_run_raises_the_condition_with_detail() {
        // The gap-#76 incident class: a resume run that died quietly.
        let stuck = vec![stuck_run(
            "01900000-0000-7000-8000-000000000001",
            "execution-resume",
            Some("[400] unknown field granted_review_loops"),
        )];
        let (condition_key, observation) = condition(&stuck);
        assert_eq!(condition_key, crate::event::INVOCATION_FAILED);
        let Observation::Active(detail) = observation else {
            panic!("expected invocation_failed active");
        };
        assert_eq!(detail["count"], 1);
        assert_eq!(
            detail["runs"][0]["run_key"],
            "01900000-0000-7000-8000-000000000001"
        );
        assert_eq!(detail["runs"][0]["workflow"], "execution-resume");
        assert_eq!(detail["runs"][0]["stalled_secs"], 9_000);
        assert_eq!(
            detail["runs"][0]["error"],
            "[400] unknown field granted_review_loops"
        );
    }

    #[test]
    fn no_stuck_runs_is_quiet() {
        assert_eq!(condition(&[]).1, Observation::Inactive);
    }

    #[test]
    fn a_run_without_an_error_reports_null_detail() {
        let stuck = vec![stuck_run("r-1", "plan", None)];
        let (_, observation) = condition(&stuck);
        let Observation::Active(detail) = observation else {
            panic!("expected invocation_failed active");
        };
        assert_eq!(detail["runs"][0]["error"], Value::Null);
    }

    #[test]
    fn the_detail_is_bounded_while_the_count_stays_exact() {
        let stuck: Vec<StuckRun> = (0..25)
            .map(|index| StuckRun {
                run_key: format!("run-{index}"),
                workflow: "plan".to_owned(),
                step: "enqueued".to_owned(),
                attempts: 0,
                last_error: Some("e".repeat(1000)),
                stalled_secs: 10_000,
            })
            .collect();
        let (_, observation) = condition(&stuck);
        let Observation::Active(detail) = observation else {
            panic!("expected invocation_failed active");
        };
        assert_eq!(detail["count"], 25);
        assert_eq!(detail["runs"].as_array().map(Vec::len), Some(10));
        let first_error = detail["runs"][0]["error"].as_str().expect("error text");
        assert!(first_error.chars().count() <= 241, "bounded error text");
    }
}
