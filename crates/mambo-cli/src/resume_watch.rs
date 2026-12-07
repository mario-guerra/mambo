//! Resume-outcome visibility (MAMBO-5-05, gap #76).
//!
//! The escalation-resolve resume submits through a fire-and-forget ingress
//! `/send`: ingress acceptance proves nothing about the invocation, which
//! can complete-as-failed in milliseconds inside Restate (the gap-#76
//! incident: `[400] unknown field granted_review_loops` on a stale serving
//! build, invisible for 45+ minutes). After the send is accepted, the CLI
//! polls the invocation's status via Restate introspection (`POST
//! {admin}/query` over `sys_invocation`) for a short bounded window and
//! reports a terminal failure with the invocation id and error text; a
//! still-running invocation at window end keeps today's watch narration.
//! Narration only — the durable disposition record is never touched here.

use std::time::{Duration, Instant};

use serde_json::Value;
use uuid::Uuid;

/// The workflow service the escalation-resolve resume targets.
const RESUME_SERVICE: &str = "ExecutionResumeWorkflow";
/// The sole terminal `sys_invocation.status` on the pinned Restate 1.8.1
/// stack (shared with the kill flow's probe-verified observation).
const TERMINAL_STATUS: &str = "completed";
/// `sys_invocation.completion_result` value of a failed completion.
const COMPLETION_FAILURE: &str = "failure";
/// The bounded post-send watch window and its poll cadence. The incident
/// failure landed in 30 ms; ten seconds is generous without stalling the
/// operator when the resume genuinely runs long.
pub(crate) const WATCH_WINDOW: Duration = Duration::from_secs(10);
pub(crate) const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Consecutive introspection errors before the watch gives up early (an
/// unreachable admin API must not add a silent full-window stall).
const MAX_SOURCE_ERRORS: u32 = 3;

/// One `sys_invocation` row of the resume workflow, reduced to the fields
/// the outcome classification needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InvocationStatusRow {
    pub id: String,
    pub status: String,
    pub completion_result: Option<String>,
    pub completion_failure: Option<String>,
}

/// A terminal invocation failure observed within the watch window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TerminalFailure {
    pub invocation_id: String,
    pub error: String,
}

/// The introspection read the watch polls — stubbed in tests, HTTP against
/// the Restate admin API in production.
pub(crate) trait IntrospectionSource {
    async fn resume_invocations(
        &self,
        request_id: Uuid,
    ) -> Result<Vec<InvocationStatusRow>, String>;
}

/// Pure outcome classification: the first row that completed with a
/// failure result is the reported terminal failure.
pub(crate) fn terminal_failure(rows: &[InvocationStatusRow]) -> Option<TerminalFailure> {
    rows.iter()
        .find(|row| {
            row.status == TERMINAL_STATUS
                && row.completion_result.as_deref() == Some(COMPLETION_FAILURE)
        })
        .map(|row| TerminalFailure {
            invocation_id: row.id.clone(),
            error: row
                .completion_failure
                .clone()
                .unwrap_or_else(|| "(no error text recorded)".to_owned()),
        })
}

/// Bounded post-send watch: polls the source until a terminal failure is
/// observed, the window elapses, or the source errors repeatedly. `None`
/// means "not known to have failed" — the caller narrates exactly as
/// before this guard existed.
pub(crate) async fn watch_for_terminal_failure<S: IntrospectionSource>(
    source: &S,
    request_id: Uuid,
    window: Duration,
    poll_interval: Duration,
) -> Option<TerminalFailure> {
    let deadline = Instant::now() + window;
    let mut source_errors = 0_u32;
    loop {
        match source.resume_invocations(request_id).await {
            Ok(rows) => {
                source_errors = 0;
                if let Some(failure) = terminal_failure(&rows) {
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

/// Restate admin introspection over the CLI's existing `reqwest`
/// capability, mirroring the kill flow's probe-verified `/query` surface.
pub(crate) struct HttpIntrospectionSource {
    client: reqwest::Client,
    admin_url: String,
}

impl HttpIntrospectionSource {
    /// Builds the source against the admin URL the kill flow already uses
    /// (`MAMBO_RESTATE_ADMIN_URL`, default `http://127.0.0.1:9070`).
    pub(crate) fn from_env() -> Result<Self, String> {
        let admin_url = std::env::var(crate::kill::RESTATE_ADMIN_URL_ENV)
            .unwrap_or_else(|_| crate::kill::DEFAULT_RESTATE_ADMIN_URL.to_owned());
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .map_err(|error| format!("cannot build HTTP client: {error}"))?;
        Ok(Self {
            client,
            admin_url: admin_url.trim_end_matches('/').to_owned(),
        })
    }
}

impl IntrospectionSource for HttpIntrospectionSource {
    async fn resume_invocations(
        &self,
        request_id: Uuid,
    ) -> Result<Vec<InvocationStatusRow>, String> {
        // `request_id` is a validated UUID rendered by `Uuid::to_string`,
        // so the interpolation cannot carry SQL metacharacters.
        let query = format!(
            "SELECT id, status, completion_result, completion_failure FROM sys_invocation \
             WHERE target_service_name = '{RESUME_SERVICE}' \
             AND target_service_key = '{request_id}'"
        );
        let response = self
            .client
            .post(format!("{}/query", self.admin_url))
            .header("accept", "application/json")
            .json(&serde_json::json!({ "query": query }))
            .send()
            .await
            .map_err(|error| format!("Restate admin query failed: {error}"))?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|error| format!("Restate admin query body unreadable: {error}"))?;
        if !status.is_success() {
            return Err(format!("Restate admin query returned HTTP {status}"));
        }
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| format!("Restate admin query returned invalid JSON: {error}"))?;
        let rows = value
            .get("rows")
            .and_then(Value::as_array)
            .ok_or_else(|| "Restate admin query response has no rows array".to_owned())?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                Some(InvocationStatusRow {
                    id: row.get("id")?.as_str()?.to_owned(),
                    status: row.get("status")?.as_str()?.to_owned(),
                    completion_result: row
                        .get("completion_result")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    completion_failure: row
                        .get("completion_failure")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                })
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    fn running(id: &str) -> InvocationStatusRow {
        InvocationStatusRow {
            id: id.to_owned(),
            status: "running".to_owned(),
            completion_result: None,
            completion_failure: None,
        }
    }

    fn failed(id: &str, error: &str) -> InvocationStatusRow {
        InvocationStatusRow {
            id: id.to_owned(),
            status: "completed".to_owned(),
            completion_result: Some("failure".to_owned()),
            completion_failure: Some(error.to_owned()),
        }
    }

    fn succeeded(id: &str) -> InvocationStatusRow {
        InvocationStatusRow {
            id: id.to_owned(),
            status: "completed".to_owned(),
            completion_result: Some("success".to_owned()),
            completion_failure: None,
        }
    }

    /// Scripted introspection stub: each poll pops the next canned result.
    struct StubSource {
        script: Mutex<Vec<Result<Vec<InvocationStatusRow>, String>>>,
    }

    impl StubSource {
        fn new(script: Vec<Result<Vec<InvocationStatusRow>, String>>) -> Self {
            Self {
                script: Mutex::new(script),
            }
        }
    }

    impl IntrospectionSource for StubSource {
        async fn resume_invocations(
            &self,
            _request_id: Uuid,
        ) -> Result<Vec<InvocationStatusRow>, String> {
            let mut script = self.script.lock().expect("script lock");
            if script.is_empty() {
                Ok(vec![])
            } else {
                script.remove(0)
            }
        }
    }

    fn watch(source: &StubSource, window: Duration) -> Option<TerminalFailure> {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(watch_for_terminal_failure(
            source,
            Uuid::now_v7(),
            window,
            Duration::from_millis(1),
        ))
    }

    #[test]
    fn a_terminal_failure_is_reported_with_id_and_error_text() {
        // The incident shape: accepted by ingress, then completed-as-failed
        // in milliseconds with a terminal 400.
        let source = StubSource::new(vec![
            Ok(vec![running("inv-resume")]),
            Ok(vec![failed(
                "inv-resume",
                "[400] unknown field granted_review_loops",
            )]),
        ]);
        let failure = watch(&source, Duration::from_secs(1)).expect("terminal failure observed");
        assert_eq!(failure.invocation_id, "inv-resume");
        assert_eq!(failure.error, "[400] unknown field granted_review_loops");
    }

    #[test]
    fn a_still_running_invocation_at_window_end_is_not_a_failure() {
        let source = StubSource::new(vec![Ok(vec![running("inv-resume")])]);
        assert_eq!(watch(&source, Duration::ZERO), None);
    }

    #[test]
    fn a_successful_completion_is_not_a_failure() {
        let source = StubSource::new(vec![Ok(vec![succeeded("inv-resume")])]);
        assert_eq!(watch(&source, Duration::ZERO), None);
    }

    #[test]
    fn repeated_source_errors_end_the_watch_without_a_false_report() {
        let source = StubSource::new(vec![
            Err("admin unreachable".to_owned()),
            Err("admin unreachable".to_owned()),
            Err("admin unreachable".to_owned()),
        ]);
        assert_eq!(watch(&source, Duration::from_secs(30)), None);
    }

    #[test]
    fn classification_ignores_other_rows_and_missing_error_text() {
        let rows = vec![
            running("inv-a"),
            succeeded("inv-b"),
            InvocationStatusRow {
                id: "inv-c".to_owned(),
                status: "completed".to_owned(),
                completion_result: Some("failure".to_owned()),
                completion_failure: None,
            },
        ];
        let failure = terminal_failure(&rows).expect("failure row found");
        assert_eq!(failure.invocation_id, "inv-c");
        assert_eq!(failure.error, "(no error text recorded)");
        assert_eq!(terminal_failure(&[running("inv-a")]), None);
    }
}
