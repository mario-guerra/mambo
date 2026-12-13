//! Resume-outcome visibility (MAMBO-5-05, gap #76), over the run-state
//! table (ADR-0014 §S2).
//!
//! The escalation-resolve resume is a fire-and-forget enqueue: a
//! successful insert proves nothing about the run, which the engine's
//! resume loop can pick up and park in milliseconds (the gap-#76 incident
//! class: a terminal deserialization failure invisible for 45+ minutes).
//! After the enqueue, the CLI polls the run row for a short bounded window
//! and reports a parked run with its run key and recorded error; a run
//! still pending or in flight at window end keeps today's watch narration.
//! Narration only — the durable disposition record is never touched here.

use std::time::{Duration, Instant};

use run_state::{RunStateStore, RunStatus};

/// The bounded post-enqueue watch window and its poll cadence. The
/// incident class fails within the engine's first derivation attempt; ten
/// seconds is generous without stalling the operator when the resume
/// genuinely runs long.
pub(crate) const WATCH_WINDOW: Duration = Duration::from_secs(10);
pub(crate) const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Consecutive read errors before the watch gives up early (an unreachable
/// database must not add a silent full-window stall).
const MAX_SOURCE_ERRORS: u32 = 3;

/// One run-state row, reduced to the fields the outcome classification
/// needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunSnapshot {
    pub status: RunStatus,
    pub last_error: Option<String>,
}

/// A parked resume run observed within the watch window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunFailure {
    pub run_key: String,
    pub error: String,
}

/// The run-row read the watch polls — stubbed in tests, the run-state
/// store in production.
pub(crate) trait RunSource {
    async fn resume_run(&self, run_key: &str) -> Result<Option<RunSnapshot>, String>;
}

impl RunSource for RunStateStore {
    async fn resume_run(&self, run_key: &str) -> Result<Option<RunSnapshot>, String> {
        Ok(self
            .find(run_key)
            .await
            .map_err(|error| format!("run-state read failed: {error}"))?
            .map(|row| RunSnapshot {
                status: row.status,
                last_error: row.last_error,
            }))
    }
}

/// Pure outcome classification: a parked run is the reported failure —
/// the engine exhausted its attempts (or an operator intervened) and
/// recorded why in `last_error`.
pub(crate) fn parked_failure(run_key: &str, snapshot: Option<&RunSnapshot>) -> Option<RunFailure> {
    snapshot
        .filter(|snapshot| snapshot.status == RunStatus::Parked)
        .map(|snapshot| RunFailure {
            run_key: run_key.to_owned(),
            error: snapshot
                .last_error
                .clone()
                .unwrap_or_else(|| "(no error text recorded)".to_owned()),
        })
}

/// Bounded post-enqueue watch: polls the source until the run parks, the
/// window elapses, or the source errors repeatedly. `None` means "not
/// known to have failed" — the caller narrates exactly as before this
/// guard existed.
pub(crate) async fn watch_for_parked_run<S: RunSource>(
    source: &S,
    run_key: &str,
    window: Duration,
    poll_interval: Duration,
) -> Option<RunFailure> {
    let deadline = Instant::now() + window;
    let mut source_errors = 0_u32;
    loop {
        match source.resume_run(run_key).await {
            Ok(snapshot) => {
                source_errors = 0;
                if let Some(failure) = parked_failure(run_key, snapshot.as_ref()) {
                    return Some(failure);
                }
            }
            Err(_) => {
                source_errors += 1;
                if source_errors >= MAX_SOURCE_ERRORS {
                    return None;
                }
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(poll_interval).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn in_flight() -> RunSnapshot {
        RunSnapshot {
            status: RunStatus::InFlight,
            last_error: None,
        }
    }

    fn parked(error: Option<&str>) -> RunSnapshot {
        RunSnapshot {
            status: RunStatus::Parked,
            last_error: error.map(str::to_owned),
        }
    }

    fn terminal() -> RunSnapshot {
        RunSnapshot {
            status: RunStatus::Terminal,
            last_error: None,
        }
    }

    /// Scripted run-source stub: each poll pops the next canned result.
    struct StubSource {
        script: Mutex<Vec<Result<Option<RunSnapshot>, String>>>,
    }

    impl StubSource {
        fn new(script: Vec<Result<Option<RunSnapshot>, String>>) -> Self {
            Self {
                script: Mutex::new(script),
            }
        }
    }

    impl RunSource for StubSource {
        async fn resume_run(&self, _run_key: &str) -> Result<Option<RunSnapshot>, String> {
            let mut script = self.script.lock().expect("script lock");
            if script.is_empty() {
                Ok(None)
            } else {
                script.remove(0)
            }
        }
    }

    fn watch(source: &StubSource, window: Duration) -> Option<RunFailure> {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(watch_for_parked_run(
            source,
            "resume-run-key",
            window,
            Duration::from_millis(1),
        ))
    }

    #[test]
    fn a_parked_run_is_reported_with_key_and_error_text() {
        // The incident shape: enqueued cleanly, then parked by the engine
        // in milliseconds with a terminal deserialization error.
        let source = StubSource::new(vec![
            Ok(Some(in_flight())),
            Ok(Some(parked(Some(
                "invalid execution-resume payload: unknown field granted_review_loops",
            )))),
        ]);
        let failure = watch(&source, Duration::from_secs(1)).expect("parked run observed");
        assert_eq!(failure.run_key, "resume-run-key");
        assert_eq!(
            failure.error,
            "invalid execution-resume payload: unknown field granted_review_loops"
        );
    }

    #[test]
    fn a_still_in_flight_run_at_window_end_is_not_a_failure() {
        let source = StubSource::new(vec![Ok(Some(in_flight()))]);
        assert_eq!(watch(&source, Duration::ZERO), None);
    }

    #[test]
    fn a_terminal_run_is_not_a_failure() {
        let source = StubSource::new(vec![Ok(Some(terminal()))]);
        assert_eq!(watch(&source, Duration::ZERO), None);
    }

    #[test]
    fn repeated_source_errors_end_the_watch_without_a_false_report() {
        let source = StubSource::new(vec![
            Err("database unreachable".to_owned()),
            Err("database unreachable".to_owned()),
            Err("database unreachable".to_owned()),
        ]);
        assert_eq!(watch(&source, Duration::from_secs(30)), None);
    }

    #[test]
    fn classification_tolerates_a_missing_row_and_missing_error_text() {
        assert_eq!(parked_failure("key", None), None);
        assert_eq!(parked_failure("key", Some(&in_flight())), None);
        let failure = parked_failure("key", Some(&parked(None))).expect("parked is a failure");
        assert_eq!(failure.error, "(no error text recorded)");
    }
}
