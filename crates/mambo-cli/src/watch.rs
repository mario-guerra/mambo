//! Blocking zero-LLM run-event watcher (`mambo watch`).
//!
//! Polls the read-only `RunsStore::show` projection on a short interval inside
//! the CLI process and exits as soon as the run reaches an actionable state
//! (`awaiting-ratification`, `escalated`, or `terminal`) — or, with
//! `--wait-for-change`, on the next `(queue, sub_status, evidence_record_count)`
//! transition. Designed so an AI Foreman can sleep at zero LLM tokens in a
//! background task and wake up once with the exact event payload.

use crate::DATABASE_URL_ENV;
use ::runs::{Queue, RunDetail, RunSummary, RunsFilter, RunsStore};
use serde::Serialize;
use std::collections::HashMap;
use std::process::ExitCode;
use std::time::{Duration, Instant};

const TIMEOUT_EXIT_CODE: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct WatchSnapshot {
    pub(crate) request_id: String,
    pub(crate) workflow_type: String,
    pub(crate) ticket_path: String,
    pub(crate) risk_tier: String,
    pub(crate) queue: String,
    pub(crate) sub_status: String,
    pub(crate) evidence_record_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WatchState {
    pub(crate) queue: Queue,
    pub(crate) sub_status: String,
    pub(crate) evidence_record_count: i64,
}

impl WatchState {
    pub(crate) fn from_summary(summary: &RunSummary) -> Self {
        Self {
            queue: summary.queue,
            sub_status: summary.sub_status.to_string(),
            evidence_record_count: summary.evidence_record_count,
        }
    }

    pub(crate) fn from_detail(detail: &RunDetail) -> Self {
        Self::from_summary(&detail.summary)
    }
}

impl WatchSnapshot {
    fn from_summary(summary: &RunSummary) -> Self {
        Self {
            request_id: summary.request_id.clone(),
            workflow_type: summary.workflow_type.clone(),
            ticket_path: summary.ticket_path.clone(),
            risk_tier: summary.risk_tier.clone(),
            queue: summary.queue.as_str().to_owned(),
            sub_status: summary.sub_status.to_string(),
            evidence_record_count: summary.evidence_record_count,
        }
    }

    fn from_detail(detail: &RunDetail) -> Self {
        Self::from_summary(&detail.summary)
    }
}

/// Pure factory-wide wake predicate for `mambo watch --all`:
/// returns true when a run is new or changed relative to the baseline snapshot
/// AND needs Foreman attention (`AwaitingRatification`, `Escalated`, newly
/// `abandoned`, or a `program.v1` run reaching `Terminal`).
#[must_use]
pub(crate) fn should_wake_factory_run(
    baseline: Option<&WatchState>,
    current: &WatchState,
    workflow_type: &str,
) -> bool {
    if baseline == Some(current) {
        return false;
    }
    match current.queue {
        Queue::AwaitingRatification | Queue::Escalated => true,
        Queue::Terminal => current.sub_status == "abandoned" || workflow_type == "program.v1",
        Queue::InFlight => current.sub_status.contains("parked"),
    }
}

/// Pure wake predicate:
/// - Default (`wait_for_change == false`): wakes whenever `queue != InFlight`
///   (`AwaitingRatification`, `Escalated`, or `Terminal`).
/// - With `wait_for_change == true`: wakes as soon as `current` differs from
///   the initial observed state (useful right after triggering a transition).
#[must_use]
pub(crate) fn should_wake(
    initial: Option<&WatchState>,
    current: &WatchState,
    wait_for_change: bool,
) -> bool {
    if wait_for_change {
        initial.is_some_and(|prev| prev != current)
    } else {
        current.queue != Queue::InFlight
    }
}

pub(crate) fn watch_command(
    request_id: &str,
    poll_secs: u64,
    timeout_secs: u64,
    wait_for_change: bool,
    json_output: bool,
) -> ExitCode {
    let parsed_id = match uuid::Uuid::parse_str(request_id) {
        Ok(id) => id,
        Err(error) => {
            eprintln!("watch failed: invalid request UUID {request_id:?}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("watch failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("watch failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let poll_interval = Duration::from_secs(poll_secs.max(1));
    let deadline = (timeout_secs > 0).then(|| Instant::now() + Duration::from_secs(timeout_secs));
    let id_text = parsed_id.to_string();

    runtime.block_on(async move {
        let pool = match sqlx::PgPool::connect(&database_url).await {
            Ok(pool) => pool,
            Err(error) => {
                eprintln!("watch failed: database connection failed: {error}");
                return ExitCode::FAILURE;
            }
        };
        let store = RunsStore::new(pool.clone());
        let mut initial: Option<WatchState> = None;

        let exit = loop {
            match store.show(&id_text).await {
                Ok(Some(detail)) => {
                    let current = WatchState::from_detail(&detail);
                    if initial.is_none() {
                        initial = Some(current.clone());
                    }
                    if should_wake(initial.as_ref(), &current, wait_for_change) {
                        let snapshot = WatchSnapshot::from_detail(&detail);
                        if json_output {
                            println!(
                                "{}",
                                serde_json::to_string(&snapshot)
                                    .expect("watch snapshot serializes")
                            );
                        } else {
                            println!(
                                "{} {} queue={} sub_status={} tier={} evidence={} cost=${:.4}",
                                snapshot.request_id,
                                snapshot.workflow_type,
                                snapshot.queue,
                                snapshot.sub_status,
                                snapshot.risk_tier,
                                snapshot.evidence_record_count,
                                detail.spend.cost_usd,
                            );
                        }
                        break ExitCode::SUCCESS;
                    }
                }
                Ok(None) => {
                    // Run may have been admitted milliseconds ago before its
                    // first evidence row lands; keep waiting until deadline.
                }
                Err(error) => {
                    eprintln!("watch failed: {error}");
                    break ExitCode::FAILURE;
                }
            }

            if let Some(limit) = deadline
                && Instant::now() >= limit
            {
                if json_output {
                    println!(
                        "{}",
                        serde_json::json!({
                            "request_id": id_text,
                            "status": "timeout",
                            "timeout_secs": timeout_secs,
                        })
                    );
                } else {
                    eprintln!("watch timed out after {timeout_secs}s for {id_text}");
                }
                break ExitCode::from(TIMEOUT_EXIT_CODE);
            }

            tokio::time::sleep(poll_interval).await;
        };

        pool.close().await;
        exit
    })
}

pub(crate) fn watch_all_command(poll_secs: u64, timeout_secs: u64, json_output: bool) -> ExitCode {
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("watch failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("watch failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let poll_interval = Duration::from_secs(poll_secs.max(1));
    let deadline = (timeout_secs > 0).then(|| Instant::now() + Duration::from_secs(timeout_secs));

    runtime.block_on(async move {
        let pool = match sqlx::PgPool::connect(&database_url).await {
            Ok(pool) => pool,
            Err(error) => {
                eprintln!("watch failed: database connection failed: {error}");
                return ExitCode::FAILURE;
            }
        };
        let store = RunsStore::new(pool.clone());
        let filter = RunsFilter {
            queue: None,
            orphans: false,
        };
        let mut baseline: Option<HashMap<String, WatchState>> = None;

        let exit = loop {
            match store.list(&filter).await {
                Ok(summaries) => {
                    if let Some(prev_map) = &baseline {
                        let woken: Vec<WatchSnapshot> = summaries
                            .iter()
                            .filter(|summary| {
                                let current = WatchState::from_summary(summary);
                                should_wake_factory_run(
                                    prev_map.get(&summary.request_id),
                                    &current,
                                    &summary.workflow_type,
                                )
                            })
                            .map(WatchSnapshot::from_summary)
                            .collect();
                        if !woken.is_empty() {
                            if json_output {
                                println!(
                                    "{}",
                                    serde_json::to_string(&woken)
                                        .expect("watch snapshot list serializes")
                                );
                            } else {
                                for snapshot in &woken {
                                    println!(
                                        "{} {} queue={} sub_status={} tier={} evidence={} ticket={}",
                                        snapshot.request_id,
                                        snapshot.workflow_type,
                                        snapshot.queue,
                                        snapshot.sub_status,
                                        snapshot.risk_tier,
                                        snapshot.evidence_record_count,
                                        snapshot.ticket_path,
                                    );
                                }
                            }
                            break ExitCode::SUCCESS;
                        }
                    } else {
                        let initial = summaries
                            .iter()
                            .map(|summary| {
                                (
                                    summary.request_id.clone(),
                                    WatchState::from_summary(summary),
                                )
                            })
                            .collect();
                        baseline = Some(initial);
                    }
                }
                Err(error) => {
                    eprintln!("watch failed: {error}");
                    break ExitCode::FAILURE;
                }
            }

            if let Some(limit) = deadline
                && Instant::now() >= limit
            {
                if json_output {
                    println!(
                        "{}",
                        serde_json::json!({
                            "scope": "all",
                            "status": "timeout",
                            "timeout_secs": timeout_secs,
                        })
                    );
                } else {
                    eprintln!("watch --all timed out after {timeout_secs}s");
                }
                break ExitCode::from(TIMEOUT_EXIT_CODE);
            }

            tokio::time::sleep(poll_interval).await;
        };

        pool.close().await;
        exit
    })
}

#[cfg(test)]
mod tests {
    use super::{WatchState, should_wake, should_wake_factory_run};
    use ::runs::Queue;

    fn state(queue: Queue, sub_status: &str, count: i64) -> WatchState {
        WatchState {
            queue,
            sub_status: sub_status.to_owned(),
            evidence_record_count: count,
        }
    }

    #[test]
    fn default_mode_sleeps_while_in_flight_and_wakes_on_actionable_queues() {
        let in_flight = state(Queue::InFlight, "planning", 1);
        assert!(!should_wake(Some(&in_flight), &in_flight, false));

        for (queue, sub) in [
            (Queue::AwaitingRatification, "awaiting-prd-ratification"),
            (Queue::AwaitingRatification, "converged"),
            (Queue::Escalated, "merge-policy"),
            (Queue::Terminal, "completed"),
            (Queue::Terminal, "abandoned"),
        ] {
            let next = state(queue, sub, 2);
            assert!(
                should_wake(Some(&in_flight), &next, false),
                "{queue:?}/{sub} must wake"
            );
        }
    }

    #[test]
    fn wait_for_change_sleeps_until_queue_status_or_evidence_changes() {
        let initial = state(Queue::AwaitingRatification, "awaiting-prd-ratification", 1);
        assert!(!should_wake(Some(&initial), &initial, true));

        let moved_to_inflight = state(Queue::InFlight, "planning", 3);
        assert!(should_wake(Some(&initial), &moved_to_inflight, true));

        let new_evidence = state(Queue::AwaitingRatification, "awaiting-prd-ratification", 2);
        assert!(should_wake(Some(&initial), &new_evidence, true));
    }

    #[test]
    fn factory_wide_watch_ignores_unchanged_and_in_flight_and_wakes_on_actionable_changes() {
        let old_escalated = state(Queue::Escalated, "admission", 2);
        assert!(
            !should_wake_factory_run(Some(&old_escalated), &old_escalated, "execution.v1"),
            "unchanged historical escalation must not wake"
        );

        let new_in_flight = state(Queue::InFlight, "executing", 1);
        assert!(
            !should_wake_factory_run(None, &new_in_flight, "execution.v1"),
            "brand-new in-flight run must not wake"
        );

        let newly_escalated = state(Queue::Escalated, "admission", 2);
        assert!(
            should_wake_factory_run(Some(&new_in_flight), &newly_escalated, "execution.v1"),
            "transition to escalated must wake"
        );

        let brand_new_ratification = state(Queue::AwaitingRatification, "converged", 3);
        assert!(
            should_wake_factory_run(None, &brand_new_ratification, "plan.v1"),
            "new awaiting-ratification run must wake"
        );

        let completed_exec = state(Queue::Terminal, "merged", 5);
        assert!(
            !should_wake_factory_run(Some(&new_in_flight), &completed_exec, "execution.v1"),
            "normal execution merge does not need Foreman interruption"
        );

        let abandoned_exec = state(Queue::Terminal, "abandoned", 4);
        assert!(
            should_wake_factory_run(Some(&new_in_flight), &abandoned_exec, "execution.v1"),
            "abandoned run must wake"
        );

        let completed_program = state(Queue::Terminal, "completed", 10);
        assert!(
            should_wake_factory_run(Some(&new_in_flight), &completed_program, "program.v1"),
            "program completion must wake"
        );

        let pub_parked = state(Queue::InFlight, "publication-parked", 3);
        assert!(
            should_wake_factory_run(Some(&new_in_flight), &pub_parked, "plan"),
            "in-flight publication-parked must wake"
        );
    }
}
