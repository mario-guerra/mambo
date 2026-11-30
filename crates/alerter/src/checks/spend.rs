//! Daily-spend check (discovery §3): the current UTC day's
//! `reserved_usd + attributed_usd` — the exact quantity the SALSA-3-04
//! ceiling refuses against — compared to a warning fraction of the
//! configured ceiling from the versioned routing policy. The UTC day is
//! computed server-side, mirroring the ledger's own clock authority.

use std::path::Path;

use model_gateway::RoutingTable;
use serde_json::json;
use sqlx::{PgPool, Row};

use crate::state::Observation;

/// Fixed read-only spend query. `COALESCE` covers the no-row-yet day (the
/// first admission of a day creates the row).
const SPEND_SQL: &str = "SELECT COALESCE(\
         (SELECT reserved_usd + attributed_usd \
            FROM model_gateway_daily_spend \
           WHERE day = (now() AT TIME ZONE 'utc')::date), \
         0.0)::double precision AS spent_usd, \
       (now() AT TIME ZONE 'utc')::date::text AS utc_day";

/// One cycle's spend reading.
#[derive(Debug, Clone, PartialEq)]
pub struct SpendReading {
    pub spent_usd: f64,
    pub utc_day: String,
    pub ceiling_usd: f64,
}

/// Reads today's spend and the configured ceiling. The returned error
/// string is unredacted — the caller redacts before use.
///
/// # Errors
///
/// The formatted query or routing-policy failure (an unreadable routing
/// TOML surfaces here, as `check_failed:spend`).
pub async fn run(pool: &PgPool, routing_table_path: &Path) -> Result<SpendReading, String> {
    let ceiling_usd = RoutingTable::load(routing_table_path)
        .map_err(|error| format!("routing policy load failed: {error}"))?
        .daily_ceiling_usd();
    let row = sqlx::query(SPEND_SQL)
        .fetch_one(pool)
        .await
        .map_err(|error| format!("daily-spend query failed: {error}"))?;
    let spent_usd: f64 = row
        .try_get("spent_usd")
        .map_err(|error| format!("daily-spend row decode failed: {error}"))?;
    let utc_day: String = row
        .try_get("utc_day")
        .map_err(|error| format!("daily-spend row decode failed: {error}"))?;
    Ok(SpendReading {
        spent_usd,
        utc_day,
        ceiling_usd,
    })
}

/// Derives the `daily_spend_warning` observation: active when
/// `spent_usd >= warn_fraction × ceiling_usd` (fires before the hard stop).
#[must_use]
pub fn condition(reading: &SpendReading, warn_fraction: f64) -> (String, Observation) {
    let threshold = warn_fraction * reading.ceiling_usd;
    let observation = if reading.spent_usd >= threshold {
        Observation::Active(json!({
            "utc_day": reading.utc_day,
            "spent_usd": reading.spent_usd,
            "ceiling_usd": reading.ceiling_usd,
            "warn_fraction": warn_fraction,
        }))
    } else {
        Observation::Inactive
    };
    (crate::event::DAILY_SPEND_WARNING.to_owned(), observation)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reading(spent_usd: f64) -> SpendReading {
        SpendReading {
            spent_usd,
            utc_day: "2026-11-30".to_owned(),
            ceiling_usd: 50.0,
        }
    }

    #[test]
    fn below_the_warning_threshold_is_inactive() {
        let (key, observation) = condition(&reading(39.99), 0.8);
        assert_eq!(key, crate::event::DAILY_SPEND_WARNING);
        assert_eq!(observation, Observation::Inactive);
    }

    #[test]
    fn exactly_the_threshold_is_active_inclusive() {
        // 0.8 × 50.0 = 40.0 exactly representable in f64.
        let (_, observation) = condition(&reading(40.0), 0.8);
        let Observation::Active(detail) = observation else {
            panic!("expected active at the inclusive boundary");
        };
        assert_eq!(detail["utc_day"], "2026-11-30");
        assert_eq!(detail["spent_usd"], 40.0);
        assert_eq!(detail["ceiling_usd"], 50.0);
        assert_eq!(detail["warn_fraction"], 0.8);
    }

    #[test]
    fn above_the_threshold_is_active() {
        let (_, observation) = condition(&reading(49.5), 0.8);
        assert!(matches!(observation, Observation::Active(_)));
    }

    #[test]
    fn zero_spend_on_a_fresh_day_is_inactive() {
        let (_, observation) = condition(&reading(0.0), 0.8);
        assert_eq!(observation, Observation::Inactive);
    }

    #[test]
    fn spend_sql_is_select_only() {
        assert!(SPEND_SQL.starts_with("SELECT "));
        for forbidden in ["INSERT", "UPDATE", "DELETE", "CREATE", "ALTER", "DROP"] {
            assert!(!SPEND_SQL.to_uppercase().contains(forbidden));
        }
    }
}
