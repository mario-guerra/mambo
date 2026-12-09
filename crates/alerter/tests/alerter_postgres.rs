//! Disposable-PostgreSQL conformance for the SALSA-3-20 alerter
//! (discovery §12.10): broken-chain → `chain_broken` fired; queue depth
//! and unreadable fixtures → queue conditions fired; a spend row over
//! the warning fraction → `daily_spend_warning` fired; the **no-write
//! proof** — an `INSERT` attempted through the alerter's read-only pool
//! fails with `read-only transaction`; and recovery E2E.
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06,
//! `crates/runs/tests/runs_postgres.rs` precedent) every test provisions
//! its own scratch database from `MAMBO_TEST_ADMIN_DATABASE_URL`, applies
//! the evidence/intake/approvals/model-gateway migrations via
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, exercises the alerter through its
//! own `read_only_pool` over `MAMBO_TEST_WRITER_DATABASE_URL`, then drops
//! the database and asserts zero residue. No test here ever touches a
//! database named `factory`.

mod common;

use std::collections::HashMap;
use std::future::Future;
use std::panic;
use std::path::Path;
use std::pin::Pin;

use alerter::channel::LocalJsonlSink;
use alerter::checks::{self, CycleInput};
use alerter::config::Config;
use alerter::state::Engine;
use chrono::Utc;
use common::scratch_dir;
use evidence::EvidenceStore;
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable scratch-database harness (MAMBO_TEST_*_DATABASE_URL
// convention, after crates/runs/tests/runs_postgres.rs).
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

/// Unique, bounded (≤ 63 bytes), `[a-z0-9_]`-safe scratch identifier.
fn scratch_database_name() -> String {
    format!(
        "mambo_alerter_{}_{}",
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

/// Scratch-database handles passed to each test body: the migrate-role
/// pool (seeding, fixtures, timestamp control), the writer-role pool
/// (production-path seeding), and the writer URL the alerter's own
/// `read_only_pool` is built from.
struct ScratchDb {
    migrate: PgPool,
    writer: PgPool,
    writer_url: String,
}

type TestBody = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Full disposable lifecycle: provision → migrate → test → cleanup →
/// residue-check.
async fn try_in_scratch_database(
    test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static,
) -> Result<(), tokio::task::JoinError> {
    let database = scratch_database_name();
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    let migrate_url = guarded_url("MAMBO_TEST_MIGRATE_DATABASE_URL", &database);
    let writer_url = guarded_url("MAMBO_TEST_WRITER_DATABASE_URL", &database);

    let outcome = tokio::spawn(async move {
        let migrate = PgPool::connect(&migrate_url).await.expect("migrate pool");
        for sql in [
            include_str!("../../evidence/migrations/0001_evidence_store.sql"),
            include_str!("../../intake/migrations/0001_intake_records.sql"),
            include_str!("../../approvals/migrations/0001_approvals.sql"),
            include_str!("../../model-gateway/migrations/0002_daily_spend_ledger.sql"),
        ] {
            sqlx::raw_sql(sql)
                .execute(&migrate)
                .await
                .expect("migrate: apply migration to the scratch database");
        }
        let writer = PgPool::connect(&writer_url).await.expect("writer pool");
        test(ScratchDb {
            migrate,
            writer,
            writer_url,
        })
        .await;
    })
    .await;

    // WITH (FORCE) terminates any pooled connection the body left behind.
    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&mut admin)
        .await
        .unwrap_or_else(|error| panic!("cleanup: drop scratch database {database}: {error}"));
    let residue: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
            .bind(&database)
            .fetch_one(&mut admin)
            .await
            .expect("residue-check: query pg_database");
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
            Err(error) => panic!("test: alerter test task failed: {error}"),
        }
    }
}

// ---------------------------------------------------------------------
// Fixture helpers.
// ---------------------------------------------------------------------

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

async fn seed_evidence(db: &ScratchDb, envelope: &[u8]) -> i64 {
    let (seq, _hash) = EvidenceStore::new(db.writer.clone())
        .append(envelope)
        .await
        .expect("seed: append evidence envelope");
    seq
}

/// Inserts a stored record whose envelope bytes are not valid JSON (the
/// unreadable fixture). Direct SQL through the table owner.
async fn seed_unreadable(db: &ScratchDb, seq: i64, request_id: &str) {
    sqlx::query(
        "INSERT INTO evidence_records (seq, request_id, prev_record_hash, record_hash, envelope) \
         VALUES ($1, $2::uuid, repeat('a', 64), repeat('b', 64), $3)",
    )
    .bind(seq)
    .bind(request_id)
    .bind(b"not json".as_slice())
    .execute(&db.migrate)
    .await
    .expect("seed: insert unreadable evidence record");
}

async fn seed_intake(db: &ScratchDb, request_id: &str) {
    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, submitted_at, \
         risk_tier, target_refs, policy_rule, policy_decision, disposition, admitted_at) \
         VALUES ($1::uuid, $2, 'operator/mario', CURRENT_TIMESTAMP, 'T1', '[]'::jsonb, \
         'risk-tiers.v0', 'auto-proceed', 'admitted', CURRENT_TIMESTAMP)",
    )
    .bind(request_id)
    .bind(format!("sha256:{}", "c".repeat(64)))
    .execute(&db.migrate)
    .await
    .expect("seed: insert intake record");
}

/// Upserts today's (UTC) spend-ledger row through the table owner.
async fn seed_spend(db: &ScratchDb, reserved_usd: f64, attributed_usd: f64) {
    sqlx::query(
        "INSERT INTO model_gateway_daily_spend (day, reserved_usd, attributed_usd) \
         VALUES ((now() AT TIME ZONE 'utc')::date, $1, $2) \
         ON CONFLICT (day) DO UPDATE SET reserved_usd = $1, attributed_usd = $2",
    )
    .bind(reserved_usd)
    .bind(attributed_usd)
    .execute(&db.migrate)
    .await
    .expect("seed: upsert daily spend row");
}

// ---------------------------------------------------------------------
// One-cycle driver: the production assembly path over the alerter's own
// read-only pool, delivering to the real local JSONL sink.
// ---------------------------------------------------------------------

/// Builds an alerter config whose database URL is the scratch writer URL
/// and whose paths live in `dir`; `extra` overlays threshold overrides.
fn test_config(db: &ScratchDb, dir: &Path, extra: &[(&str, &str)]) -> Config {
    let repository_root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    // A fresh verified backup manifest keeps the (filesystem-only)
    // backup check quiet, so this suite's transition assertions stay
    // focused on the database-backed checks under test.
    let manifest_path = dir.join("backup-manifest.jsonl");
    std::fs::write(
        &manifest_path,
        format!(
            "{{\"schema\":\"salsa-backup-manifest.v1\",\"at\":\"{}\",\"status\":\"verified\",\
             \"filename\":\"factory-fixture.dump\",\"size_bytes\":10,\"sha256\":\"{}\",\
             \"error\":null}}\n",
            Utc::now().to_rfc3339(),
            "a".repeat(64)
        ),
    )
    .expect("write the backup-manifest fixture");
    let mut vars = HashMap::from([
        (
            "FACTORY_WRITER_DATABASE_URL".to_owned(),
            db.writer_url.clone(),
        ),
        (
            "MAMBO_ALERTER_ALERTS_PATH".to_owned(),
            dir.join("alerts.jsonl").to_string_lossy().into_owned(),
        ),
        (
            "MAMBO_ALERTER_STATE_PATH".to_owned(),
            dir.join("state.jsonl").to_string_lossy().into_owned(),
        ),
        (
            "MAMBO_ALERTER_CONFIG_ROOT".to_owned(),
            repository_root.to_owned(),
        ),
        (
            "MAMBO_ALERTER_BACKUP_MANIFEST_PATH".to_owned(),
            manifest_path.to_string_lossy().into_owned(),
        ),
    ]);
    for (key, value) in extra {
        vars.insert((*key).to_owned(), (*value).to_owned());
    }
    Config::from_vars(&vars).expect("valid test config")
}

/// Runs exactly one production check cycle: the three check adapters over
/// the alerter's read-only pool, `assemble`, and engine delivery to the
/// local sink. Returns the cycle's transitions.
async fn run_one_cycle(config: &Config, pool: &PgPool, engine: &mut Engine) -> Vec<String> {
    let routing_table_path = config.routing_table_path();
    let (chain, queue, spend) = tokio::join!(
        checks::chain::run(pool),
        checks::queue::run(pool),
        checks::spend::run(pool, &routing_table_path),
    );
    let input = CycleInput {
        chain,
        queue,
        spend,
        // The real filesystem check against the configured manifest path
        // (each test controls the fixture file or its absence).
        backup: checks::backup::run(&config.backup_manifest_path, Utc::now()),
        // No Restate instance participates in the Postgres suite; the
        // failed-invocation check is covered by its unit fixtures and the
        // engine tri-state regression.
        invocations: Ok(vec![]),
        merge: Ok(vec![]),
    };
    let assembled = checks::assemble(config, input);
    let sink = LocalJsonlSink::new(config.alerts_path.clone());
    let report = engine
        .process(Utc::now(), assembled.observations, &sink)
        .await;
    assert_eq!(report.counts.failed, 0, "local sink delivery never fails");
    report.transitions
}

/// Reads the delivered alert lines and echoes them (exit-note evidence).
fn delivered_lines(config: &Config, label: &str) -> Vec<serde_json::Value> {
    let contents = std::fs::read_to_string(&config.alerts_path).unwrap_or_default();
    let lines: Vec<serde_json::Value> = contents
        .lines()
        .map(|line| serde_json::from_str(line).expect("sink lines are complete JSON"))
        .collect();
    for line in contents.lines() {
        println!("[{label}] {line}");
    }
    lines
}

fn find<'a>(lines: &'a [serde_json::Value], kind: &str, condition: &str) -> &'a serde_json::Value {
    lines
        .iter()
        .find(|line| line["kind"] == kind && line["condition"] == condition)
        .unwrap_or_else(|| panic!("expected a {kind} {condition} alert line"))
}

// ---------------------------------------------------------------------
// Gated tests.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn broken_chain_fires_chain_broken() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let dir = scratch_dir("pg-chain");
            let first = Uuid::now_v7().to_string();
            let second = Uuid::now_v7().to_string();
            seed_evidence(&db, &v0_envelope(&first, "pending")).await;
            let tampered_seq = seed_evidence(&db, &v0_envelope(&second, "pending")).await;
            // Tamper through the table owner (the production writer role
            // cannot): the stored envelope no longer matches its hash.
            sqlx::query("UPDATE evidence_records SET envelope = $1 WHERE seq = $2")
                .bind(b"tampered".as_slice())
                .bind(tampered_seq)
                .execute(&db.migrate)
                .await
                .expect("fixture: corrupt the stored envelope");

            let config = test_config(&db, &dir, &[]);
            let pool = alerter::read_only_pool(&config.database_url).expect("read-only pool");
            let mut engine = Engine::from_journal(&config.state_path, 21_600).unwrap();
            let transitions = run_one_cycle(&config, &pool, &mut engine).await;
            assert!(
                transitions.contains(&"fired:chain_broken".to_owned()),
                "{transitions:?}"
            );
            let lines = delivered_lines(&config, "chain");
            let fired = find(&lines, "fired", "chain_broken");
            assert_eq!(fired["schema"], "mambo-alert.v2");
            assert_eq!(fired["check"], "chain");
            assert_eq!(fired["detail"]["seq"], tampered_seq);
            assert_eq!(fired["detail"]["reason"], "record_hash_mismatch");
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn queue_depth_and_unreadable_fixtures_fire() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let dir = scratch_dir("pg-queue");
            // One admitted intake row with no evidence: in-flight/planning.
            let in_flight = Uuid::now_v7().to_string();
            seed_intake(&db, &in_flight).await;
            // One unreadable stored record: escalated/unreadable.
            let unreadable = Uuid::now_v7().to_string();
            seed_unreadable(&db, 1, &unreadable).await;

            // Thresholds lowered to zero so depth strictly exceeds them.
            let config = test_config(&db, &dir, &[("MAMBO_ALERTER_IN_FLIGHT_MAX", "0")]);
            let pool = alerter::read_only_pool(&config.database_url).expect("read-only pool");
            let mut engine = Engine::from_journal(&config.state_path, 21_600).unwrap();
            let transitions = run_one_cycle(&config, &pool, &mut engine).await;
            for expected in [
                "fired:queue_in_flight_depth",
                "fired:queue_unreadable",
                "fired:queue_escalated",
            ] {
                assert!(
                    transitions.contains(&expected.to_owned()),
                    "missing {expected}: {transitions:?}"
                );
            }
            let lines = delivered_lines(&config, "queue");
            let depth = find(&lines, "fired", "queue_in_flight_depth");
            assert_eq!(depth["detail"]["count"], 1);
            assert_eq!(depth["detail"]["max"], 0);
            let unreadable_line = find(&lines, "fired", "queue_unreadable");
            assert_eq!(
                unreadable_line["detail"]["request_ids"],
                json!([unreadable])
            );
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn daily_spend_over_the_fraction_fires_and_recovers() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let dir = scratch_dir("pg-spend");
            // reserved + attributed = 45.0 ≥ 0.8 × 50.0 (routing.v2.toml).
            seed_spend(&db, 30.0, 15.0).await;

            let config = test_config(&db, &dir, &[]);
            let pool = alerter::read_only_pool(&config.database_url).expect("read-only pool");
            let mut engine = Engine::from_journal(&config.state_path, 21_600).unwrap();
            let transitions = run_one_cycle(&config, &pool, &mut engine).await;
            assert!(
                transitions.contains(&"fired:daily_spend_warning".to_owned()),
                "{transitions:?}"
            );
            let lines = delivered_lines(&config, "spend");
            let fired = find(&lines, "fired", "daily_spend_warning");
            assert_eq!(fired["detail"]["spent_usd"], 45.0);
            assert_eq!(fired["detail"]["ceiling_usd"], 50.0);

            // Recovery E2E: spend back under the fraction → exactly one
            // recovered event, then quiet.
            seed_spend(&db, 1.0, 1.0).await;
            let transitions = run_one_cycle(&config, &pool, &mut engine).await;
            assert_eq!(
                transitions,
                vec!["recovered:daily_spend_warning".to_owned()]
            );
            let transitions = run_one_cycle(&config, &pool, &mut engine).await;
            assert!(transitions.is_empty(), "{transitions:?}");
            let lines = delivered_lines(&config, "spend-recovery");
            let recovered = find(&lines, "recovered", "daily_spend_warning");
            assert_eq!(recovered["check"], "spend");
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line["kind"] == "recovered")
                    .count(),
                1,
                "exactly one recovered event"
            );
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn writes_through_the_alerter_pool_are_rejected_as_read_only() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let pool = alerter::read_only_pool(&db.writer_url).expect("read-only pool");
            // The writer role holds INSERT grants on this table, so the
            // rejection can only come from the connection-level
            // `default_transaction_read_only = on` option.
            let error = sqlx::query(
                "INSERT INTO model_gateway_daily_spend (day, reserved_usd, attributed_usd) \
                 VALUES ((now() AT TIME ZONE 'utc')::date, 1.0, 1.0)",
            )
            .execute(&pool)
            .await
            .expect_err("INSERT through the alerter pool must fail");
            let message = error.to_string();
            assert!(
                message.contains("read-only transaction"),
                "expected a read-only rejection, got: {message}"
            );
            // The same statement through the plain writer pool succeeds,
            // proving the fixture itself is valid.
            sqlx::query(
                "INSERT INTO model_gateway_daily_spend (day, reserved_usd, attributed_usd) \
                 VALUES ((now() AT TIME ZONE 'utc')::date, 1.0, 1.0)",
            )
            .execute(&db.writer)
            .await
            .expect("the ordinary writer pool can insert");
        })
    })
    .await;
}
