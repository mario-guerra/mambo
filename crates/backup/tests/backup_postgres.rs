//! Disposable-PostgreSQL conformance for the SALSA-3-23 backup pipeline
//! (discovery §13.2): the AC1 round trip — seed chained evidence → real
//! `pg_dump` → scratch restore → `evidence::verify_chain` clean →
//! `verified` manifest record; a corrupted dump detected as
//! `verification_failed`; scratch-database cleanup after success and
//! failure; and the crash-residue sweep.
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06,
//! `crates/alerter/tests/alerter_postgres.rs` precedent) every test
//! provisions its own **source** scratch database (prefix
//! `salsa_backup_src_`, deliberately distinct from the pipeline's
//! `salsa_backup_verify_` prefix) from `SALSA_TEST_ADMIN_DATABASE_URL`,
//! applies the evidence migration via `SALSA_TEST_MIGRATE_DATABASE_URL`,
//! seeds through `SALSA_TEST_WRITER_DATABASE_URL`, then drops everything
//! and asserts zero residue. `pg_dump`/`pg_restore` (PostgreSQL ≥ 16
//! client tools) must be on `PATH`. No test here ever touches a database
//! named `factory`.

mod common;

use std::future::Future;
use std::panic;
use std::pin::Pin;

use backup::manifest::{self, Status};
use backup::{config::Config, scratch};
use common::{scratch_dir, test_config};
use evidence::EvidenceStore;
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable source-database harness (SALSA_TEST_*_DATABASE_URL
// convention, after crates/alerter/tests/alerter_postgres.rs).
// ---------------------------------------------------------------------

/// The dev stack's `factory` database is production state, never a test
/// fixture (E3-06). Fail closed before any connection or DDL.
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

/// Unique, bounded (≤ 63 bytes), `[a-z0-9_]`-safe source-database name,
/// outside the pipeline's `salsa_backup_verify_` scratch prefix so the
/// sweep can never collect the source under test.
fn source_database_name() -> String {
    format!(
        "salsa_backup_src_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

/// Retargets a PostgreSQL URL at `database`, rejecting any `factory`
/// target before any connection. Diagnostics never include the URL.
fn retarget(url: &str, source: &str, database: &str) -> Result<String, String> {
    ensure_not_factory(database, "the harness retarget name")?;
    let (prefix, tail) = url
        .rsplit_once('/')
        .ok_or_else(|| format!("{source} must hold a PostgreSQL URL with a database path"))?;
    let (dbname, query) = match tail.split_once('?') {
        Some((dbname, query)) => (dbname, Some(query)),
        None => (tail, None),
    };
    ensure_not_factory(dbname, source)?;
    Ok(match query {
        Some(query) => format!("{prefix}/{database}?{query}"),
        None => format!("{prefix}/{database}"),
    })
}

/// Reads `environment` (fail closed when absent) and retargets it at
/// `database` through the factory guard.
fn guarded_url(environment: &str, database: &str) -> String {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    match retarget(&url, environment, database) {
        Ok(url) => url,
        Err(message) => panic!("{message}"),
    }
}

/// Handles passed to each test body: the writer pool for evidence
/// seeding and a backup `Config` whose admin URL targets the source
/// database (exactly the production shape, where the admin URL targets
/// `factory`).
struct SourceDb {
    writer: PgPool,
    config: Config,
}

type TestBody = Pin<Box<dyn Future<Output = ()> + Send>>;

/// The pipeline's crash-residue sweep is cluster-global by design
/// (every `salsa_backup_verify_*` database is a leftover to collect),
/// so concurrent attempts on one shared test cluster would sweep each
/// other's in-flight scratch databases. Serialize the gated tests.
static SWEEP_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Full disposable lifecycle: provision source → migrate → test →
/// cleanup → residue-check (source database and any
/// `salsa_backup_verify_*` leftovers).
async fn try_in_source_database(
    test: impl FnOnce(SourceDb) -> TestBody + Send + 'static,
) -> Result<(), tokio::task::JoinError> {
    let _gate = SWEEP_GATE.lock().await;
    let database = source_database_name();
    let admin_url = guarded_url("SALSA_TEST_ADMIN_DATABASE_URL", "postgres");
    let mut admin = PgConnection::connect(&admin_url)
        .await
        .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create source database");
    let migrate_url = guarded_url("SALSA_TEST_MIGRATE_DATABASE_URL", &database);
    let writer_url = guarded_url("SALSA_TEST_WRITER_DATABASE_URL", &database);
    let backup_admin_url = guarded_url("SALSA_TEST_ADMIN_DATABASE_URL", &database);

    let outcome = tokio::spawn(async move {
        let migrate = PgPool::connect(&migrate_url).await.expect("migrate pool");
        sqlx::raw_sql(include_str!(
            "../../evidence/migrations/0001_evidence_store.sql"
        ))
        .execute(&migrate)
        .await
        .expect("migrate: apply the evidence migration");
        migrate.close().await;
        let writer = PgPool::connect(&writer_url).await.expect("writer pool");
        let dir = scratch_dir("backup-postgres");
        let config = test_config(&backup_admin_url, &dir, &[]);
        test(SourceDb { writer, config }).await;
    })
    .await;

    // WITH (FORCE) terminates any pooled connection the body left
    // behind; then both residue checks.
    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&mut admin)
        .await
        .unwrap_or_else(|error| panic!("cleanup: drop source database {database}: {error}"));
    let residue: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
            .bind(&database)
            .fetch_one(&mut admin)
            .await
            .expect("residue-check: query pg_database");
    assert_eq!(
        residue, 0,
        "residue-check: source database {database} still exists after teardown"
    );
    assert_no_verify_scratch_residue(&admin_url).await;
    outcome
}

async fn in_source_database(test: impl FnOnce(SourceDb) -> TestBody + Send + 'static) {
    if let Err(error) = try_in_source_database(test).await {
        match error.try_into_panic() {
            Ok(payload) => panic::resume_unwind(payload),
            Err(error) => panic!("test: backup test task failed: {error}"),
        }
    }
}

async fn assert_no_verify_scratch_residue(admin_url: &str) {
    let mut admin = PgConnection::connect(admin_url)
        .await
        .expect("residue-check: admin connection");
    let leftovers: Vec<String> =
        sqlx::query_scalar("SELECT datname FROM pg_database WHERE datname LIKE $1")
            .bind(format!("{}%", scratch::SCRATCH_PREFIX))
            .fetch_all(&mut admin)
            .await
            .expect("residue-check: query pg_database for verify scratches");
    assert!(
        leftovers.is_empty(),
        "residue-check: scratch verify databases left behind: {leftovers:?}"
    );
}

fn v0_envelope(request_id: &str, status: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema_version": "evidence-envelope.v0",
        "request_id": request_id,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T1", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": { "status": status },
    }))
    .expect("serializable fixture")
}

/// Seeds a short hash-chained evidence history through the production
/// writer path.
async fn seed_chain(db: &SourceDb, envelopes: usize) {
    let store = EvidenceStore::new(db.writer.clone());
    for _ in 0..envelopes {
        store
            .append(&v0_envelope(&Uuid::now_v7().to_string(), "pending"))
            .await
            .expect("seed: append evidence envelope");
    }
}

// ---------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------

/// AC1 round trip: chained evidence → `pg_dump` → scratch restore →
/// `verify_chain` clean → a `verified` manifest record referencing a
/// published dump, and no scratch residue.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn round_trip_dump_restore_verify_records_verified() {
    in_source_database(|db| {
        Box::pin(async move {
            seed_chain(&db, 3).await;
            let outcome = backup::run_attempt(&db.config).await;
            assert_eq!(
                outcome.record.status,
                Status::Verified,
                "warnings: {:?}, error: {:?}",
                outcome.warnings,
                outcome.record.error
            );
            assert!(outcome.recorded);
            let filename = outcome.record.filename.clone().expect("published filename");
            let dump_path = db.config.backup_dir.join(&filename);
            assert!(dump_path.exists(), "published dump exists");
            let (sha256, size) = backup::sha256_and_size(&dump_path).unwrap();
            assert_eq!(outcome.record.sha256.as_deref(), Some(sha256.as_str()));
            assert_eq!(outcome.record.size_bytes, Some(size));
            let records = manifest::read(&db.config.manifest_path()).unwrap();
            assert_eq!(records.last(), Some(&outcome.record));

            // Cleanup after success: no verify scratch remains.
            assert_no_verify_scratch_residue(&db.config.admin_database_url).await;
        })
    })
    .await;
}

/// A corrupted dump is detected: `pg_restore --exit-on-error` fails on
/// flipped bytes and the attempt records `verification_failed` — while
/// the scratch database is still cleaned up.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn a_corrupted_dump_is_detected_as_verification_failed() {
    in_source_database(|db| {
        Box::pin(async move {
            seed_chain(&db, 2).await;
            // A genuine dump first, then corrupt a copy of its bytes.
            let genuine = backup::run_attempt(&db.config).await;
            assert_eq!(genuine.record.status, Status::Verified);
            let genuine_path = db
                .config
                .backup_dir
                .join(genuine.record.filename.as_deref().unwrap());
            let mut bytes = std::fs::read(&genuine_path).expect("read the genuine dump");
            let mid = bytes.len() / 2;
            let end = (mid + 64).min(bytes.len());
            for byte in &mut bytes[mid..end] {
                *byte ^= 0xFF;
            }

            // Inject the corrupted bytes as the "dump" output.
            let outcome = backup::run_attempt_with(&db.config, move |tmp_path| async move {
                std::fs::write(&tmp_path, &bytes).map_err(|error| error.to_string())
            })
            .await;
            assert_eq!(
                outcome.record.status,
                Status::VerificationFailed,
                "error: {:?}",
                outcome.record.error
            );
            assert!(outcome.recorded);
            // The corrupted artifact is still published and recorded so
            // an operator can inspect it; the record carries the error.
            assert!(outcome.record.error.is_some());

            // Cleanup after failure: no verify scratch remains.
            assert_no_verify_scratch_residue(&db.config.admin_database_url).await;
        })
    })
    .await;
}

/// A broken evidence chain in the source is carried into the dump and
/// caught by `verify_chain` on the restored copy: the backup pipeline
/// verifies integrity, not just restorability.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn a_broken_source_chain_fails_verification_on_the_restored_copy() {
    in_source_database(|db| {
        Box::pin(async move {
            seed_chain(&db, 2).await;
            // Corrupt the stored chain as the admin role — the writer
            // role deliberately has no UPDATE grant (append-only store).
            let mut admin = PgConnection::connect(&db.config.admin_database_url)
                .await
                .expect("tamper: admin connection");
            sqlx::query("UPDATE evidence_records SET record_hash = repeat('d', 64) WHERE seq = 1")
                .execute(&mut admin)
                .await
                .expect("tamper with the seeded chain");
            let outcome = backup::run_attempt(&db.config).await;
            assert_eq!(
                outcome.record.status,
                Status::VerificationFailed,
                "error: {:?}",
                outcome.record.error
            );
            let error = outcome.record.error.as_deref().unwrap();
            assert!(error.contains("broken evidence chain"), "{error}");
        })
    })
    .await;
}

/// The crash-residue sweep: a leftover `salsa_backup_verify_*` database
/// from a simulated crash is collected by the next attempt.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn the_sweep_collects_leftover_verify_scratch_databases() {
    in_source_database(|db| {
        Box::pin(async move {
            seed_chain(&db, 1).await;
            let admin = scratch::admin_pool(&db.config.admin_database_url).expect("admin pool");
            let leftover = scratch::scratch_name();
            scratch::create(&admin, &leftover)
                .await
                .expect("plant a leftover scratch database");
            admin.close().await;

            let outcome = backup::run_attempt(&db.config).await;
            assert_eq!(outcome.record.status, Status::Verified);
            assert!(
                outcome
                    .warnings
                    .iter()
                    .any(|warning| warning.contains("swept leftover")),
                "warnings: {:?}",
                outcome.warnings
            );
            assert_no_verify_scratch_residue(&db.config.admin_database_url).await;
        })
    })
    .await;
}

/// Retention over real attempts: with `retain = 1`, the second verified
/// dump evicts the first, and the newest always survives.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn retention_prunes_surplus_verified_dumps_across_real_attempts() {
    in_source_database(|db| {
        Box::pin(async move {
            seed_chain(&db, 1).await;
            let config = test_config(
                &db.config.admin_database_url,
                &db.config.backup_dir,
                &[("SALSA_BACKUP_RETAIN_VERIFIED", "1")],
            );
            let first = backup::run_attempt(&config).await;
            assert_eq!(first.record.status, Status::Verified);
            assert!(first.deleted.is_empty(), "the only dump is never deleted");
            let first_name = first.record.filename.clone().unwrap();

            let second = backup::run_attempt(&config).await;
            assert_eq!(second.record.status, Status::Verified);
            let second_name = second.record.filename.clone().unwrap();
            assert_eq!(second.deleted, vec![first_name.clone()]);
            assert!(!config.backup_dir.join(&first_name).exists());
            assert!(config.backup_dir.join(&second_name).exists());
        })
    })
    .await;
}
