//! SALSA-3-04: durable factory-wide daily spend ledger.
//!
//! One row per UTC calendar day accumulates `reserved_usd` (admission-time
//! reservations: expected-case cost x safety factor) and `attributed_usd`
//! (reconciled metered spend). Admission is refused once the day's total
//! would exceed the configured ceiling. The check-and-increment is a single
//! conditional statement, so concurrent admissions can never jointly
//! overshoot. Reservations stand until reconciliation; a reservation whose
//! session never attributes (crash, abandonment) stays on the day's ledger
//! and releases only at UTC day rollover — fail-closed by design.

use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::Mutex as StdMutex,
    time::{SystemTime, UNIX_EPOCH},
};

use tokio::sync::Mutex;
use tokio_postgres::Client;

use crate::GatewayError;

pub type LedgerFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, GatewayError>> + Send + 'a>>;

/// Outcome of one admission-time reservation attempt. Both arms carry the
/// ledger's authoritative UTC day so refusal telemetry can cite it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReserveOutcome {
    Admitted { utc_day: String },
    CeilingReached { utc_day: String },
}

/// Durable UTC-day spend ledger consulted at the admission seam.
///
/// `reserve` atomically adds `charge_usd` to today's reservations unless
/// the day's `reserved_usd + attributed_usd + charge_usd` would exceed
/// `ceiling_usd`. `reconcile` moves a finished session's actual metered
/// cost into `attributed_usd` while releasing `release_usd` of its standing
/// reservation. Persistence failures surface as errors: the caller must
/// refuse admission (fail closed), never assume capacity.
pub trait DailySpendLedger: Send + Sync {
    fn reserve(&self, charge_usd: f64, ceiling_usd: f64) -> LedgerFuture<'_, ReserveOutcome>;
    fn reconcile(&self, attributed_usd: f64, release_usd: f64) -> LedgerFuture<'_, ()>;
}

/// Postgres-backed ledger over the `model_gateway_daily_spend` table
/// (migration 0002). The UTC day is computed server-side so every gateway
/// process shares one clock authority.
#[derive(Debug)]
pub struct PostgresDailySpendLedger {
    client: Mutex<Client>,
}

impl PostgresDailySpendLedger {
    pub fn new(client: Client) -> Self {
        Self {
            client: Mutex::new(client),
        }
    }
}

/// Single-statement conditional upsert: the INSERT arm admits the first
/// reservation of the day only if it fits the ceiling on its own; the
/// conflict arm re-reads the current row under the row lock and increments
/// only while the new total still fits. The data-modifying CTE makes the
/// admitted/refused distinction and the authoritative UTC day come back in
/// one round trip.
const RESERVE_SQL: &str = "WITH attempt AS ( \
     INSERT INTO model_gateway_daily_spend (day, reserved_usd, attributed_usd) \
     SELECT (now() AT TIME ZONE 'utc')::date, $1::double precision, 0 \
     WHERE $1 <= $2 \
     ON CONFLICT (day) DO UPDATE \
       SET reserved_usd = model_gateway_daily_spend.reserved_usd + EXCLUDED.reserved_usd, \
           updated_at = CURRENT_TIMESTAMP \
       WHERE model_gateway_daily_spend.reserved_usd \
             + model_gateway_daily_spend.attributed_usd \
             + EXCLUDED.reserved_usd <= $2 \
     RETURNING day \
   ) \
   SELECT (now() AT TIME ZONE 'utc')::date::text AS utc_day, \
          EXISTS(SELECT 1 FROM attempt) AS admitted";

/// Reconciliation adds the actual metered cost to `attributed_usd` and
/// releases the matching slice of the standing reservation. GREATEST guards
/// the CHECK constraint across UTC rollover: a session admitted yesterday
/// reconciles into today's row, where no matching reservation exists — the
/// stranded reservation stays on yesterday's closed ledger (fail-closed).
const RECONCILE_SQL: &str = "INSERT INTO model_gateway_daily_spend \
     (day, reserved_usd, attributed_usd) \
   VALUES ((now() AT TIME ZONE 'utc')::date, 0, $1::double precision) \
   ON CONFLICT (day) DO UPDATE \
     SET attributed_usd = model_gateway_daily_spend.attributed_usd + EXCLUDED.attributed_usd, \
         reserved_usd = GREATEST(model_gateway_daily_spend.reserved_usd - $2, 0), \
         updated_at = CURRENT_TIMESTAMP";

impl DailySpendLedger for PostgresDailySpendLedger {
    fn reserve(&self, charge_usd: f64, ceiling_usd: f64) -> LedgerFuture<'_, ReserveOutcome> {
        Box::pin(async move {
            let mut client = self.client.lock().await;
            let transaction = client
                .transaction()
                .await
                .map_err(|error| GatewayError::Ledger(error.to_string()))?;
            let row = transaction
                .query_one(RESERVE_SQL, &[&charge_usd, &ceiling_usd])
                .await
                .map_err(|error| GatewayError::Ledger(error.to_string()))?;
            let utc_day: String = row.get("utc_day");
            let admitted: bool = row.get("admitted");
            transaction
                .commit()
                .await
                .map_err(|error| GatewayError::Ledger(error.to_string()))?;
            Ok(if admitted {
                ReserveOutcome::Admitted { utc_day }
            } else {
                ReserveOutcome::CeilingReached { utc_day }
            })
        })
    }

    fn reconcile(&self, attributed_usd: f64, release_usd: f64) -> LedgerFuture<'_, ()> {
        Box::pin(async move {
            let mut client = self.client.lock().await;
            let transaction = client
                .transaction()
                .await
                .map_err(|error| GatewayError::Ledger(error.to_string()))?;
            transaction
                .execute(RECONCILE_SQL, &[&attributed_usd, &release_usd])
                .await
                .map_err(|error| GatewayError::Ledger(error.to_string()))?;
            transaction
                .commit()
                .await
                .map_err(|error| GatewayError::Ledger(error.to_string()))
        })
    }
}

/// Process-local ledger with the same admission semantics as the Postgres
/// implementation. NOT durable: it exists for tests and mock-integration
/// harnesses that must not require a database. Production wiring must use
/// [`PostgresDailySpendLedger`].
pub struct InMemoryDailySpendLedger {
    state: StdMutex<BTreeMap<String, DayEntry>>,
    day_source: Box<dyn Fn() -> String + Send + Sync>,
}

#[derive(Debug, Default, Clone, Copy)]
struct DayEntry {
    reserved_usd: f64,
    attributed_usd: f64,
}

impl Default for InMemoryDailySpendLedger {
    fn default() -> Self {
        Self::with_day_source(Box::new(current_utc_day))
    }
}

impl InMemoryDailySpendLedger {
    /// Injectable day source for rollover tests; production-equivalent
    /// behavior uses [`Default`], which reads the system UTC date.
    pub fn with_day_source(day_source: Box<dyn Fn() -> String + Send + Sync>) -> Self {
        Self {
            state: StdMutex::new(BTreeMap::new()),
            day_source,
        }
    }

    /// Today's `(reserved_usd, attributed_usd)` pair, for test assertions.
    pub fn today(&self) -> (f64, f64) {
        let day = (self.day_source)();
        let state = self.state.lock().expect("ledger state lock");
        let entry = state.get(&day).copied().unwrap_or_default();
        (entry.reserved_usd, entry.attributed_usd)
    }
}

impl DailySpendLedger for InMemoryDailySpendLedger {
    fn reserve(&self, charge_usd: f64, ceiling_usd: f64) -> LedgerFuture<'_, ReserveOutcome> {
        Box::pin(async move {
            let utc_day = (self.day_source)();
            let mut state = self.state.lock().expect("ledger state lock");
            let entry = state.entry(utc_day.clone()).or_default();
            if entry.reserved_usd + entry.attributed_usd + charge_usd <= ceiling_usd {
                entry.reserved_usd += charge_usd;
                Ok(ReserveOutcome::Admitted { utc_day })
            } else {
                Ok(ReserveOutcome::CeilingReached { utc_day })
            }
        })
    }

    fn reconcile(&self, attributed_usd: f64, release_usd: f64) -> LedgerFuture<'_, ()> {
        Box::pin(async move {
            let utc_day = (self.day_source)();
            let mut state = self.state.lock().expect("ledger state lock");
            let entry = state.entry(utc_day).or_default();
            entry.attributed_usd += attributed_usd;
            entry.reserved_usd = (entry.reserved_usd - release_usd).max(0.0);
            Ok(())
        })
    }
}

/// Current UTC calendar day as `YYYY-MM-DD`, from the system clock. Civil
/// date from the UNIX epoch day count (Howard Hinnant's algorithm): no
/// calendar dependency, matching the no-new-dependencies constraint.
fn current_utc_day() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after the UNIX epoch")
        .as_secs();
    let days = i64::try_from(secs / 86_400).expect("day count fits i64");
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).expect("day of month");
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).expect("month");
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;

    fn run<T>(future: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("test runtime")
            .block_on(future)
    }

    #[test]
    fn civil_from_days_matches_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1));
        assert_eq!(civil_from_days(19_782), (2024, 2, 29));
        assert_eq!(civil_from_days(20_789), (2026, 12, 2));
    }

    #[test]
    fn current_utc_day_is_iso_formatted() {
        let day = current_utc_day();
        assert_eq!(day.len(), 10);
        assert_eq!(day.as_bytes()[4], b'-');
        assert_eq!(day.as_bytes()[7], b'-');
    }

    #[test]
    fn reserve_admits_under_the_ceiling_and_refuses_at_it() {
        let ledger = InMemoryDailySpendLedger::default();
        let first = run(ledger.reserve(30.0, 50.0)).expect("reserve");
        assert!(matches!(first, ReserveOutcome::Admitted { .. }));
        // 30 + 30 > 50: the ceiling refuses without consuming capacity.
        let second = run(ledger.reserve(30.0, 50.0)).expect("reserve");
        assert!(matches!(second, ReserveOutcome::CeilingReached { .. }));
        assert_eq!(ledger.today(), (30.0, 0.0));
        // A smaller reservation that still fits is admitted afterwards.
        let third = run(ledger.reserve(20.0, 50.0)).expect("reserve");
        assert!(matches!(third, ReserveOutcome::Admitted { .. }));
        assert_eq!(ledger.today(), (50.0, 0.0));
    }

    #[test]
    fn reconcile_moves_reservation_into_attributed_spend() {
        let ledger = InMemoryDailySpendLedger::default();
        run(ledger.reserve(10.0, 50.0)).expect("reserve");
        run(ledger.reconcile(4.0, 10.0)).expect("reconcile");
        assert_eq!(ledger.today(), (0.0, 4.0));
        // Attributed spend keeps counting against the ceiling.
        let refused = run(ledger.reserve(47.0, 50.0)).expect("reserve");
        assert!(matches!(refused, ReserveOutcome::CeilingReached { .. }));
    }

    #[test]
    fn utc_rollover_resets_admission_capacity() {
        let day = Arc::new(Mutex::new("2026-12-01".to_owned()));
        let source = Arc::clone(&day);
        let ledger = InMemoryDailySpendLedger::with_day_source(Box::new(move || {
            source.lock().expect("day lock").clone()
        }));
        run(ledger.reserve(50.0, 50.0)).expect("reserve");
        let refused = run(ledger.reserve(1.0, 50.0)).expect("reserve");
        assert!(matches!(
            refused,
            ReserveOutcome::CeilingReached { ref utc_day } if utc_day == "2026-12-01"
        ));
        *day.lock().expect("day lock") = "2026-12-02".to_owned();
        let admitted = run(ledger.reserve(1.0, 50.0)).expect("reserve");
        assert!(matches!(
            admitted,
            ReserveOutcome::Admitted { ref utc_day } if utc_day == "2026-12-02"
        ));
        // Yesterday's unreconciled reservation stays stranded: fail-closed.
        assert_eq!(ledger.today(), (1.0, 0.0));
    }
}
