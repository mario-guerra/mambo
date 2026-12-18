//! Queue-state check over the frozen SALSA-3-17 runs read-model
//! (discovery §4). One `RunsStore::list(&RunsFilter::default())` per
//! cycle; all four queue conditions derive from that single result.
//! Depth thresholds use strict `>` semantics.

use runs::{Queue, RunSummary, RunsFilter, RunsStore, SubStatus};
use serde_json::json;
use sqlx::PgPool;

use crate::event::{
    QUEUE_AWAITING_RATIFICATION_DEPTH, QUEUE_ESCALATED, QUEUE_IN_FLIGHT_DEPTH, QUEUE_UNREADABLE,
};
use crate::state::Observation;

/// Most request ids carried in an alert payload.
const MAX_REQUEST_IDS: usize = 10;

/// Lists the full run universe once. The returned error string is
/// unredacted — the caller redacts before use.
///
/// # Errors
///
/// The formatted `RunsError` (`Database` and `Corrupt` both surface here;
/// malformed envelopes never error — they classify as unreadable).
pub async fn run(pool: &PgPool) -> Result<Vec<RunSummary>, String> {
    RunsStore::new(pool.clone())
        .list(&RunsFilter::default())
        .await
        .map_err(|error| format!("runs listing failed: {error}"))
}

fn capped_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    ids.take(MAX_REQUEST_IDS).collect()
}

/// Derives the four queue conditions from one listing.
#[must_use]
pub fn conditions(
    summaries: &[RunSummary],
    awaiting_ratification_max: u64,
    in_flight_max: u64,
) -> Vec<(String, Observation)> {
    let escalated: Vec<&str> = summaries
        .iter()
        .filter(|summary| summary.queue == Queue::Escalated)
        .map(|summary| summary.request_id.as_str())
        .collect();
    let unreadable: Vec<&str> = summaries
        .iter()
        .filter(|summary| summary.sub_status == SubStatus::Unreadable)
        .map(|summary| summary.request_id.as_str())
        .collect();
    let awaiting = summaries
        .iter()
        .filter(|summary| summary.queue == Queue::AwaitingRatification)
        .count() as u64;
    let in_flight = summaries
        .iter()
        .filter(|summary| summary.queue == Queue::InFlight)
        .count() as u64;

    vec![
        (
            QUEUE_ESCALATED.to_owned(),
            if escalated.is_empty() {
                Observation::Inactive
            } else {
                Observation::Active(json!({
                    "count": escalated.len(),
                    "request_ids": capped_ids(escalated.iter().copied()),
                }))
            },
        ),
        (
            QUEUE_UNREADABLE.to_owned(),
            if unreadable.is_empty() {
                Observation::Inactive
            } else {
                Observation::Active(json!({
                    "count": unreadable.len(),
                    "request_ids": capped_ids(unreadable.iter().copied()),
                }))
            },
        ),
        (
            QUEUE_AWAITING_RATIFICATION_DEPTH.to_owned(),
            if awaiting > awaiting_ratification_max {
                Observation::Active(json!({
                    "count": awaiting,
                    "max": awaiting_ratification_max,
                }))
            } else {
                Observation::Inactive
            },
        ),
        (
            QUEUE_IN_FLIGHT_DEPTH.to_owned(),
            if in_flight > in_flight_max {
                Observation::Active(json!({
                    "count": in_flight,
                    "max": in_flight_max,
                }))
            } else {
                Observation::Inactive
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};

    fn summary(request_id: &str, queue: Queue, sub_status: SubStatus) -> RunSummary {
        let at = Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap();
        RunSummary {
            request_id: request_id.to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: "test".to_owned(),
            ticket_path: "unknown".to_owned(),
            risk_tier: "T1".to_owned(),
            queue,
            sub_status,
            first_activity_at: at,
            last_activity_at: at,
            evidence_record_count: 1,
        }
    }

    fn observation_for<'a>(conditions: &'a [(String, Observation)], key: &str) -> &'a Observation {
        &conditions
            .iter()
            .find(|(condition, _)| condition == key)
            .expect("condition present")
            .1
    }

    #[test]
    fn healthy_queue_is_all_inactive() {
        let summaries = vec![summary("a", Queue::Terminal, SubStatus::Completed)];
        let conditions = conditions(&summaries, 5, 10);
        assert_eq!(conditions.len(), 4);
        for (key, observation) in &conditions {
            assert_eq!(observation, &Observation::Inactive, "{key}");
        }
    }

    #[test]
    fn any_escalated_run_activates_with_capped_request_ids() {
        let mut summaries: Vec<RunSummary> = (0..12)
            .map(|i| {
                summary(
                    &format!("esc-{i:02}"),
                    Queue::Escalated,
                    SubStatus::EscalationGate("budget".to_owned()),
                )
            })
            .collect();
        summaries.push(summary("ok", Queue::Terminal, SubStatus::Completed));
        let conditions = conditions(&summaries, 5, 10);
        let Observation::Active(detail) = observation_for(&conditions, QUEUE_ESCALATED) else {
            panic!("expected active");
        };
        assert_eq!(detail["count"], 12);
        assert_eq!(detail["request_ids"].as_array().unwrap().len(), 10);
    }

    #[test]
    fn unreadable_sub_status_activates_its_own_condition() {
        let summaries = vec![summary("bad", Queue::Escalated, SubStatus::Unreadable)];
        let conditions = conditions(&summaries, 5, 10);
        let Observation::Active(detail) = observation_for(&conditions, QUEUE_UNREADABLE) else {
            panic!("expected active");
        };
        assert_eq!(detail["request_ids"], serde_json::json!(["bad"]));
        // Unreadable runs are a subset of Escalated — both conditions fire.
        assert!(matches!(
            observation_for(&conditions, QUEUE_ESCALATED),
            Observation::Active(_)
        ));
    }

    #[test]
    fn depth_thresholds_are_strictly_greater_than() {
        let awaiting: Vec<RunSummary> = (0..5)
            .map(|i| {
                summary(
                    &format!("wait-{i}"),
                    Queue::AwaitingRatification,
                    SubStatus::Converged,
                )
            })
            .collect();
        // count == max: inactive.
        let at_limit = conditions(&awaiting, 5, 10);
        assert_eq!(
            observation_for(&at_limit, QUEUE_AWAITING_RATIFICATION_DEPTH),
            &Observation::Inactive
        );
        // count == max + 1: active.
        let mut over = awaiting.clone();
        over.push(summary(
            "wait-5",
            Queue::AwaitingRatification,
            SubStatus::Converged,
        ));
        let over_limit = conditions(&over, 5, 10);
        let Observation::Active(detail) =
            observation_for(&over_limit, QUEUE_AWAITING_RATIFICATION_DEPTH)
        else {
            panic!("expected active");
        };
        assert_eq!(detail["count"], 6);
        assert_eq!(detail["max"], 5);
    }

    #[test]
    fn in_flight_depth_uses_its_own_threshold() {
        let in_flight: Vec<RunSummary> = (0..3)
            .map(|i| summary(&format!("fly-{i}"), Queue::InFlight, SubStatus::Planning))
            .collect();
        let at_limit = conditions(&in_flight, 5, 3);
        assert_eq!(
            observation_for(&at_limit, QUEUE_IN_FLIGHT_DEPTH),
            &Observation::Inactive
        );
        let over_limit = conditions(&in_flight, 5, 2);
        assert!(matches!(
            observation_for(&over_limit, QUEUE_IN_FLIGHT_DEPTH),
            Observation::Active(_)
        ));
    }
}
