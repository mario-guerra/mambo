//! Pool-backed conformance for the SALSA-3-04 daily spend ledger: proves
//! durable reservation accounting against real PostgreSQL — initialization,
//! ceiling refusal, concurrency, restart durability, UTC rollover, and
//! reservation→attribution reconciliation. Requires the SF-1-04 stack:
//! `FACTORY_MIGRATE_DATABASE_URL` and `FACTORY_WRITER_DATABASE_URL`.

use std::sync::Arc;

use model_gateway::{DailySpendLedger, PostgresDailySpendLedger, ReserveOutcome};
use tokio_postgres::{Client, NoTls};

const CEILING: f64 = 50.0;
/// Distinct from the evidence-store advisory key (106): ledger tests must
/// not serialize behind evidence conformance, only behind each other.
const ADVISORY_LOCK_KEY: i64 = 304;

async fn connect(url: &str) -> Client {
    let (client, connection) = tokio_postgres::connect(url, NoTls)
        .await
        .expect("database connection");
    tokio::spawn(async move {
        let _ = connection.await;
    });
    client
}

/// Serializes ledger tests on one advisory lock and re-applies migration
/// 0002 onto a clean table. The returned migrate client holds the lock for
/// the caller's whole test.
async fn exclusive_clean_table() -> Client {
    let migrate_url = std::env::var("FACTORY_MIGRATE_DATABASE_URL")
        .expect("FACTORY_MIGRATE_DATABASE_URL must identify factory_migrate");
    let migrate = connect(&migrate_url).await;
    migrate
        .execute("SELECT pg_advisory_lock($1)", &[&ADVISORY_LOCK_KEY])
        .await
        .expect("advisory lock");
    migrate
        .batch_execute("DROP TABLE IF EXISTS model_gateway_daily_spend CASCADE")
        .await
        .expect("drop ledger table");
    migrate
        .batch_execute(include_str!("../migrations/0002_daily_spend_ledger.sql"))
        .await
        .expect("apply migration 0002");
    migrate
}

async fn writer_ledger() -> PostgresDailySpendLedger {
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .expect("FACTORY_WRITER_DATABASE_URL must identify factory_writer");
    PostgresDailySpendLedger::new(connect(&writer_url).await)
}

async fn today_row(migrate: &Client) -> (f64, f64) {
    let row = migrate
        .query_one(
            "SELECT reserved_usd, attributed_usd FROM model_gateway_daily_spend \
             WHERE day = (now() AT TIME ZONE 'utc')::date",
            &[],
        )
        .await
        .expect("today's ledger row");
    (row.get("reserved_usd"), row.get("attributed_usd"))
}

fn admitted(outcome: &ReserveOutcome) -> bool {
    matches!(outcome, ReserveOutcome::Admitted { .. })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn first_reservation_initializes_the_row_and_the_ceiling_refuses_excess() {
    let migrate = exclusive_clean_table().await;
    let ledger = writer_ledger().await;

    // First reservation of the day initializes the row.
    let first = ledger.reserve(10.0, CEILING).await.expect("reserve");
    assert!(admitted(&first));
    assert_eq!(today_row(&migrate).await, (10.0, 0.0));

    // Filling exactly to the ceiling still admits (inclusive boundary).
    let to_ceiling = ledger.reserve(40.0, CEILING).await.expect("reserve");
    assert!(admitted(&to_ceiling));
    assert_eq!(today_row(&migrate).await, (50.0, 0.0));

    // The next reservation is refused and consumes nothing.
    let refused = ledger.reserve(0.01, CEILING).await.expect("reserve");
    match refused {
        ReserveOutcome::CeilingReached { utc_day } => {
            assert_eq!(utc_day.len(), 10, "ISO UTC day: {utc_day}");
        }
        other => panic!("expected a ceiling refusal, got {other:?}"),
    }
    assert_eq!(today_row(&migrate).await, (50.0, 0.0));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn concurrent_reservations_never_exceed_the_ceiling() {
    let migrate = exclusive_clean_table().await;

    // 8 ledgers on 8 independent connections × 8 tasks each: 64 unit
    // reservations race against a ceiling of 50. Atomicity must admit
    // exactly 50 and refuse 14 — never oversubscribe.
    let mut tasks = Vec::new();
    for _ in 0..8 {
        let ledger = Arc::new(writer_ledger().await);
        for _ in 0..8 {
            let task_ledger = Arc::clone(&ledger);
            tasks.push(tokio::spawn(async move {
                task_ledger.reserve(1.0, CEILING).await.expect("reserve")
            }));
        }
    }
    let mut admitted_count = 0_u32;
    for task in tasks {
        if admitted(&task.await.expect("reservation task")) {
            admitted_count += 1;
        }
    }
    assert_eq!(admitted_count, 50);
    assert_eq!(today_row(&migrate).await, (50.0, 0.0));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn reservations_survive_a_gateway_restart() {
    let migrate = exclusive_clean_table().await;

    let before_restart = writer_ledger().await;
    let filled = before_restart
        .reserve(CEILING, CEILING)
        .await
        .expect("reserve");
    assert!(admitted(&filled));
    drop(before_restart);

    // A fresh ledger over a fresh connection — a restarted gateway — still
    // sees the exhausted day and refuses.
    let after_restart = writer_ledger().await;
    let refused = after_restart.reserve(1.0, CEILING).await.expect("reserve");
    assert!(!admitted(&refused));
    assert_eq!(today_row(&migrate).await, (50.0, 0.0));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn utc_rollover_restores_admission_capacity() {
    let migrate = exclusive_clean_table().await;

    // Yesterday's ledger is exhausted; the UTC-day primary key makes today
    // a fresh row, so admission capacity returns at rollover.
    migrate
        .execute(
            "INSERT INTO model_gateway_daily_spend (day, reserved_usd, attributed_usd) \
             VALUES ((now() AT TIME ZONE 'utc')::date - 1, $1, 0)",
            &[&CEILING],
        )
        .await
        .expect("seed yesterday's exhausted row");

    let ledger = writer_ledger().await;
    let outcome = ledger.reserve(1.0, CEILING).await.expect("reserve");
    assert!(admitted(&outcome));
    assert_eq!(today_row(&migrate).await, (1.0, 0.0));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn reconciliation_moves_reservation_into_attributed_spend() {
    let migrate = exclusive_clean_table().await;
    let ledger = writer_ledger().await;

    let outcome = ledger.reserve(10.0, CEILING).await.expect("reserve");
    assert!(admitted(&outcome));

    // Actual metered cost replaces the matching slice of the reservation.
    ledger.reconcile(2.5, 2.5).await.expect("reconcile");
    assert_eq!(today_row(&migrate).await, (7.5, 2.5));

    // An over-release can never drive the reservation negative (GREATEST
    // guard backing the CHECK constraint).
    ledger.reconcile(5.0, 100.0).await.expect("reconcile");
    assert_eq!(today_row(&migrate).await, (0.0, 7.5));
}
