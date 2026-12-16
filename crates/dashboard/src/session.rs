//! Read-only per-session operator view (MAMBO-V2-07).
//!
//! Measures are deliberately parsed as an open vocabulary: wave-1 stages may
//! not have emitted every v2 measure yet, so absence is displayed explicitly.

use askama::Template;
use serde_json::Value;
use sqlx::{PgPool, Row};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ClauseStatus {
    pub id: String,
    pub attempt: String,
    pub result: String,
    pub retries: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionView {
    pub session_id: String,
    pub stage: String,
    pub phase: String,
    pub verify_holds: String,
    pub review_holds: String,
    pub qa_rounds: String,
    pub fix_provenance: String,
    pub budget_consumed: String,
    pub budget_envelope: String,
    pub grants: Vec<String>,
    pub clauses: Vec<ClauseStatus>,
    pub park_state: String,
    pub park_reason: String,
}

#[derive(Template)]
#[template(path = "session.html")]
pub(crate) struct SessionTemplate {
    pub depths: super::QueueDepths,
    pub view: SessionView,
}

impl SessionView {
    pub(crate) fn from_measures(
        session_id: impl Into<String>,
        active_stage: Option<&str>,
        measures: &[String],
        park_state: Option<&str>,
        park_reason: Option<&str>,
    ) -> Self {
        let get = |prefix: &str| {
            measures
                .iter()
                .rev()
                .find_map(|m| m.strip_prefix(prefix).map(str::to_owned))
                .unwrap_or_else(|| "not yet recorded".to_owned())
        };
        let mut clauses = Vec::new();
        for measure in measures {
            let Some(rest) = measure.strip_prefix("bar.clause.") else {
                continue;
            };
            let Some((id, value)) = rest.split_once(":test-attempt-") else {
                continue;
            };
            let Some((attempt, result)) = value.split_once('=') else {
                continue;
            };
            let (result, retries) = match result.split_once("(retries=") {
                Some((result, retries)) => {
                    (result.to_owned(), retries.trim_end_matches(')').to_owned())
                }
                None => (result.to_owned(), "not yet recorded".to_owned()),
            };
            clauses.push(ClauseStatus {
                id: id.to_owned(),
                attempt: attempt.to_owned(),
                result,
                retries,
            });
        }
        clauses.sort_by(|a, b| a.id.cmp(&b.id).then(a.attempt.cmp(&b.attempt)));
        let grants = measures
            .iter()
            .filter_map(|m| m.strip_prefix("budget.grant=").map(str::to_owned))
            .collect();
        Self {
            session_id: session_id.into(),
            stage: active_stage.unwrap_or("not yet recorded").to_owned(),
            phase: get("session.phase="),
            verify_holds: get("verify.holds="),
            review_holds: get("review.holds="),
            qa_rounds: get("qa.rounds="),
            fix_provenance: get("fix.provenance="),
            budget_consumed: get("budget.consumed="),
            budget_envelope: get("budget.sub-envelope="),
            grants,
            clauses,
            park_state: park_state
                .unwrap_or("not parked / not yet recorded")
                .to_owned(),
            park_reason: park_reason.unwrap_or("not yet recorded").to_owned(),
        }
    }
}

/// Loads one request's newest envelope measures and current durable operation.
pub(crate) async fn load(pool: &PgPool, request_id: &str) -> Result<SessionView, sqlx::Error> {
    let envelope = sqlx::query("SELECT envelope FROM evidence_records WHERE request_id = $1::uuid ORDER BY seq DESC LIMIT 1")
        .bind(request_id).fetch_optional(pool).await?;
    let (measures, session_id, park_state, park_reason) = envelope.map_or_else(
        || (Vec::new(), request_id.to_owned(), None, None),
        |row| parse_envelope(row.try_get::<Vec<u8>, _>("envelope").ok().as_deref()),
    );
    let operation = sqlx::query("SELECT stage_name FROM execution_operations WHERE request_id = $1::uuid ORDER BY created_at DESC LIMIT 1")
        .bind(request_id).fetch_optional(pool).await?;
    let stage = operation.and_then(|row| row.try_get::<String, _>("stage_name").ok());
    Ok(SessionView::from_measures(
        session_id,
        stage.as_deref(),
        &measures,
        park_state.as_deref(),
        park_reason.as_deref(),
    ))
}

fn parse_envelope(bytes: Option<&[u8]>) -> (Vec<String>, String, Option<String>, Option<String>) {
    let Some(bytes) = bytes else {
        return (Vec::new(), "not yet recorded".to_owned(), None, None);
    };
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return (
            Vec::new(),
            "not yet recorded".to_owned(),
            Some("unreadable evidence".to_owned()),
            Some("envelope could not be decoded".to_owned()),
        );
    };
    let measures: Vec<String> = value
        .pointer("/outcome/measures")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let session_id = measures
        .iter()
        .find_map(|m| m.strip_prefix("session.id=").map(str::to_owned))
        .unwrap_or_else(|| "not yet recorded".to_owned());
    let outcome = value.get("outcome");
    let status = outcome
        .and_then(|o| o.get("status"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let escalation = outcome.and_then(|o| o.get("escalation"));
    let reason = escalation
        .and_then(|e| e.get("defects"))
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_str)
        .map(str::to_owned);
    (measures, session_id, status, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_complete_session_and_explicit_missing_values() {
        let measures = vec![
            "session.id=feature-7".to_owned(),
            "session.phase=qa".to_owned(),
            "verify.holds=2".to_owned(),
            "review.holds=1".to_owned(),
            "qa.rounds=3".to_owned(),
            "fix.provenance=verify".to_owned(),
            "budget.consumed=$12.40".to_owned(),
            "budget.sub-envelope=$20.00".to_owned(),
            "budget.grant=$5.00".to_owned(),
            "bar.clause.auth:test-attempt-2=pass(retries=1)".to_owned(),
        ];
        let view = SessionView::from_measures(
            "feature-7",
            Some("test"),
            &measures,
            Some("parked"),
            Some("awaiting review"),
        );
        let html = SessionTemplate {
            depths: crate::QueueDepths {
                in_flight: 0,
                awaiting_ratification: 0,
                escalated: 0,
                terminal: 0,
            },
            view,
        }
        .render()
        .unwrap();
        assert!(
            html.contains("test")
                && html.contains("2")
                && html.contains("$12.40")
                && html.contains("auth")
                && html.contains("parked")
        );
        let missing = SessionView::from_measures("feature-8", None, &[], None, None);
        let html = SessionTemplate {
            depths: crate::QueueDepths {
                in_flight: 0,
                awaiting_ratification: 0,
                escalated: 0,
                terminal: 0,
            },
            view: missing,
        }
        .render()
        .unwrap();
        assert!(html.matches("not yet recorded").count() >= 5);
    }
}
