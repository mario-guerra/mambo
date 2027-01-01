//! SALSA-3-04: durable factory-wide daily spend ledger.
//!
//! One row per UTC calendar day accumulates `reserved_usd` (admission-time
//! reservations: expected-case cost x safety factor) and `attributed_usd`
//! (reconciled metered spend). Admission is refused once the day's total
//! would exceed the configured ceiling. The check-and-increment is a single
//! conditional statement, so concurrent admissions can never jointly
//! overshoot.
//!
//! MAMBO-5-07 (gap #80): reservations additionally carry identity — one
//! `model_gateway_reservations` row per admitted session records the owning
//! request id, the reserved and remaining amounts, and a liveness lease.
//! The day aggregate stays the sole admission authority; the rows exist so
//! terminations that never reach in-process settlement can release their
//! unspent remainder back into the aggregate through the same
//! GREATEST-guarded reconcile path:
//!
//! - every reconcile refreshes the session's lease and decrements its
//!   remainder (the aggregate release is capped by the row's remainder, so
//!   a reaped or settled row can never double-release);
//! - `reserve` lazily reaps expired-lease rows before evaluating the
//!   ceiling, so a leaked reservation blocks admission for at most one
//!   lease TTL instead of until UTC rollover;
//! - `settle` closes one reservation (SALSA-3-28 settlement) and
//!   `settle_request` closes every open row owned by a request id (the
//!   `mambo kill` teardown path), each returning the released amount.

use std::{
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::Mutex as StdMutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use tokio::sync::Mutex;
use tokio_postgres::Client;

use crate::GatewayError;

pub type LedgerFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, GatewayError>> + Send + 'a>>;

/// Default liveness-lease TTL: 90 minutes, above the 75-minute stage
/// ceiling (`dashboard::progress::STALLED_AFTER_SECONDS` = 4500), so a
/// live stage between model calls can never be reaped.
pub const DEFAULT_RESERVATION_LEASE_TTL: Duration = Duration::from_secs(90 * 60);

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
/// `ceiling_usd`; on admission it opens the identified reservation row.
/// `reconcile` moves a session's actual metered cost into `attributed_usd`
/// while releasing `release_usd` of its standing reservation (capped by
/// the row's remainder) and refreshing the row's lease. `settle` and
/// `settle_request` close rows, releasing their remainders into the day
/// aggregate and returning the released amount. Persistence failures
/// surface as errors: the caller must refuse admission (fail closed),
/// never assume capacity.
pub trait DailySpendLedger: Send + Sync {
    fn reserve<'a>(
        &'a self,
        reservation_id: &'a str,
        request_id: &'a str,
        charge_usd: f64,
        ceiling_usd: f64,
    ) -> LedgerFuture<'a, ReserveOutcome>;
    fn reconcile<'a>(
        &'a self,
        reservation_id: &'a str,
        attributed_usd: f64,
        release_usd: f64,
    ) -> LedgerFuture<'a, ()>;
    /// Closes one reservation row (settlement), returning the released
    /// remainder. Idempotent: an already-closed row releases 0.
    fn settle<'a>(&'a self, reservation_id: &'a str) -> LedgerFuture<'a, f64>;
    /// Closes every open reservation row owned by `request_id` (kill-path
    /// teardown), returning the total released remainder.
    fn settle_request<'a>(&'a self, request_id: &'a str) -> LedgerFuture<'a, f64>;
}

/// Postgres-backed ledger over the `model_gateway_daily_spend` table
/// (migration 0002) and the `model_gateway_reservations` rows (migration
/// 0003). The UTC day is computed server-side so every gateway process
/// shares one clock authority; lease liveness likewise uses the server
/// clock.
#[derive(Debug)]
pub struct PostgresDailySpendLedger {
    client: Mutex<Client>,
    lease_ttl: Duration,
}

impl PostgresDailySpendLedger {
    pub fn new(client: Client) -> Self {
        Self {
            client: Mutex::new(client),
            lease_ttl: DEFAULT_RESERVATION_LEASE_TTL,
        }
    }

    /// Configures the liveness-lease TTL (default
    /// [`DEFAULT_RESERVATION_LEASE_TTL`]); keep it above the longest stage
    /// wall-time ceiling so live sessions between model calls are never
    /// reaped.
    #[must_use]
    pub fn with_lease_ttl(mut self, lease_ttl: Duration) -> Self {
        self.lease_ttl = lease_ttl;
        self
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

/// Opens the admitted session's reservation row. Idempotent on retry: the
/// reservation id is minted once per admission, so a conflict means the
/// row already exists.
const OPEN_RESERVATION_SQL: &str = "INSERT INTO model_gateway_reservations \
     (reservation_id, request_id, reserved_usd, remaining_usd) \
   VALUES ($1, $2, $3::double precision, $3::double precision) \
   ON CONFLICT (reservation_id) DO NOTHING";

/// Zeroes every open row whose lease expired before `now() - $1 seconds`,
/// returning the summed remainder to reconcile into the day aggregate.
/// SKIP LOCKED: a concurrently reaping/reconciling peer owns those rows.
const REAP_EXPIRED_SQL: &str = "WITH expired AS ( \
     SELECT reservation_id, remaining_usd FROM model_gateway_reservations \
     WHERE remaining_usd > 0 \
       AND lease_at < CURRENT_TIMESTAMP - make_interval(secs => $1::double precision) \
     FOR UPDATE SKIP LOCKED \
   ), reaped AS ( \
     UPDATE model_gateway_reservations \
     SET remaining_usd = 0 \
     FROM expired \
     WHERE model_gateway_reservations.reservation_id = expired.reservation_id \
   ) \
   SELECT coalesce(sum(expired.remaining_usd), 0)::double precision AS released FROM expired";

/// Row-side half of one reconcile: refreshes the lease and decrements the
/// remainder by the requested release capped at what the row still holds,
/// returning the capped slice (the aggregate release). A missing or
/// already-closed row releases 0 — it can never double-release.
const RESERVATION_RELEASE_SQL: &str = "WITH target AS ( \
     SELECT reservation_id, \
            LEAST(remaining_usd, GREATEST($2::double precision, 0)) AS slice \
     FROM model_gateway_reservations WHERE reservation_id = $1 \
     FOR UPDATE \
   ), applied AS ( \
     UPDATE model_gateway_reservations \
     SET remaining_usd = model_gateway_reservations.remaining_usd - target.slice, \
         lease_at = CURRENT_TIMESTAMP \
     FROM target \
     WHERE model_gateway_reservations.reservation_id = target.reservation_id \
   ) \
   SELECT coalesce(sum(slice), 0)::double precision AS released FROM target";

/// Closes one reservation row, returning its released remainder.
const SETTLE_RESERVATION_SQL: &str = "WITH open AS ( \
     SELECT reservation_id, remaining_usd FROM model_gateway_reservations \
     WHERE reservation_id = $1 AND remaining_usd > 0 \
     FOR UPDATE \
   ), closed AS ( \
     UPDATE model_gateway_reservations \
     SET remaining_usd = 0 \
     FROM open \
     WHERE model_gateway_reservations.reservation_id = open.reservation_id \
   ) \
   SELECT coalesce(sum(open.remaining_usd), 0)::double precision AS released FROM open";

/// Closes every open reservation row owned by one request id, returning
/// the total released remainder (kill-path teardown).
const SETTLE_REQUEST_SQL: &str = "WITH open AS ( \
     SELECT reservation_id, remaining_usd FROM model_gateway_reservations \
     WHERE request_id = $1 AND remaining_usd > 0 \
     FOR UPDATE \
   ), closed AS ( \
     UPDATE model_gateway_reservations \
     SET remaining_usd = 0 \
     FROM open \
     WHERE model_gateway_reservations.reservation_id = open.reservation_id \
   ) \
   SELECT coalesce(sum(open.remaining_usd), 0)::double precision AS released FROM open";

impl DailySpendLedger for PostgresDailySpendLedger {
    fn reserve<'a>(
        &'a self,
        reservation_id: &'a str,
        request_id: &'a str,
        charge_usd: f64,
        ceiling_usd: f64,
    ) -> LedgerFuture<'a, ReserveOutcome> {
        Box::pin(async move {
            let ledger = |error: tokio_postgres::Error| GatewayError::Ledger(error.to_string());
            let mut client = self.client.lock().await;
            let transaction = client.transaction().await.map_err(ledger)?;
            // Lazy reaping before the ceiling check: expired-lease rows
            // release their remainder into the day aggregate through the
            // GREATEST-guarded reconcile, restoring admission capacity.
            let ttl_seconds = self.lease_ttl.as_secs_f64();
            let reaped: f64 = transaction
                .query_one(REAP_EXPIRED_SQL, &[&ttl_seconds])
                .await
                .map_err(ledger)?
                .get("released");
            if reaped > 0.0 {
                transaction
                    .execute(RECONCILE_SQL, &[&0.0_f64, &reaped])
                    .await
                    .map_err(ledger)?;
            }
            let row = transaction
                .query_one(RESERVE_SQL, &[&charge_usd, &ceiling_usd])
                .await
                .map_err(ledger)?;
            let utc_day: String = row.get("utc_day");
            let admitted: bool = row.get("admitted");
            if admitted {
                transaction
                    .execute(
                        OPEN_RESERVATION_SQL,
                        &[&reservation_id, &request_id, &charge_usd],
                    )
                    .await
                    .map_err(ledger)?;
            }
            transaction.commit().await.map_err(ledger)?;
            Ok(if admitted {
                ReserveOutcome::Admitted { utc_day }
            } else {
                ReserveOutcome::CeilingReached { utc_day }
            })
        })
    }

    fn reconcile<'a>(
        &'a self,
        reservation_id: &'a str,
        attributed_usd: f64,
        release_usd: f64,
    ) -> LedgerFuture<'a, ()> {
        Box::pin(async move {
            let ledger = |error: tokio_postgres::Error| GatewayError::Ledger(error.to_string());
            let mut client = self.client.lock().await;
            let transaction = client.transaction().await.map_err(ledger)?;
            let released: f64 = transaction
                .query_one(RESERVATION_RELEASE_SQL, &[&reservation_id, &release_usd])
                .await
                .map_err(ledger)?
                .get("released");
            transaction
                .execute(RECONCILE_SQL, &[&attributed_usd, &released])
                .await
                .map_err(ledger)?;
            transaction.commit().await.map_err(ledger)
        })
    }

    fn settle<'a>(&'a self, reservation_id: &'a str) -> LedgerFuture<'a, f64> {
        Box::pin(async move {
            self.close_rows(SETTLE_RESERVATION_SQL, reservation_id)
                .await
        })
    }

    fn settle_request<'a>(&'a self, request_id: &'a str) -> LedgerFuture<'a, f64> {
        Box::pin(async move { self.close_rows(SETTLE_REQUEST_SQL, request_id).await })
    }
}

impl PostgresDailySpendLedger {
    /// Shared settle path: closes the rows selected by `sql` bound to
    /// `key`, reconciling the released remainder into the day aggregate,
    /// and returns the released amount.
    async fn close_rows(&self, sql: &str, key: &str) -> Result<f64, GatewayError> {
        let ledger = |error: tokio_postgres::Error| GatewayError::Ledger(error.to_string());
        let mut client = self.client.lock().await;
        let transaction = client.transaction().await.map_err(ledger)?;
        let released: f64 = transaction
            .query_one(sql, &[&key])
            .await
            .map_err(ledger)?
            .get("released");
        if released > 0.0 {
            transaction
                .execute(RECONCILE_SQL, &[&0.0_f64, &released])
                .await
                .map_err(ledger)?;
        }
        transaction.commit().await.map_err(ledger)?;
        Ok(released)
    }
}

/// Process-local ledger with the same admission semantics as the Postgres
/// implementation. NOT durable: it exists for tests and mock-integration
/// harnesses that must not require a database. Production wiring must use
/// [`PostgresDailySpendLedger`].
pub struct InMemoryDailySpendLedger {
    state: StdMutex<LedgerState>,
    day_source: Box<dyn Fn() -> String + Send + Sync>,
    now_source: Box<dyn Fn() -> SystemTime + Send + Sync>,
    lease_ttl: Duration,
}

#[derive(Debug, Default)]
struct LedgerState {
    days: BTreeMap<String, DayEntry>,
    reservations: BTreeMap<String, ReservationEntry>,
}

#[derive(Debug, Default, Clone, Copy)]
struct DayEntry {
    reserved_usd: f64,
    attributed_usd: f64,
}

#[derive(Debug, Clone)]
struct ReservationEntry {
    request_id: String,
    reserved_usd: f64,
    remaining_usd: f64,
    lease_at: SystemTime,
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
            state: StdMutex::new(LedgerState::default()),
            day_source,
            now_source: Box::new(SystemTime::now),
            lease_ttl: DEFAULT_RESERVATION_LEASE_TTL,
        }
    }

    /// Injectable clock for lease-expiry tests.
    #[must_use]
    pub fn with_now_source(
        mut self,
        now_source: Box<dyn Fn() -> SystemTime + Send + Sync>,
    ) -> Self {
        self.now_source = now_source;
        self
    }

    /// Configures the liveness-lease TTL (default
    /// [`DEFAULT_RESERVATION_LEASE_TTL`]).
    #[must_use]
    pub fn with_lease_ttl(mut self, lease_ttl: Duration) -> Self {
        self.lease_ttl = lease_ttl;
        self
    }

    /// Today's `(reserved_usd, attributed_usd)` pair, for test assertions.
    pub fn today(&self) -> (f64, f64) {
        let day = (self.day_source)();
        let state = self.state.lock().expect("ledger state lock");
        let entry = state.days.get(&day).copied().unwrap_or_default();
        (entry.reserved_usd, entry.attributed_usd)
    }

    /// One reservation row's `(reserved_usd, remaining_usd)` pair, for
    /// test assertions; `None` when no such row was ever opened.
    pub fn reservation(&self, reservation_id: &str) -> Option<(f64, f64)> {
        let state = self.state.lock().expect("ledger state lock");
        state
            .reservations
            .get(reservation_id)
            .map(|entry| (entry.reserved_usd, entry.remaining_usd))
    }

    /// Open (remaining > 0) reservation rows owned by `request_id`, for
    /// test assertions.
    pub fn open_reservations(&self, request_id: &str) -> usize {
        let state = self.state.lock().expect("ledger state lock");
        state
            .reservations
            .values()
            .filter(|entry| entry.request_id == request_id && entry.remaining_usd > 0.0)
            .count()
    }

    /// Releases `release_usd` of one row (capped at its remainder) into
    /// the current day aggregate, mirroring the Postgres row-capped
    /// release + GREATEST-guarded reconcile pair. Returns the capped slice.
    fn release_row(
        state: &mut LedgerState,
        day: &str,
        reservation_id: &str,
        release_usd: f64,
    ) -> f64 {
        let slice = state
            .reservations
            .get_mut(reservation_id)
            .map(|entry| {
                let slice = release_usd.max(0.0).min(entry.remaining_usd);
                entry.remaining_usd -= slice;
                slice
            })
            .unwrap_or(0.0);
        if slice > 0.0 {
            let entry = state.days.entry(day.to_owned()).or_default();
            entry.reserved_usd = (entry.reserved_usd - slice).max(0.0);
        }
        slice
    }
}

impl DailySpendLedger for InMemoryDailySpendLedger {
    fn reserve<'a>(
        &'a self,
        reservation_id: &'a str,
        request_id: &'a str,
        charge_usd: f64,
        ceiling_usd: f64,
    ) -> LedgerFuture<'a, ReserveOutcome> {
        Box::pin(async move {
            let utc_day = (self.day_source)();
            let now = (self.now_source)();
            let mut state = self.state.lock().expect("ledger state lock");
            // Lazy reaping before the ceiling check, as in Postgres.
            let expired: Vec<String> = state
                .reservations
                .iter()
                .filter(|(_, entry)| {
                    entry.remaining_usd > 0.0
                        && entry
                            .lease_at
                            .checked_add(self.lease_ttl)
                            .is_some_and(|deadline| deadline < now)
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in expired {
                let remaining = state
                    .reservations
                    .get(&id)
                    .map(|entry| entry.remaining_usd)
                    .unwrap_or(0.0);
                Self::release_row(&mut state, &utc_day, &id, remaining);
            }
            let entry = state.days.entry(utc_day.clone()).or_default();
            if entry.reserved_usd + entry.attributed_usd + charge_usd <= ceiling_usd {
                entry.reserved_usd += charge_usd;
                state
                    .reservations
                    .entry(reservation_id.to_owned())
                    .or_insert(ReservationEntry {
                        request_id: request_id.to_owned(),
                        reserved_usd: charge_usd,
                        remaining_usd: charge_usd,
                        lease_at: now,
                    });
                Ok(ReserveOutcome::Admitted { utc_day })
            } else {
                Ok(ReserveOutcome::CeilingReached { utc_day })
            }
        })
    }

    fn reconcile<'a>(
        &'a self,
        reservation_id: &'a str,
        attributed_usd: f64,
        release_usd: f64,
    ) -> LedgerFuture<'a, ()> {
        Box::pin(async move {
            let utc_day = (self.day_source)();
            let now = (self.now_source)();
            let mut state = self.state.lock().expect("ledger state lock");
            Self::release_row(&mut state, &utc_day, reservation_id, release_usd);
            if let Some(entry) = state.reservations.get_mut(reservation_id) {
                entry.lease_at = now;
            }
            let entry = state.days.entry(utc_day).or_default();
            entry.attributed_usd += attributed_usd;
            Ok(())
        })
    }

    fn settle<'a>(&'a self, reservation_id: &'a str) -> LedgerFuture<'a, f64> {
        Box::pin(async move {
            let utc_day = (self.day_source)();
            let mut state = self.state.lock().expect("ledger state lock");
            let remaining = state
                .reservations
                .get(reservation_id)
                .map(|entry| entry.remaining_usd)
                .unwrap_or(0.0);
            Ok(Self::release_row(
                &mut state,
                &utc_day,
                reservation_id,
                remaining,
            ))
        })
    }

    fn settle_request<'a>(&'a self, request_id: &'a str) -> LedgerFuture<'a, f64> {
        Box::pin(async move {
            let utc_day = (self.day_source)();
            let mut state = self.state.lock().expect("ledger state lock");
            let open: Vec<(String, f64)> = state
                .reservations
                .iter()
                .filter(|(_, entry)| entry.request_id == request_id && entry.remaining_usd > 0.0)
                .map(|(id, entry)| (id.clone(), entry.remaining_usd))
                .collect();
            let mut released = 0.0;
            for (id, remaining) in open {
                released += Self::release_row(&mut state, &utc_day, &id, remaining);
            }
            Ok(released)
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
        let first = run(ledger.reserve("res-1", "req-1", 30.0, 50.0)).expect("reserve");
        assert!(matches!(first, ReserveOutcome::Admitted { .. }));
        // 30 + 30 > 50: the ceiling refuses without consuming capacity.
        let second = run(ledger.reserve("res-2", "req-2", 30.0, 50.0)).expect("reserve");
        assert!(matches!(second, ReserveOutcome::CeilingReached { .. }));
        assert_eq!(ledger.today(), (30.0, 0.0));
        // A refused admission opens no reservation row.
        assert_eq!(ledger.reservation("res-2"), None);
        // A smaller reservation that still fits is admitted afterwards.
        let third = run(ledger.reserve("res-3", "req-3", 20.0, 50.0)).expect("reserve");
        assert!(matches!(third, ReserveOutcome::Admitted { .. }));
        assert_eq!(ledger.today(), (50.0, 0.0));
    }

    #[test]
    fn reconcile_moves_reservation_into_attributed_spend() {
        let ledger = InMemoryDailySpendLedger::default();
        run(ledger.reserve("res-1", "req-1", 10.0, 50.0)).expect("reserve");
        run(ledger.reconcile("res-1", 4.0, 10.0)).expect("reconcile");
        assert_eq!(ledger.today(), (0.0, 4.0));
        assert_eq!(ledger.reservation("res-1"), Some((10.0, 0.0)));
        // Attributed spend keeps counting against the ceiling.
        let refused = run(ledger.reserve("res-2", "req-2", 47.0, 50.0)).expect("reserve");
        assert!(matches!(refused, ReserveOutcome::CeilingReached { .. }));
    }

    #[test]
    fn reconcile_keeps_a_sub_cent_reported_cost_at_its_exact_usd_scale() {
        // MAMBO-40175-03-F2: a provider-reported `usage.cost` such as
        // 0.00123 USD settles verbatim into attributed spend and releases
        // only the matching slice of the reservation — never scaled by
        // token counts.
        let ledger = InMemoryDailySpendLedger::default();
        run(ledger.reserve("res-1", "req-1", 0.02, 50.0)).expect("reserve");
        run(ledger.reconcile("res-1", 0.00123, 0.00123)).expect("reconcile");
        let (reserved, attributed) = ledger.today();
        assert!((attributed - 0.00123).abs() < 1e-12);
        assert!((reserved - (0.02 - 0.00123)).abs() < 1e-12);
        let (reserved_usd, remaining_usd) = ledger.reservation("res-1").expect("row");
        assert!((reserved_usd - 0.02).abs() < 1e-12);
        assert!((remaining_usd - (0.02 - 0.00123)).abs() < 1e-12);
    }

    #[test]
    fn utc_rollover_resets_admission_capacity() {
        let day = Arc::new(Mutex::new("2026-12-01".to_owned()));
        let source = Arc::clone(&day);
        let ledger = InMemoryDailySpendLedger::with_day_source(Box::new(move || {
            source.lock().expect("day lock").clone()
        }));
        run(ledger.reserve("res-1", "req-1", 50.0, 50.0)).expect("reserve");
        let refused = run(ledger.reserve("res-2", "req-2", 1.0, 50.0)).expect("reserve");
        assert!(matches!(
            refused,
            ReserveOutcome::CeilingReached { ref utc_day } if utc_day == "2026-12-01"
        ));
        *day.lock().expect("day lock") = "2026-12-02".to_owned();
        let admitted = run(ledger.reserve("res-2", "req-2", 1.0, 50.0)).expect("reserve");
        assert!(matches!(
            admitted,
            ReserveOutcome::Admitted { ref utc_day } if utc_day == "2026-12-02"
        ));
        // Yesterday's unreconciled reservation stays stranded until its
        // lease expires: fail-closed.
        assert_eq!(ledger.today(), (1.0, 0.0));
    }

    // -- MAMBO-5-07: reservation rows, settlement, and lazy reaping --------

    #[test]
    fn admission_opens_a_row_and_settlement_closes_it_consistently() {
        // AC4: the day aggregate and the reservation rows stay consistent
        // through admit -> attribute -> settle.
        let ledger = InMemoryDailySpendLedger::default();
        run(ledger.reserve("res-1", "req-1", 10.0, 50.0)).expect("reserve");
        assert_eq!(ledger.reservation("res-1"), Some((10.0, 10.0)));
        assert_eq!(ledger.today(), (10.0, 0.0));
        // One attribution releases its slice from both the row and the day.
        run(ledger.reconcile("res-1", 2.5, 2.5)).expect("reconcile");
        assert_eq!(ledger.reservation("res-1"), Some((10.0, 7.5)));
        assert_eq!(ledger.today(), (7.5, 2.5));
        // Settlement releases exactly the row's remainder and closes it.
        let released = run(ledger.settle("res-1")).expect("settle");
        assert!((released - 7.5).abs() < 1e-9);
        assert_eq!(ledger.reservation("res-1"), Some((10.0, 0.0)));
        assert_eq!(ledger.today(), (0.0, 2.5));
        // Settlement is idempotent: a closed row releases nothing.
        let again = run(ledger.settle("res-1")).expect("settle");
        assert_eq!(again, 0.0);
        assert_eq!(ledger.today(), (0.0, 2.5));
    }

    #[test]
    fn release_is_capped_by_the_row_remainder() {
        let ledger = InMemoryDailySpendLedger::default();
        run(ledger.reserve("res-1", "req-1", 10.0, 50.0)).expect("reserve");
        // A release larger than the row's remainder is capped: the row and
        // the aggregate can never double-release.
        run(ledger.reconcile("res-1", 5.0, 100.0)).expect("reconcile");
        assert_eq!(ledger.reservation("res-1"), Some((10.0, 0.0)));
        assert_eq!(ledger.today(), (0.0, 5.0));
        run(ledger.reconcile("res-1", 1.0, 100.0)).expect("reconcile");
        assert_eq!(ledger.today(), (0.0, 6.0));
    }

    #[test]
    fn expired_lease_rows_are_reaped_at_the_next_reserve() {
        // AC5: admit -> simulated process death (no settle) -> lease expiry
        // -> a second request is admitted where it would previously have
        // been refused.
        let now = Arc::new(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_000_000)));
        let clock = Arc::clone(&now);
        let ledger = InMemoryDailySpendLedger::default()
            .with_now_source(Box::new(move || *clock.lock().expect("clock lock")))
            .with_lease_ttl(Duration::from_secs(5_400));
        run(ledger.reserve("res-dead", "req-dead", 50.0, 50.0)).expect("reserve");
        // Still leased: a second admission is refused and reaps nothing.
        let refused = run(ledger.reserve("res-2", "req-2", 50.0, 50.0)).expect("reserve");
        assert!(matches!(refused, ReserveOutcome::CeilingReached { .. }));
        assert_eq!(ledger.reservation("res-dead"), Some((50.0, 50.0)));
        // The owning process dies without settling; the lease expires.
        *now.lock().expect("clock lock") += Duration::from_secs(5_401);
        let admitted = run(ledger.reserve("res-2", "req-2", 50.0, 50.0)).expect("reserve");
        assert!(matches!(admitted, ReserveOutcome::Admitted { .. }));
        assert_eq!(ledger.reservation("res-dead"), Some((50.0, 0.0)));
        assert_eq!(ledger.today(), (50.0, 0.0));
    }

    #[test]
    fn a_fresh_lease_is_never_reaped() {
        let now = Arc::new(Mutex::new(UNIX_EPOCH + Duration::from_secs(1_000_000)));
        let clock = Arc::clone(&now);
        let ledger = InMemoryDailySpendLedger::default()
            .with_now_source(Box::new(move || *clock.lock().expect("clock lock")))
            .with_lease_ttl(Duration::from_secs(5_400));
        run(ledger.reserve("res-live", "req-live", 40.0, 50.0)).expect("reserve");
        // The live session reconciles between model calls: lease refreshed.
        *now.lock().expect("clock lock") += Duration::from_secs(5_000);
        run(ledger.reconcile("res-live", 1.0, 1.0)).expect("reconcile");
        // Another near-TTL interval passes; the refreshed lease holds.
        *now.lock().expect("clock lock") += Duration::from_secs(5_000);
        let refused = run(ledger.reserve("res-2", "req-2", 40.0, 50.0)).expect("reserve");
        assert!(matches!(refused, ReserveOutcome::CeilingReached { .. }));
        assert_eq!(ledger.reservation("res-live"), Some((40.0, 39.0)));
    }

    #[test]
    fn settle_request_closes_every_open_row_for_the_request() {
        // AC6 (ledger half): a kill releases every open reservation owned
        // by the request and returns capacity immediately, no lease expiry.
        let ledger = InMemoryDailySpendLedger::default();
        run(ledger.reserve("res-1", "req-killed", 20.0, 50.0)).expect("reserve");
        run(ledger.reserve("res-2", "req-killed", 20.0, 50.0)).expect("reserve");
        run(ledger.reserve("res-3", "req-other", 10.0, 50.0)).expect("reserve");
        run(ledger.reconcile("res-1", 4.0, 4.0)).expect("reconcile");
        assert_eq!(ledger.open_reservations("req-killed"), 2);
        let released = run(ledger.settle_request("req-killed")).expect("settle request");
        assert!((released - 36.0).abs() < 1e-9);
        assert_eq!(ledger.open_reservations("req-killed"), 0);
        // The other request's reservation is untouched; capacity returned.
        assert_eq!(ledger.reservation("res-3"), Some((10.0, 10.0)));
        assert_eq!(ledger.today(), (10.0, 4.0));
        let admitted = run(ledger.reserve("res-4", "req-next", 36.0, 50.0)).expect("reserve");
        assert!(matches!(admitted, ReserveOutcome::Admitted { .. }));
        // A second kill settlement finds nothing left to release.
        let again = run(ledger.settle_request("req-killed")).expect("settle request");
        assert_eq!(again, 0.0);
    }
}
