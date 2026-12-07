//! Failed-invocation check (MAMBO-5-05, gap #76): terminal failed
//! invocations on factory workflow services become an alert instead of
//! durable-but-invisible Restate state. The gap-#76 incident — a resume
//! invocation that completed-as-failed in 30 ms on a stale endpoint —
//! was visible only through manual Restate introspection; this check
//! reads the same introspection surface (`POST {admin}/query` over
//! `sys_invocation`) once per cycle, so a failure that slips past the
//! CLI's bounded watch window still surfaces within one alerter cycle.
//!
//! Read-only: the check issues one SQL-over-HTTP introspection query and
//! writes nothing anywhere.

use serde_json::{Value, json};

use crate::state::Observation;

/// The factory workflow services whose terminal failures alert. Stage and
/// utility services surface through their owning workflow; retrofitting
/// coverage beyond ingress-submitted workflow shapes is out of scope
/// (MAMBO-5-05 §4).
pub const FACTORY_WORKFLOW_SERVICES: [&str; 6] = [
    "PlanWorkflow",
    "PlanResumeWorkflow",
    "ProgramWorkflow",
    "ProgramDecompositionWorkflow",
    "ExecutionWorkflow",
    "ExecutionResumeWorkflow",
];

/// How many failed invocations the alert detail enumerates; the count is
/// always exact.
const DETAIL_LIMIT: usize = 10;

/// Bounds one error text in the alert detail.
const ERROR_LIMIT: usize = 240;

/// One terminal failed invocation on a factory workflow service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedInvocation {
    pub id: String,
    pub service: String,
    pub service_key: Option<String>,
    pub error: Option<String>,
}

/// Queries Restate introspection for terminal failed invocations on the
/// factory workflow services. The returned error string is unredacted —
/// the caller redacts before use.
///
/// # Errors
///
/// An unreachable admin API, a non-success status, or an unparseable
/// response (all surface as `check_failed:invocations`).
pub async fn run(
    client: &reqwest::Client,
    admin_url: &str,
) -> Result<Vec<FailedInvocation>, String> {
    let services = FACTORY_WORKFLOW_SERVICES
        .iter()
        .map(|service| format!("'{service}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let query = format!(
        "SELECT id, target_service_name, target_service_key, completion_failure \
         FROM sys_invocation \
         WHERE status = 'completed' AND completion_result = 'failure' \
         AND target_service_name IN ({services})"
    );
    let response = client
        .post(format!("{}/query", admin_url.trim_end_matches('/')))
        .header("accept", "application/json")
        .json(&json!({ "query": query }))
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
    parse_rows(rows)
}

/// Decodes `sys_invocation` rows into failed-invocation records (the
/// testable core of [`run`]).
///
/// # Errors
///
/// A row without a string `id` or `target_service_name`.
pub fn parse_rows(rows: &[Value]) -> Result<Vec<FailedInvocation>, String> {
    rows.iter()
        .map(|row| {
            let field = |name: &str| {
                row.get(name)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| format!("sys_invocation row lacks a string {name}"))
            };
            Ok(FailedInvocation {
                id: field("id")?,
                service: field("target_service_name")?,
                service_key: row
                    .get("target_service_key")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                error: row
                    .get("completion_failure")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect()
}

/// Derives the `invocation_failed` observation: active with an exact
/// count and a bounded enumeration while any terminal failed invocation
/// exists on a factory workflow service, inactive otherwise.
#[must_use]
pub fn condition(failed: &[FailedInvocation]) -> (String, Observation) {
    let observation = if failed.is_empty() {
        Observation::Inactive
    } else {
        let invocations: Vec<Value> = failed
            .iter()
            .take(DETAIL_LIMIT)
            .map(|invocation| {
                json!({
                    "id": invocation.id,
                    "service": invocation.service,
                    "service_key": invocation.service_key,
                    "error": invocation.error.as_deref().map(truncated),
                })
            })
            .collect();
        Observation::Active(json!({
            "count": failed.len(),
            "invocations": invocations,
        }))
    };
    (crate::event::INVOCATION_FAILED.to_owned(), observation)
}

/// Bounds one error text so server failures never flood the alert detail.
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

    fn failed_row(id: &str, service: &str, error: &str) -> Value {
        json!({
            "id": id,
            "target_service_name": service,
            "target_service_key": "01900000-0000-7000-8000-000000000001",
            "completion_failure": error,
        })
    }

    #[test]
    fn fixture_rows_decode_into_failed_invocations() {
        // The gap-#76 incident row shape.
        let rows = vec![failed_row(
            "inv_1lXAwDLjuOzu0XDrhfZCHzIuTTQO5EKQUC",
            "ExecutionResumeWorkflow",
            "[400] unknown field granted_review_loops",
        )];
        let decoded = parse_rows(&rows).expect("rows decode");
        assert_eq!(decoded.len(), 1);
        assert_eq!(decoded[0].id, "inv_1lXAwDLjuOzu0XDrhfZCHzIuTTQO5EKQUC");
        assert_eq!(decoded[0].service, "ExecutionResumeWorkflow");
        assert_eq!(
            decoded[0].error.as_deref(),
            Some("[400] unknown field granted_review_loops")
        );
    }

    #[test]
    fn a_row_without_an_id_is_a_check_error() {
        let rows = vec![json!({"target_service_name": "PlanWorkflow"})];
        let error = parse_rows(&rows).unwrap_err();
        assert!(error.contains("lacks a string id"), "{error}");
    }

    #[test]
    fn a_terminal_failed_invocation_raises_the_condition_with_detail() {
        let rows = vec![failed_row(
            "inv-dead",
            "ExecutionResumeWorkflow",
            "[400] unknown field granted_review_loops",
        )];
        let failed = parse_rows(&rows).expect("rows decode");
        let (condition_key, observation) = condition(&failed);
        assert_eq!(condition_key, crate::event::INVOCATION_FAILED);
        let Observation::Active(detail) = observation else {
            panic!("expected invocation_failed active");
        };
        assert_eq!(detail["count"], 1);
        assert_eq!(detail["invocations"][0]["id"], "inv-dead");
        assert_eq!(
            detail["invocations"][0]["service"],
            "ExecutionResumeWorkflow"
        );
        assert_eq!(
            detail["invocations"][0]["error"],
            "[400] unknown field granted_review_loops"
        );
    }

    #[test]
    fn no_failed_invocations_is_quiet() {
        assert_eq!(condition(&[]).1, Observation::Inactive);
    }

    #[test]
    fn the_detail_is_bounded_while_the_count_stays_exact() {
        let failed: Vec<FailedInvocation> = (0..25)
            .map(|index| FailedInvocation {
                id: format!("inv-{index}"),
                service: "PlanWorkflow".to_owned(),
                service_key: None,
                error: Some("e".repeat(1000)),
            })
            .collect();
        let (_, observation) = condition(&failed);
        let Observation::Active(detail) = observation else {
            panic!("expected invocation_failed active");
        };
        assert_eq!(detail["count"], 25);
        assert_eq!(detail["invocations"].as_array().map(Vec::len), Some(10));
        let first_error = detail["invocations"][0]["error"]
            .as_str()
            .expect("error text");
        assert!(first_error.chars().count() <= 241, "bounded error text");
    }

    #[test]
    fn the_service_list_names_exactly_the_factory_workflows() {
        assert_eq!(
            FACTORY_WORKFLOW_SERVICES,
            [
                "PlanWorkflow",
                "PlanResumeWorkflow",
                "ProgramWorkflow",
                "ProgramDecompositionWorkflow",
                "ExecutionWorkflow",
                "ExecutionResumeWorkflow",
            ]
        );
    }
}
