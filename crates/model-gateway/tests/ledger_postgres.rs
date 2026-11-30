//! Pool-backed conformance for the SALSA-3-04 daily spend ledger: proves
//! durable reservation accounting against real PostgreSQL — initialization,
//! ceiling refusal, concurrency, restart durability, UTC rollover, and
//! reservation→attribution reconciliation.
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06, gh crate
//! precedent) every test provisions its own scratch database from
//! `SALSA_TEST_ADMIN_DATABASE_URL`, applies the crate's migrations via
//! `SALSA_TEST_MIGRATE_DATABASE_URL`, exercises the ledger through
//! `SALSA_TEST_WRITER_DATABASE_URL`, then drops the database and asserts
//! zero residue. No test here ever touches a database named `factory`.

use std::future::Future;
use std::panic;
use std::pin::Pin;
use std::sync::Arc;

use model_gateway::{DailySpendLedger, PostgresDailySpendLedger, ReserveOutcome};
use tokio_postgres::{Client, Config, NoTls};
use uuid::Uuid;

const CEILING: f64 = 50.0;

// ---------------------------------------------------------------------
// Disposable scratch-database harness (SALSA_TEST_*_DATABASE_URL
// convention, after crates/gh/tests/credential_store.rs).
// ---------------------------------------------------------------------

/// The dev stack's `factory` database is production state, never a test
/// fixture (E3-06). Fail closed before any connection or DDL. The error
/// carries only the offending name and its source — never a URL or
/// credentials.
fn ensure_not_factory(database: &str, source: &str) -> Result<(), String> {
    if database.eq_ignore_ascii_case("factory") {
        Err(format!(
            "refusing to touch the `factory` database (named by {source}): \
             DB-backed tests must target a disposable scratch database"
        ))
    } else {
        Ok(())
    }
}

/// Unique, bounded (≤ 63 bytes), `[a-z0-9_]`-safe scratch identifier.
fn scratch_database_name() -> String {
    format!(
        "salsa_model_gateway_{}_{}",
        std::process::id(),
        Uuid::new_v4().simple()
    )
}

/// Parses a connection URL, rejects any `factory` target (both the URL's
/// own database name and the retarget name), then retargets the
/// connection at `database`. Diagnostics never include the URL.
fn database_config(url: &str, source: &str, database: &str) -> Result<Config, String> {
    let mut config: Config = url
        .parse()
        .map_err(|_| format!("{source} must hold a parseable PostgreSQL URL"))?;
    if let Some(configured) = config.get_dbname() {
        ensure_not_factory(configured, source)?;
    }
    ensure_not_factory(database, "the harness retarget name")?;
    config.dbname(database);
    Ok(config)
}

/// Reads `environment` (fail closed when absent, matching the gh
/// convention) and retargets it at `database` through the factory guard.
fn guarded_config(environment: &str, database: &str) -> Config {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    match database_config(&url, environment, database) {
        Ok(config) => config,
        Err(message) => panic!("{message}"),
    }
}

async fn connect(config: &Config) -> Client {
    let (client, connection) = config.connect(NoTls).await.expect("database connection");
    tokio::spawn(async move {
        let _ = connection.await;
    });
    client
}

/// Scratch-database handles passed to each test body: the migrate-role
/// client (row inspection, seeding) and the writer-role config for
/// constructing ledgers over fresh connections.
struct ScratchDb {
    migrate: Client,
    writer_config: Config,
}

impl ScratchDb {
    /// A ledger over a fresh writer-role connection to the scratch
    /// database — fresh per call so restart and concurrency tests get
    /// genuinely independent connections.
    async fn writer_ledger(&self) -> PostgresDailySpendLedger {
        PostgresDailySpendLedger::new(connect(&self.writer_config).await)
    }

    async fn today_row(&self) -> (f64, f64) {
        let row = self
            .migrate
            .query_one(
                "SELECT reserved_usd, attributed_usd FROM model_gateway_daily_spend \
                 WHERE day = (now() AT TIME ZONE 'utc')::date",
                &[],
            )
            .await
            .expect("today's ledger row");
        (row.get("reserved_usd"), row.get("attributed_usd"))
    }
}

type TestBody = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Full disposable lifecycle: provision → migrate → test → cleanup →
/// residue-check. Migration and the test body run inside a spawned task
/// so any panic — migration failure, failed assertion, deliberate
/// unwind — is captured and cleanup still runs; the captured outcome is
/// returned after the drop and the zero-residue assertion succeed.
async fn try_in_scratch_database(
    test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static,
) -> Result<(), tokio::task::JoinError> {
    let database = scratch_database_name();
    let admin = connect(&guarded_config("SALSA_TEST_ADMIN_DATABASE_URL", "postgres")).await;
    admin
        .batch_execute(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .await
        .expect("provision: create scratch database");
    let migrate_config = guarded_config("SALSA_TEST_MIGRATE_DATABASE_URL", &database);
    let writer_config = guarded_config("SALSA_TEST_WRITER_DATABASE_URL", &database);

    let outcome = tokio::spawn(async move {
        let migrate = connect(&migrate_config).await;
        for sql in [
            include_str!("../migrations/0001_model_attribution.sql"),
            include_str!("../migrations/0002_daily_spend_ledger.sql"),
        ] {
            migrate
                .batch_execute(sql)
                .await
                .expect("migrate: apply crate migration to the scratch database");
        }
        test(ScratchDb {
            migrate,
            writer_config,
        })
        .await;
    })
    .await;

    // WITH (FORCE) terminates any writer connection the body left behind.
    admin
        .batch_execute(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .await
        .unwrap_or_else(|error| panic!("cleanup: drop scratch database {database}: {error}"));
    let residue: i64 = admin
        .query_one(
            "SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1",
            &[&database],
        )
        .await
        .expect("residue-check: query pg_database")
        .get(0);
    assert_eq!(
        residue, 0,
        "residue-check: scratch database {database} still exists after teardown"
    );
    outcome
}

/// Runs `test` through the disposable lifecycle and re-raises its
/// original failure (if any) after cleanup and the residue check pass.
async fn in_scratch_database(test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static) {
    if let Err(error) = try_in_scratch_database(test).await {
        match error.try_into_panic() {
            Ok(payload) => panic::resume_unwind(payload),
            Err(error) => panic!("test: ledger test task failed: {error}"),
        }
    }
}

fn admitted(outcome: &ReserveOutcome) -> bool {
    matches!(outcome, ReserveOutcome::Admitted { .. })
}

// ---------------------------------------------------------------------
// Harness regression coverage — no database required, never ignored.
// ---------------------------------------------------------------------

#[test]
fn factory_database_is_rejected_before_any_connection_or_ddl() {
    // The retarget name is guarded…
    assert!(ensure_not_factory("factory", "a test").is_err());
    assert!(ensure_not_factory("FACTORY", "a test").is_err());
    assert!(ensure_not_factory("salsa_model_gateway_1_a", "a test").is_ok());
    // …and so is the configured URL's own database name, pre-connection.
    let url = "postgres://user:secret@localhost:5432/factory";
    let error = database_config(url, "SALSA_TEST_ADMIN_DATABASE_URL", "postgres").unwrap_err();
    assert!(error.contains("factory"), "{error}");
    assert!(!error.contains("secret"), "credentials leaked: {error}");
    // Retargeting at `factory` is rejected even from a safe URL.
    let safe = "postgres://user:secret@localhost:5432/postgres";
    assert!(database_config(safe, "a test", "factory").is_err());
    // A safe URL retargeted at a scratch name passes the guard.
    assert!(database_config(safe, "a test", "salsa_model_gateway_1_a").is_ok());
}

#[test]
fn scratch_database_names_are_safe_bounded_and_unique() {
    let first = scratch_database_name();
    let second = scratch_database_name();
    assert_ne!(first, second);
    for name in [&first, &second] {
        assert!(name.starts_with("salsa_model_gateway_"), "{name}");
        assert!(name.len() <= 63, "identifier too long: {name}");
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "unsafe identifier: {name}"
        );
        assert!(ensure_not_factory(name, "generated").is_ok());
    }
}

// ---------------------------------------------------------------------
// Gated suites — disposable PostgreSQL required.
// ---------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn panicking_test_bodies_still_drop_their_scratch_database() {
    let outcome = try_in_scratch_database(|_db| {
        Box::pin(async { panic!("deliberate: cleanup must still run") })
    })
    .await;
    // Reaching this point proves the drop and the zero-residue assertion
    // both succeeded after the unwind; the captured error must be the
    // body's own panic.
    assert!(outcome.expect_err("body panicked").is_panic());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn first_reservation_initializes_the_row_and_the_ceiling_refuses_excess() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let ledger = db.writer_ledger().await;

            // First reservation of the day initializes the row.
            let first = ledger.reserve(10.0, CEILING).await.expect("reserve");
            assert!(admitted(&first));
            assert_eq!(db.today_row().await, (10.0, 0.0));

            // Filling exactly to the ceiling still admits (inclusive boundary).
            let to_ceiling = ledger.reserve(40.0, CEILING).await.expect("reserve");
            assert!(admitted(&to_ceiling));
            assert_eq!(db.today_row().await, (50.0, 0.0));

            // The next reservation is refused and consumes nothing.
            let refused = ledger.reserve(0.01, CEILING).await.expect("reserve");
            match refused {
                ReserveOutcome::CeilingReached { utc_day } => {
                    assert_eq!(utc_day.len(), 10, "ISO UTC day: {utc_day}");
                }
                other => panic!("expected a ceiling refusal, got {other:?}"),
            }
            assert_eq!(db.today_row().await, (50.0, 0.0));
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn concurrent_reservations_never_exceed_the_ceiling() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // 8 ledgers on 8 independent connections × 8 tasks each: 64 unit
            // reservations race against a ceiling of 50. Atomicity must admit
            // exactly 50 and refuse 14 — never oversubscribe.
            let mut tasks = Vec::new();
            for _ in 0..8 {
                let ledger = Arc::new(db.writer_ledger().await);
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
            assert_eq!(db.today_row().await, (50.0, 0.0));
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn reservations_survive_a_gateway_restart() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let before_restart = db.writer_ledger().await;
            let filled = before_restart
                .reserve(CEILING, CEILING)
                .await
                .expect("reserve");
            assert!(admitted(&filled));
            drop(before_restart);

            // A fresh ledger over a fresh connection — a restarted gateway —
            // still sees the exhausted day and refuses.
            let after_restart = db.writer_ledger().await;
            let refused = after_restart.reserve(1.0, CEILING).await.expect("reserve");
            assert!(!admitted(&refused));
            assert_eq!(db.today_row().await, (50.0, 0.0));
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn utc_rollover_restores_admission_capacity() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // Yesterday's ledger is exhausted; the UTC-day primary key makes
            // today a fresh row, so admission capacity returns at rollover.
            db.migrate
                .execute(
                    "INSERT INTO model_gateway_daily_spend (day, reserved_usd, attributed_usd) \
                     VALUES ((now() AT TIME ZONE 'utc')::date - 1, $1, 0)",
                    &[&CEILING],
                )
                .await
                .expect("seed yesterday's exhausted row");

            let ledger = db.writer_ledger().await;
            let outcome = ledger.reserve(1.0, CEILING).await.expect("reserve");
            assert!(admitted(&outcome));
            assert_eq!(db.today_row().await, (1.0, 0.0));
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn reconciliation_moves_reservation_into_attributed_spend() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let ledger = db.writer_ledger().await;

            let outcome = ledger.reserve(10.0, CEILING).await.expect("reserve");
            assert!(admitted(&outcome));

            // Actual metered cost replaces the matching slice of the
            // reservation.
            ledger.reconcile(2.5, 2.5).await.expect("reconcile");
            assert_eq!(db.today_row().await, (7.5, 2.5));

            // An over-release can never drive the reservation negative
            // (GREATEST guard backing the CHECK constraint).
            ledger.reconcile(5.0, 100.0).await.expect("reconcile");
            assert_eq!(db.today_row().await, (0.0, 7.5));
        })
    })
    .await;
}
