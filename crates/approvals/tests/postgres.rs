//! Disposable-database conformance tests for the approval state machine.
//!
//! Same pattern as `artifact-store/tests/postgres.rs`: explicit
//! `SALSA_TEST_*` credentials, a unique throwaway database per test, and
//! teardown. These tests never target the live factory database.

use std::{
    str::FromStr,
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use approvals::{ApprovalState, Approvals, ApprovalsError, consumer_key};
use sqlx::{PgPool, Row, postgres::PgConnectOptions};

const REQUEST_ID: &str = "01900000-0000-7000-8000-000000000501";
const DIGEST: &str = "sha256:55fb3957861b92899befc14f648c8b337c759c05fc3a2b72ff6f9cccc6cff651";

/// macOS clock granularity can collide nanosecond suffixes across tests in
/// one process; an atomic counter disambiguates.
static DISAMBIGUATOR: AtomicU32 = AtomicU32::new(0);

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

fn unique_database(label: &str) -> String {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(
        "salsa_approvals_{label}_{}_{}_{}",
        std::process::id(),
        suffix,
        DISAMBIGUATOR.fetch_add(1, Ordering::Relaxed)
    )
}

/// Creates a disposable database with the approvals, artifact, and evidence
/// schemas applied by the migrate role, runs `body` with a writer pool and a
/// migrator pool, then drops the database.
async fn with_disposable_database<F, Fut>(label: &str, body: F)
where
    F: FnOnce(PgPool, PgPool) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let database = unique_database(label);
    let maintenance = PgPool::connect_with(isolated_options(
        "SALSA_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();
    let migrator = PgPool::connect_with(isolated_options(
        "SALSA_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    for migration in [
        include_str!("../migrations/0001_approvals.sql"),
        include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
        include_str!("../../evidence/migrations/0001_evidence_store.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&migrator).await.unwrap();
    }
    let writer = PgPool::connect_with(isolated_options(
        "SALSA_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    body(writer.clone(), migrator.clone()).await;
    writer.close().await;
    migrator.close().await;
    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&maintenance)
        .await
        .unwrap();
    maintenance.close().await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn consume_is_an_idempotent_handler_keyed_by_durable_step_identity() {
    with_disposable_database("consume", |writer, _| async move {
        let approvals = Approvals::new(writer);
        let approval_id = approvals
            .reserve(REQUEST_ID, "happy-gate", DIGEST, "operator/mario")
            .await
            .unwrap();

        let key = consumer_key(REQUEST_ID, "code", 1);
        approvals.consume(&approval_id, &key).await.unwrap();
        // Replay of a committed step: idempotent success, not a second act.
        approvals.consume(&approval_id, &key).await.unwrap();
        // A different durable step fails closed naming the recorded state.
        let other = consumer_key(REQUEST_ID, "code", 2);
        match approvals.consume(&approval_id, &other).await {
            Err(ApprovalsError::AlreadyConsumed { consumer_key }) => {
                assert_eq!(consumer_key, key);
            }
            other => panic!("expected AlreadyConsumed, got {other:?}"),
        }

        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Consumed);
        assert_eq!(row.consumer_key.as_deref(), Some(key.as_str()));
        assert_eq!(row.request_id, REQUEST_ID);
        assert_eq!(row.approved_digest, DIGEST);
        assert_eq!(row.gate, "happy-gate");
        assert_eq!(row.approver, "operator/mario");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn revoked_approval_can_never_be_consumed() {
    with_disposable_database("revoke", |writer, _| async move {
        let approvals = Approvals::new(writer);
        let approval_id = approvals
            .reserve(REQUEST_ID, "happy-gate", DIGEST, "operator/mario")
            .await
            .unwrap();

        approvals
            .revoke(&approval_id, "operator/sam")
            .await
            .unwrap();
        match approvals
            .consume(&approval_id, &consumer_key(REQUEST_ID, "code", 1))
            .await
        {
            Err(ApprovalsError::AlreadyRevoked { by }) => assert_eq!(by, "operator/sam"),
            other => panic!("expected AlreadyRevoked, got {other:?}"),
        }
        // A second revocation also fails closed naming the recorded state.
        match approvals.revoke(&approval_id, "operator/mario").await {
            Err(ApprovalsError::AlreadyRevoked { by }) => assert_eq!(by, "operator/sam"),
            other => panic!("expected AlreadyRevoked, got {other:?}"),
        }
        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Revoked);
        assert_eq!(row.consumer_key.as_deref(), Some("revoked"));
        assert_eq!(row.state_changed_by.as_deref(), Some("operator/sam"));
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn concurrent_revoke_and_consume_race_has_exactly_one_winner() {
    with_disposable_database("race", |writer, _| async move {
        let approvals = Approvals::new(writer);
        let approval_id = approvals
            .reserve(REQUEST_ID, "happy-gate", DIGEST, "operator/mario")
            .await
            .unwrap();

        let key = consumer_key(REQUEST_ID, "code", 1);
        let consume_side = {
            let approvals = approvals.clone();
            let approval_id = approval_id.clone();
            let key = key.clone();
            tokio::spawn(async move { approvals.consume(&approval_id, &key).await })
        };
        let revoke_side = {
            let approvals = approvals.clone();
            let approval_id = approval_id.clone();
            tokio::spawn(async move { approvals.revoke(&approval_id, "operator/sam").await })
        };
        let consume_result = consume_side.await.unwrap();
        let revoke_result = revoke_side.await.unwrap();

        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        match (consume_result, revoke_result) {
            // Consume won: the revoke must have lost with AlreadyConsumed
            // and the row must record the consumer key.
            (Ok(()), Err(ApprovalsError::AlreadyConsumed { consumer_key })) => {
                assert_eq!(consumer_key, key);
                assert_eq!(row.state, ApprovalState::Consumed);
                assert_eq!(row.consumer_key.as_deref(), Some(key.as_str()));
            }
            // Revoke won: the consume must have lost with AlreadyRevoked
            // and the row must record the revoker.
            (Err(ApprovalsError::AlreadyRevoked { by }), Ok(())) => {
                assert_eq!(by, "operator/sam");
                assert_eq!(row.state, ApprovalState::Revoked);
                assert_eq!(row.state_changed_by.as_deref(), Some("operator/sam"));
            }
            (consume, revoke) => {
                panic!("expected exactly one winner, got consume={consume:?} revoke={revoke:?}")
            }
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn writer_role_update_is_scoped_to_the_approvals_table_only() {
    with_disposable_database("grants", |writer, migrator| async move {
        let approvals = Approvals::new(writer.clone());
        let approval_id = approvals
            .reserve(REQUEST_ID, "happy-gate", DIGEST, "operator/mario")
            .await
            .unwrap();
        // The one UPDATE grant in the factory: the approval CAS row.
        approvals.revoke(&approval_id, "operator/mario").await.unwrap();

        let grants = sqlx::query(
            "SELECT has_table_privilege('factory_writer', 'approvals', 'UPDATE') AS approvals_update, \
             has_table_privilege('factory_writer', 'approvals', 'DELETE') AS approvals_delete, \
             has_table_privilege('factory_writer', 'evidence_records', 'UPDATE') AS evidence_update, \
             has_table_privilege('factory_writer', 'artifacts', 'UPDATE') AS artifacts_update, \
             has_schema_privilege('factory_writer', 'public', 'CREATE') AS schema_create",
        )
        .fetch_one(&migrator)
        .await
        .unwrap();
        assert!(grants.try_get::<bool, _>("approvals_update").unwrap());
        assert!(!grants.try_get::<bool, _>("approvals_delete").unwrap());
        assert!(!grants.try_get::<bool, _>("evidence_update").unwrap());
        assert!(!grants.try_get::<bool, _>("artifacts_update").unwrap());
        assert!(!grants.try_get::<bool, _>("schema_create").unwrap());

        assert!(
            sqlx::query("UPDATE evidence_records SET request_id = request_id")
                .execute(&writer)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("UPDATE artifacts SET media_type = 'text/html'")
                .execute(&writer)
                .await
                .is_err()
        );
        assert!(
            sqlx::query("DELETE FROM approvals")
                .execute(&writer)
                .await
                .is_err()
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn table_checks_reject_invalid_digests_states_and_inconsistent_rows() {
    with_disposable_database("checks", |writer, _| async move {
        let approvals = Approvals::new(writer.clone());
        // Client-side validation fails closed before any write.
        assert!(matches!(
            approvals
                .reserve(REQUEST_ID, "happy-gate", "plan-v2", "operator/mario")
                .await,
            Err(ApprovalsError::InvalidDigest(_))
        ));
        // The table CHECK rejects an invalid digest even on a raw insert.
        let raw_insert = "INSERT INTO approvals \
             (approval_id, request_id, gate, approved_digest, approver, state) \
             VALUES (gen_random_uuid(), $1::uuid, 'happy-gate', $2, 'operator/mario', $3)";
        assert!(
            sqlx::query(raw_insert)
                .bind(REQUEST_ID)
                .bind("sha256:not-hex")
                .bind("reserved")
                .execute(&writer)
                .await
                .is_err()
        );
        // The table CHECK rejects an invalid state.
        assert!(
            sqlx::query(raw_insert)
                .bind(REQUEST_ID)
                .bind(DIGEST)
                .bind("granted")
                .execute(&writer)
                .await
                .is_err()
        );
        // The consistency CHECK rejects a non-reserved row without keys.
        assert!(
            sqlx::query(raw_insert)
                .bind(REQUEST_ID)
                .bind(DIGEST)
                .bind("consumed")
                .execute(&writer)
                .await
                .is_err()
        );
        // A valid reserved row still inserts.
        assert!(
            sqlx::query(raw_insert)
                .bind(REQUEST_ID)
                .bind(DIGEST)
                .bind("reserved")
                .execute(&writer)
                .await
                .is_ok()
        );
    })
    .await;
}
