//! Database-gated tests for the SALSA-3-33 dispatch-visibility write
//! (`orchestration::execution::dispatch::record_dispatch`): a single
//! best-effort index-metadata insert at submission time that carries the
//! planning intake's declared ticket path and risk tier. Not evidence —
//! the evidence chain is untouched by this table.
//!
//! `#[ignore]`d per the disposable-database convention (see
//! `execution_state.rs`): each test provisions its own throwaway database
//! from `MAMBO_TEST_ADMIN_DATABASE_URL`, migrates through
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, writes through
//! `MAMBO_TEST_WRITER_DATABASE_URL`, then drops the database.

use std::str::FromStr;

use orchestration::execution::ExecutionRequest;
use orchestration::execution::dispatch::{persist_request_envelope, record_dispatch};
use sqlx::postgres::PgConnectOptions;
use sqlx::{PgPool, Row};
use uuid::Uuid;

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

struct Disposable {
    writer: PgPool,
    migrator: PgPool,
    maintenance: PgPool,
    database: String,
}

async fn disposable_db() -> Disposable {
    let database = format!(
        "mambo_dispatch_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    );
    let maintenance = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();
    let migrator = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    // The dispatch insert joins intake_records and names
    // `declared_ticket_path`, so it requires the full registry order the
    // production migrator guarantees: intake 0001+0002 before
    // orchestration 0002.
    for sql in [
        include_str!("../../intake/migrations/0001_intake_records.sql"),
        include_str!("../../intake/migrations/0002_declared_ticket_path.sql"),
        include_str!("../migrations/0002_execution_dispatches.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&migrator).await.unwrap();
    }
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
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
        self.maintenance.close().await;
    }
}

async fn seed_intake(
    migrator: &PgPool,
    request_id: Uuid,
    risk_tier: &str,
    declared_ticket_path: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, \
         submitted_at, risk_tier, target_refs, policy_rule, policy_decision, disposition, \
         admitted_at) VALUES ($1::uuid, $2, 'operator/mario', now(), $3, '[]'::jsonb, \
         'risk-tiers.v0', 'auto-proceed', 'admitted', now())",
    )
    .bind(request_id.to_string())
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind(risk_tier)
    .execute(migrator)
    .await
    .unwrap();
    if let Some(path) = declared_ticket_path {
        sqlx::query(
            "UPDATE intake_records SET declared_ticket_path = $1 WHERE request_id = $2::uuid",
        )
        .bind(path)
        .bind(request_id.to_string())
        .execute(migrator)
        .await
        .unwrap();
    }
}

async fn dispatch_row(
    writer: &PgPool,
    request_id: Uuid,
) -> (String, Option<String>, Option<String>) {
    let row = sqlx::query(
        "SELECT planning_request_id::text AS planning_request_id, ticket_path, risk_tier \
         FROM execution_dispatches WHERE request_id = $1::uuid",
    )
    .bind(request_id.to_string())
    .fetch_one(writer)
    .await
    .unwrap();
    (
        row.get("planning_request_id"),
        row.get("ticket_path"),
        row.get("risk_tier"),
    )
}

/// The dispatch row carries the planning intake's declared ticket path and
/// risk tier, and empty declared paths normalize to NULL (the read model's
/// `unknown`), never the empty string.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn record_dispatch_carries_the_planning_tickets_path_and_tier() {
    let db = disposable_db().await;

    let planning = Uuid::now_v7();
    let execution = Uuid::now_v7();
    seed_intake(
        &db.migrator,
        planning,
        "T2",
        Some("docs/tickets/phase-3/SALSA-3-33-work-item-status.md"),
    )
    .await;
    record_dispatch(&db.writer, execution, planning)
        .await
        .unwrap();
    let (planning_id, ticket_path, risk_tier) = dispatch_row(&db.writer, execution).await;
    assert_eq!(planning_id, planning.to_string());
    assert_eq!(
        ticket_path.as_deref(),
        Some("docs/tickets/phase-3/SALSA-3-33-work-item-status.md")
    );
    assert_eq!(risk_tier.as_deref(), Some("T2"));

    // Empty declared path ⇒ NULL carried.
    let planning_empty = Uuid::now_v7();
    let execution_empty = Uuid::now_v7();
    seed_intake(&db.migrator, planning_empty, "T1", Some("")).await;
    record_dispatch(&db.writer, execution_empty, planning_empty)
        .await
        .unwrap();
    let (_, ticket_path, risk_tier) = dispatch_row(&db.writer, execution_empty).await;
    assert_eq!(ticket_path, None, "empty string normalizes to NULL");
    assert_eq!(risk_tier.as_deref(), Some("T1"));

    db.drop_database().await;
}

/// Replays are harmless (ON CONFLICT DO NOTHING — durable workflows retry)
/// and a missing planning intake row still records the dispatch with NULL
/// metadata: visibility never blocks on the join.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn record_dispatch_is_idempotent_and_survives_missing_intake() {
    let db = disposable_db().await;

    // No planning intake row at all: the dispatch row still lands, all
    // metadata NULL (the LEFT JOIN never blocks visibility).
    let planning = Uuid::now_v7();
    let execution = Uuid::now_v7();
    record_dispatch(&db.writer, execution, planning)
        .await
        .unwrap();
    record_dispatch(&db.writer, execution, planning)
        .await
        .expect("replay is not an error");
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM execution_dispatches WHERE request_id = $1::uuid",
    )
    .bind(execution.to_string())
    .fetch_one(&db.writer)
    .await
    .unwrap();
    assert_eq!(count, 1, "exactly one row after a replay");
    let (planning_id, ticket_path, risk_tier) = dispatch_row(&db.writer, execution).await;
    assert_eq!(planning_id, planning.to_string());
    assert_eq!(ticket_path, None);
    assert_eq!(risk_tier, None);

    db.drop_database().await;
}

fn execution_request(request_id: Uuid, planning_request_id: Uuid) -> ExecutionRequest {
    ExecutionRequest {
        request_id,
        planning_request_id,
        approval_id: Uuid::now_v7().to_string(),
        asserted_plan_digest: format!("sha256:{}", "a".repeat(64)),
        decomposition_digest: format!("sha256:{}", "b".repeat(64)),
        ticket_index: 0,
        parent_ticket_id: "MAMBO-5".to_string(),
        target_refs: vec![format!("mambo@{}", "d".repeat(40))],
        retry_of: None,
        retry_measures: Vec::new(),
    }
}

/// MAMBO-5-07 (gap #78) AC1: the prepared execution request is durable in
/// the CAS before ingress submission — persisting is idempotent under the
/// deterministic request id (same digest, one row) and the stored bytes
/// round-trip through strict decoding, so `mambo kill` can resolve the
/// execution while it runs.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn persist_request_envelope_is_idempotent_and_round_trips() {
    let db = disposable_db().await;
    for sql in [
        include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
        include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&db.migrator).await.unwrap();
    }

    let request = execution_request(Uuid::now_v7(), Uuid::now_v7());
    let digest = persist_request_envelope(&db.writer, &request)
        .await
        .expect("first persistence succeeds");
    let replay = persist_request_envelope(&db.writer, &request)
        .await
        .expect("replay is not an error");
    assert_eq!(digest, replay, "idempotent: the same digest both times");

    let (count, content): (i64, Vec<u8>) = {
        let row = sqlx::query(
            "SELECT (SELECT count(*)::bigint FROM artifacts) AS total, content \
             FROM artifacts WHERE digest = $1",
        )
        .bind(&digest)
        .fetch_one(&db.writer)
        .await
        .unwrap();
        (row.get("total"), row.get("content"))
    };
    assert_eq!(count, 1, "exactly one CAS row after a replay");
    let decoded: ExecutionRequest =
        serde_json::from_slice(&content).expect("stored bytes decode strictly");
    assert_eq!(decoded, request, "the envelope round-trips losslessly");

    db.drop_database().await;
}

/// MAMBO-5-07 (gap #78) AC1 fail-closed: when the envelope cannot be made
/// durable (here: no artifacts table at all), persistence errors and the
/// dispatch path must not submit.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn persist_request_envelope_fails_closed_without_a_durable_store() {
    let db = disposable_db().await;

    let request = execution_request(Uuid::now_v7(), Uuid::now_v7());
    let error = persist_request_envelope(&db.writer, &request)
        .await
        .expect_err("no artifacts table: not durable, not submitted");
    assert!(
        error.contains("CAS persistence failed"),
        "the failure names the CAS seam: {error}"
    );

    db.drop_database().await;
}
