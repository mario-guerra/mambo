//! The versioned operator-facing alert event (`mambo-alert.v2`),
//! discovery §12.3. One compact JSON object per line; identical bytes for
//! the local sink and the webhook body. Serde field declaration order is
//! the stable wire key order — do not reorder fields.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The frozen schema identifier carried by every event.
pub const SCHEMA: &str = "mambo-alert.v2";

/// Condition keys (discovery §12.2).
pub const CHAIN_BROKEN: &str = "chain_broken";
pub const QUEUE_ESCALATED: &str = "queue_escalated";
pub const QUEUE_UNREADABLE: &str = "queue_unreadable";
pub const QUEUE_AWAITING_RATIFICATION_DEPTH: &str = "queue_awaiting_ratification_depth";
pub const QUEUE_IN_FLIGHT_DEPTH: &str = "queue_in_flight_depth";
pub const DAILY_SPEND_WARNING: &str = "daily_spend_warning";
pub const BACKUP_STALE: &str = "backup_stale";
pub const BACKUP_VERIFICATION_FAILED: &str = "backup_verification_failed";
pub const INVOCATION_FAILED: &str = "invocation_failed";
/// SALSA-3-26: a merge the engine performed was reverted.
pub const MERGE_REVERTED: &str = "merge_reverted";
/// SALSA-3-26: a merge record and its verdict record disagree.
pub const MERGE_VERDICT_INCONSISTENT: &str = "merge_verdict_inconsistent";
pub const CHECK_FAILED_CHAIN: &str = "check_failed:chain";
pub const CHECK_FAILED_QUEUE: &str = "check_failed:queue";
pub const CHECK_FAILED_SPEND: &str = "check_failed:spend";
pub const CHECK_FAILED_BACKUP: &str = "check_failed:backup";
pub const CHECK_FAILED_INVOCATIONS: &str = "check_failed:invocations";
pub const CHECK_FAILED_MERGE: &str = "check_failed:merge";

/// The event kind: fire on transition into alarm, remind while standing,
/// record recovery exactly once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Fired,
    Reminder,
    Recovered,
}

impl EventKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fired => "fired",
            Self::Reminder => "reminder",
            Self::Recovered => "recovered",
        }
    }
}

/// The owning check of a condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Check {
    Chain,
    Queue,
    Spend,
    Backup,
    Invocations,
    Merge,
}

impl Check {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chain => "chain",
            Self::Queue => "queue",
            Self::Spend => "spend",
            Self::Backup => "backup",
            Self::Invocations => "invocations",
            Self::Merge => "merge",
        }
    }
}

/// One alert event. Field order is the frozen `mambo-alert.v2` key order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertEvent {
    pub schema: String,
    pub kind: EventKind,
    pub condition: String,
    pub check: Check,
    pub at: DateTime<Utc>,
    pub detail: serde_json::Value,
}

impl AlertEvent {
    #[must_use]
    pub fn new(
        kind: EventKind,
        condition: &str,
        check: Check,
        at: DateTime<Utc>,
        detail: serde_json::Value,
    ) -> Self {
        Self {
            schema: SCHEMA.to_owned(),
            kind,
            condition: condition.to_owned(),
            check,
            at,
            detail,
        }
    }

    /// The compact single-line wire form shared byte-for-byte by the
    /// local sink, the webhook body, and the state journal's embedded
    /// event.
    #[must_use]
    pub fn to_line(&self) -> String {
        serde_json::to_string(self).expect("alert events are always serializable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use serde_json::json;

    #[test]
    fn golden_line_and_key_order_are_stable() {
        let at = Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap();
        let event = AlertEvent::new(
            EventKind::Fired,
            CHAIN_BROKEN,
            Check::Chain,
            at,
            json!({"seq": 7, "reason": "record_hash_mismatch"}),
        );
        assert_eq!(
            event.to_line(),
            "{\"schema\":\"mambo-alert.v2\",\"kind\":\"fired\",\
             \"condition\":\"chain_broken\",\"check\":\"chain\",\
             \"at\":\"2026-11-30T12:00:00Z\",\
             \"detail\":{\"reason\":\"record_hash_mismatch\",\"seq\":7}}"
        );
    }

    #[test]
    fn events_round_trip_through_serde() {
        let at = Utc.with_ymd_and_hms(2026, 11, 30, 12, 0, 0).unwrap();
        let event = AlertEvent::new(
            EventKind::Recovered,
            DAILY_SPEND_WARNING,
            Check::Spend,
            at,
            json!({"utc_day": "2026-11-30"}),
        );
        let back: AlertEvent = serde_json::from_str(&event.to_line()).unwrap();
        assert_eq!(back, event);
    }

    #[test]
    fn kinds_and_checks_spell_their_wire_strings() {
        assert_eq!(EventKind::Fired.as_str(), "fired");
        assert_eq!(EventKind::Reminder.as_str(), "reminder");
        assert_eq!(EventKind::Recovered.as_str(), "recovered");
        assert_eq!(Check::Chain.as_str(), "chain");
        assert_eq!(Check::Queue.as_str(), "queue");
        assert_eq!(Check::Spend.as_str(), "spend");
    }
}
