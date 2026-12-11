//! Database-gated tests for B1 (hill-climbing plan): the
//! `planning_operations` completion cache that lets a re-dispatched
//! planning stage (durable journal lost to purge + re-submission) reuse
//! the recorded completion instead of re-buying the model call.
//!
//! `#[ignore]`d per the disposable-database convention (see
//! `transcript_postgres.rs`): each test provisions its own throwaway
//! database from `MAMBO_TEST_ADMIN_DATABASE_URL`, migrates through
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, writes through
//! `MAMBO_TEST_WRITER_DATABASE_URL`, then drops the database.

use std::collections::BTreeMap;
use std::path::Path;
use std::str::FromStr;

use orchestration::planning_ops::{PlanningOperationStore, stage_input_digests};
use orchestration::workflow::{
    PlanningRequest, ResolvedPlanningInvocation, StageExecutionRequest, StageExecutionResponse,
};
use serde_json::json;
use sqlx::postgres::PgConnectOptions;
use sqlx::{PgPool, Row};
use uuid::Uuid;

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

struct Disposable {
    writer: PgPool,
    maintenance: PgPool,
    database: String,
}

async fn disposable_db() -> Disposable {
    let database = format!(
        "mambo_planning_ops_{}_{}",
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
    sqlx::raw_sql(include_str!("../migrations/0004_planning_operations.sql"))
        .execute(&migrator)
        .await
        .unwrap();
    migrator.close().await;
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    Disposable {
        writer,
        maintenance,
        database,
    }
}

impl Disposable {
    async fn drop_database(self) {
        self.writer.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.maintenance)
            .await
            .unwrap();
        self.maintenance.close().await;
    }
}

/// A probabilistic planning-stage dispatch with the given artifact
/// inputs; the request id is fixed so replays share the identity.
fn stage_request(artifacts: BTreeMap<String, String>) -> StageExecutionRequest {
    let envelope: contracts::RequestEnvelope = serde_json::from_value(json!({
        "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-0000000000b1",
        "created_at":"2026-11-17T12:00:00Z", "type":"plan",
        "requester":{"principal":"operator","kind":"human"},
        "purpose":"Planning-operations fixture",
        "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],
        "outcome":"Planning package", "risk":{"tier":"T0","reversibility":"reversible"},
        "authority":{"max_credential_ttl_seconds":300},
        "budgets":{"wall_time_seconds":3600,"cost_usd":20.0},
        "execution_profile":{"plane_requirements":["linux-container"]},
        "rollout_profile":"plan-only"
    }))
    .unwrap();
    StageExecutionRequest {
        invocation: ResolvedPlanningInvocation {
            request: PlanningRequest {
                request: envelope,
                target_refs: vec!["fixture/repo@0123456789abcdef".to_owned()],
                checkout_ref: "fixture".to_owned(),
                context_budget_bytes: 1_000_000,
                operator_guidance: None,
            },
            pinned_checkout: Path::new("/fixture/checkout").to_path_buf(),
            repository_root: Path::new("/fixture/root").to_path_buf(),
            contract_root: Path::new("/fixture/contracts").to_path_buf(),
        },
        name: contracts::StageName::Product,
        sequence: 2,
        artifacts,
        risk_tier: None,
        prior_model_spend_usd: 0.25,
    }
}

/// A minimal Completed response distinguishable by its one artifact
/// digest.
fn completed_response(digest: &str) -> StageExecutionResponse {
    serde_json::from_value(json!({
        "status": "completed",
        "record": {
            "stage_id": "01900000-0000-7000-8000-0000000000c1",
            "name": "product",
            "kind": "probabilistic",
            "verdict_kind": "pass-fail",
            "verdict": "pass",
            "started_at": "2026-11-17T12:00:00Z",
            "ended_at": "2026-11-17T12:00:05Z",
            "attempts": 1
        },
        "artifacts": { "prd": digest },
        "policy_decision": null,
        "classified_risk": null,
        "route_on_hold": null,
        "max_loops": null
    }))
    .expect("fixture response decodes")
}

fn artifact_digest(response: &StageExecutionResponse) -> String {
    let StageExecutionResponse::Completed(result) = response else {
        panic!("fixture responses are Completed");
    };
    result.artifacts.get("prd").cloned().expect("prd artifact")
}

const INTAKE_DIGEST: &str =
    "sha256:1111111111111111111111111111111111111111111111111111111111111111";

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn recorded_completion_is_recalled_for_the_same_stage_identity_and_inputs() {
    let db = disposable_db().await;
    let store = PlanningOperationStore::new(db.writer.clone());
    let mut inputs = BTreeMap::new();
    inputs.insert("intake".to_owned(), INTAKE_DIGEST.to_owned());
    let request = stage_request(inputs.clone());
    let response = completed_response(
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    );

    assert!(store.recall(&request).await.unwrap().is_none());
    store.record(&request, &response).await.unwrap();
    let recalled = store
        .recall(&request)
        .await
        .unwrap()
        .expect("recorded completion recalls");
    assert_eq!(artifact_digest(&recalled), artifact_digest(&response));

    // A replay whose inputs diverge from the recorded run re-executes:
    // the recall refuses to reuse a completion for different inputs.
    let mut divergent = inputs.clone();
    divergent.insert("rulings".to_owned(), INTAKE_DIGEST.to_owned());
    assert!(
        store
            .recall(&stage_request(divergent))
            .await
            .unwrap()
            .is_none()
    );

    // A different sequence is a different stage identity.
    let mut later = stage_request(inputs);
    later.sequence = 3;
    assert!(store.recall(&later).await.unwrap().is_none());

    db.drop_database().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn first_recorded_completion_wins_against_a_racing_duplicate() {
    let db = disposable_db().await;
    let store = PlanningOperationStore::new(db.writer.clone());
    let request = stage_request(BTreeMap::new());
    let first = completed_response(
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    );
    let second = completed_response(
        "sha256:cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
    );

    store.record(&request, &first).await.unwrap();
    store.record(&request, &second).await.unwrap();
    let recalled = store.recall(&request).await.unwrap().expect("one row");
    assert_eq!(artifact_digest(&recalled), artifact_digest(&first));

    let rows: i64 = sqlx::query("SELECT count(*) AS n FROM planning_operations")
        .fetch_one(&db.writer)
        .await
        .unwrap()
        .get("n");
    assert_eq!(rows, 1);

    // The writer role is append-only on this table: no UPDATE or DELETE.
    for sql in [
        "UPDATE planning_operations SET response = '{}'::jsonb",
        "DELETE FROM planning_operations",
    ] {
        let denied = sqlx::raw_sql(sql).execute(&db.writer).await;
        assert!(denied.is_err(), "writer must not {sql}");
    }

    db.drop_database().await;
}

#[test]
fn stage_input_digests_canonicalizes_the_artifact_map() {
    let mut inputs = BTreeMap::new();
    inputs.insert("zeta".to_owned(), "sha256:22".to_owned());
    inputs.insert("alpha".to_owned(), "sha256:11".to_owned());
    let value = stage_input_digests(&stage_request(inputs));
    assert_eq!(value, json!({"alpha": "sha256:11", "zeta": "sha256:22"}));
}
