//! Database-gated proof for SALSA-3-11: a lint-refused `plan` submission
//! leaves ZERO durable residue anywhere in the factory schema — no intake
//! record, no dispatch correlation, no model-gateway attribution, no
//! daily-spend movement, no evidence record, and no queued run.
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06) the test
//! provisions its own scratch database from
//! `MAMBO_TEST_ADMIN_DATABASE_URL`, applies the intake, model-gateway,
//! evidence, and run-state migrations via `MAMBO_TEST_MIGRATE_DATABASE_URL`, serves
//! intake over `MAMBO_TEST_WRITER_DATABASE_URL`, then drops the database
//! and asserts zero residue. No test here ever touches a database named
//! `factory`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::str::FromStr;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header::AUTHORIZATION};
use intake::{EngineInitiator, IntakeState, IntakeStore, WorkflowInitiator, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
use tower::ServiceExt;

const REQUEST_ID: &str = "018f47a1-7b6c-7abc-8def-0123456789ab";
const TARGET_REPO: &str = "example/service";

// ---------------------------------------------------------------------
// Factory-database guard (normative pattern:
// crates/model-gateway/tests/ledger_postgres.rs). Fail closed before any
// connection or DDL; diagnostics never include URLs or credentials.
// ---------------------------------------------------------------------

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

/// Parses the URL in `environment`, rejects any `factory` target (the
/// URL's own database name and the retarget name), then retargets the
/// connection at `database`.
fn guarded_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    let options = PgConnectOptions::from_str(&url)
        .unwrap_or_else(|_| panic!("{environment} must hold a parseable PostgreSQL URL"));
    if let Some(configured) = options.get_database()
        && let Err(message) = ensure_not_factory(configured, environment)
    {
        panic!("{message}");
    }
    if let Err(message) = ensure_not_factory(database, "the harness retarget name") {
        panic!("{message}");
    }
    options.database(database)
}

// ---------------------------------------------------------------------
// Harness regression coverage — no database required, never ignored.
// ---------------------------------------------------------------------

#[test]
fn factory_database_is_rejected_by_the_guard() {
    assert!(ensure_not_factory("factory", "a test").is_err());
    assert!(ensure_not_factory("FACTORY", "a test").is_err());
    assert!(ensure_not_factory("mambo_intake_lint_1_2_3", "a test").is_ok());
    let error = ensure_not_factory("factory", "a test").unwrap_err();
    assert!(error.contains("factory"), "{error}");
}

// ---------------------------------------------------------------------
// Disposable scratch-database harness (MAMBO_TEST_*_DATABASE_URL
// convention, after crates/intake/tests/postgres.rs).
// ---------------------------------------------------------------------

struct Disposable {
    writer: PgPool,
    migrator: PgPool,
    maintenance: PgPool,
    database: String,
}

async fn disposable_db() -> Disposable {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let database = format!(
        "mambo_intake_lint_{}_{unique}_{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    let maintenance =
        PgPool::connect_with(guarded_options("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();
    let migrator = PgPool::connect_with(guarded_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    // The full set of request-correlated factory tables: intake admission,
    // model-gateway attribution + daily spend, and the evidence store.
    for migration in [
        include_str!("../migrations/0001_intake_records.sql"),
        include_str!("../migrations/0002_declared_ticket_path.sql"),
        include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
        include_str!("../../model-gateway/migrations/0002_daily_spend_ledger.sql"),
        include_str!("../../evidence/migrations/0001_evidence_store.sql"),
        include_str!("../../run-state/migrations/0001_run_state.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&migrator).await.unwrap();
    }
    let writer = PgPool::connect_with(guarded_options("MAMBO_TEST_WRITER_DATABASE_URL", &database))
        .await
        .unwrap();
    Disposable {
        writer,
        migrator,
        maintenance,
        database,
    }
}

impl Disposable {
    async fn drop_database(self) {
        self.writer.close().await;
        self.migrator.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.maintenance)
            .await
            .unwrap();
        let residue: i64 =
            sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
                .bind(&self.database)
                .fetch_one(&self.maintenance)
                .await
                .expect("residue-check: query pg_database");
        assert_eq!(
            residue, 0,
            "residue-check: scratch database {} still exists after teardown",
            self.database
        );
        self.maintenance.close().await;
    }
}

// ---------------------------------------------------------------------
// Fixtures.
// ---------------------------------------------------------------------

fn run_git<const N: usize>(path: &PathBuf, args: [&str; N]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A single-commit git repository whose only ticket breaks the normative
/// template comprehensively.
fn fixture_repository() -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "mambo-intake-lint-git-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(path.join("docs/tickets")).expect("create fixture repo");
    run_git(&path, ["init", "-q"]);
    run_git(&path, ["config", "user.name", "Intake Test"]);
    run_git(
        &path,
        ["config", "user.email", "intake-test@example.invalid"],
    );
    std::fs::write(path.join("docs/tickets/broken.md"), "# not a ticket\n")
        .expect("write ticket fixture");
    run_git(&path, ["add", "."]);
    run_git(&path, ["commit", "-qm", "fixture"]);
    path
}

fn plan_request() -> Value {
    json!({
        "schema_version": "request-envelope.v0",
        "id": REQUEST_ID,
        "created_at": "2026-11-17T12:00:00Z",
        "type": "plan",
        "requester": {"principal": "operator", "kind": "human"},
        "purpose": "Plan the ticket",
        "targets": [{
            "repo": TARGET_REPO,
            "ref": "HEAD",
            "paths": ["docs/tickets/broken.md"]
        }],
        "outcome": "Plan produced",
        "risk": {"tier": "T0", "reversibility": "reversible"},
        "authority": {"max_credential_ttl_seconds": 300},
        "budgets": {"wall_time_seconds": 60, "cost_usd": 1.0},
        "execution_profile": {"plane_requirements": ["macos"]},
        "rollout_profile": "plan-only"
    })
}

// ---------------------------------------------------------------------
// The gated proof.
// ---------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn a_lint_refused_plan_leaves_zero_durable_residue_and_dispatches_nothing() {
    let db = disposable_db().await;
    let repository = fixture_repository();

    let state = IntakeState::new(
        "secret",
        HashMap::from([(TARGET_REPO.to_owned(), repository.clone())]),
        WorkflowInitiator::Engine(EngineInitiator {
            checkout_ref: "mambo".to_owned(),
            context_budget_bytes: 524_288,
        }),
        IntakeStore::Postgres(db.writer.clone()),
    )
    .expect("valid intake state");

    let response = router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/requests")
                .header(AUTHORIZATION, "Bearer secret")
                .header("content-type", "application/json")
                .body(Body::from(plan_request().to_string()))
                .expect("build HTTP request"),
        )
        .await
        .expect("router response");
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body: Value = serde_json::from_slice(
        &to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response"),
    )
    .expect("JSON refusal body");
    assert_eq!(body["kind"], "ticket_lint");
    assert!(
        !body["violations"]
            .as_array()
            .expect("violations array")
            .is_empty()
    );

    // Zero durable residue, table by table.
    for (label, query) in [
        (
            "intake_records",
            "SELECT COUNT(*)::bigint FROM intake_records WHERE request_id = $1::uuid",
        ),
        (
            "intake_dispatches",
            "SELECT COUNT(*)::bigint FROM intake_dispatches WHERE request_id = $1::uuid",
        ),
        (
            "model_gateway_attribution",
            "SELECT COUNT(*)::bigint FROM model_gateway_attribution WHERE request_id = $1",
        ),
        (
            "evidence_records",
            "SELECT COUNT(*)::bigint FROM evidence_records WHERE request_id = $1::uuid",
        ),
        (
            "run_state",
            "SELECT COUNT(*)::bigint FROM run_state WHERE run_key = $1",
        ),
    ] {
        let rows: i64 = sqlx::query_scalar(query)
            .bind(REQUEST_ID)
            .fetch_one(&db.writer)
            .await
            .unwrap_or_else(|error| panic!("count {label}: {error}"));
        assert_eq!(rows, 0, "{label} must hold nothing for a refused request");
    }
    // The spend ledger is day-keyed (no request correlation): in this
    // isolated scratch database the WHOLE table must be untouched.
    let spend_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM model_gateway_daily_spend")
            .fetch_one(&db.writer)
            .await
            .expect("count model_gateway_daily_spend");
    assert_eq!(spend_rows, 0, "no spend movement for a refused request");

    std::fs::remove_dir_all(repository).expect("remove fixture repo");
    db.drop_database().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn engine_admission_enqueues_atomically_and_rolls_back_on_queue_failure() {
    let db = disposable_db().await;
    let repository = fixture_repository();
    let state = IntakeState::new(
        "secret",
        HashMap::from([(TARGET_REPO.to_owned(), repository.clone())]),
        WorkflowInitiator::Engine(EngineInitiator {
            checkout_ref: "mambo".to_owned(),
            context_budget_bytes: 524_288,
        }),
        IntakeStore::Postgres(db.writer.clone()),
    )
    .expect("valid intake state");
    let app = router(state);
    let mut envelope = plan_request();
    envelope["type"] = json!("implement");
    for _ in 0..2 {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/requests")
                    .header(AUTHORIZATION, "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(envelope.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap())
                .unwrap();
        assert_eq!(body["invocation_id"], format!("run-state:{REQUEST_ID}"));
    }
    let payload: String =
        sqlx::query_scalar("SELECT payload::text FROM run_state WHERE run_key = $1")
            .bind(REQUEST_ID)
            .fetch_one(&db.writer)
            .await
            .unwrap();
    let payload: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(payload["request"]["request"]["id"], REQUEST_ID);
    assert_eq!(payload["request"]["checkout_ref"], "mambo");
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM run_state WHERE run_key = $1")
            .bind(REQUEST_ID)
            .fetch_one(&db.writer)
            .await
            .unwrap();
    assert_eq!(count, 1);

    sqlx::raw_sql("REVOKE INSERT ON run_state FROM factory_writer")
        .execute(&db.migrator)
        .await
        .unwrap();
    let failed_id = "018f47a1-7b6c-7abc-8def-0123456789ac";
    envelope["id"] = json!(failed_id);
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/requests")
                .header(AUTHORIZATION, "Bearer secret")
                .header("content-type", "application/json")
                .body(Body::from(envelope.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*)::bigint FROM intake_records WHERE request_id = $1::uuid",
    )
    .bind(failed_id)
    .fetch_one(&db.writer)
    .await
    .unwrap();
    assert_eq!(count, 0, "queue failure must roll back admission");
    std::fs::remove_dir_all(repository).expect("remove fixture repo");
    db.drop_database().await;
}
