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

use approvals::{ApprovalState, Approvals, ApprovalsError, ConsumeOutcome, consumer_key};
use identity::{Action, IdentityPolicy};
use sqlx::{PgPool, Row, postgres::PgConnectOptions};

const REQUEST_ID: &str = "01900000-0000-7000-8000-000000000501";
const DIGEST: &str = "sha256:55fb3957861b92899befc14f648c8b337c759c05fc3a2b72ff6f9cccc6cff651";
const OTHER_DIGEST: &str =
    "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

/// A manufactured test policy: two operators with the full operator grant
/// set and one agent with no approval-surface grants at all. Tests never
/// depend on the live repository config.
fn test_policy() -> IdentityPolicy {
    IdentityPolicy::from_toml_str(
        r#"
version = 1

[[principals]]
id = "operator/mario"
kind = "operator"
description = "test operator"
roles = ["operator"]

[[principals]]
id = "operator/sam"
kind = "operator"
description = "second test operator"
roles = ["operator"]

[[principals]]
id = "agent/builder"
kind = "agent"
description = "test agent without approval grants"
roles = ["agent"]

[[roles]]
name = "operator"
actions = ["approve", "revoke", "resolve-escalation"]

[[roles]]
name = "agent"
actions = ["append-evidence"]
"#,
    )
    .expect("test policy loads")
}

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
            .reserve(
                &test_policy(),
                Action::Approve,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/mario",
            )
            .await
            .unwrap();

        let key = consumer_key(REQUEST_ID, "code", 1);
        let first = approvals.consume(&approval_id, &key, DIGEST).await.unwrap();
        assert_eq!(first.outcome, ConsumeOutcome::Consumed);
        assert_eq!(first.approval.state, ApprovalState::Consumed);
        assert_eq!(first.approval.consumer_key.as_deref(), Some(key.as_str()));
        // Replay of a committed step: idempotent success, not a second act.
        let replay = approvals.consume(&approval_id, &key, DIGEST).await.unwrap();
        assert_eq!(replay.outcome, ConsumeOutcome::Replayed);
        assert_eq!(replay.approval, first.approval);
        // A different durable step fails closed naming the recorded state.
        let other = consumer_key(REQUEST_ID, "code", 2);
        match approvals.consume(&approval_id, &other, DIGEST).await {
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
async fn consume_is_digest_asserting_and_a_mismatch_fails_closed() {
    with_disposable_database("digest", |writer, _| async move {
        let approvals = Approvals::new(writer);
        let approval_id = approvals
            .reserve(
                &test_policy(),
                Action::Approve,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/mario",
            )
            .await
            .unwrap();

        // Asserting a different digest fails closed naming both digests and
        // performs no state transition: the row stays reserved, unkeyed.
        let key = consumer_key(REQUEST_ID, "code", 1);
        match approvals.consume(&approval_id, &key, OTHER_DIGEST).await {
            Err(ApprovalsError::DigestMismatch {
                approved_digest,
                asserted_digest,
            }) => {
                assert_eq!(approved_digest, DIGEST);
                assert_eq!(asserted_digest, OTHER_DIGEST);
            }
            other => panic!("expected DigestMismatch, got {other:?}"),
        }
        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Reserved);
        assert_eq!(row.consumer_key, None);
        assert_eq!(row.state_changed_by, None);

        // A syntactically invalid digest fails before touching the row.
        assert!(matches!(
            approvals.consume(&approval_id, &key, "plan-v2").await,
            Err(ApprovalsError::InvalidDigest(_))
        ));

        // The exact approved digest consumes.
        let result = approvals.consume(&approval_id, &key, DIGEST).await.unwrap();
        assert_eq!(result.outcome, ConsumeOutcome::Consumed);

        // A replay with the same key but a different digest is NOT an
        // idempotent success: the digest verdict precedes replay detection.
        match approvals.consume(&approval_id, &key, OTHER_DIGEST).await {
            Err(ApprovalsError::DigestMismatch { .. }) => {}
            other => panic!("expected DigestMismatch on divergent replay, got {other:?}"),
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn revoked_approval_can_never_be_consumed() {
    with_disposable_database("revoke", |writer, _| async move {
        let approvals = Approvals::new(writer);
        let approval_id = approvals
            .reserve(
                &test_policy(),
                Action::Approve,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/mario",
            )
            .await
            .unwrap();

        approvals
            .revoke(&test_policy(), &approval_id, "operator/sam")
            .await
            .unwrap();
        match approvals
            .consume(&approval_id, &consumer_key(REQUEST_ID, "code", 1), DIGEST)
            .await
        {
            Err(ApprovalsError::AlreadyRevoked { by }) => assert_eq!(by, "operator/sam"),
            other => panic!("expected AlreadyRevoked, got {other:?}"),
        }
        // A second revocation also fails closed naming the recorded state.
        match approvals
            .revoke(&test_policy(), &approval_id, "operator/mario")
            .await
        {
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
            .reserve(
                &test_policy(),
                Action::Approve,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/mario",
            )
            .await
            .unwrap();

        let key = consumer_key(REQUEST_ID, "code", 1);
        let consume_side = {
            let approvals = approvals.clone();
            let approval_id = approval_id.clone();
            let key = key.clone();
            tokio::spawn(async move { approvals.consume(&approval_id, &key, DIGEST).await })
        };
        let revoke_side = {
            let approvals = approvals.clone();
            let approval_id = approval_id.clone();
            tokio::spawn(async move {
                approvals
                    .revoke(&test_policy(), &approval_id, "operator/sam")
                    .await
            })
        };
        let consume_result = consume_side.await.unwrap();
        let revoke_result = revoke_side.await.unwrap();

        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        match (consume_result, revoke_result) {
            // Consume won: the revoke must have lost with AlreadyConsumed
            // and the row must record the consumer key.
            (Ok(result), Err(ApprovalsError::AlreadyConsumed { consumer_key })) => {
                assert_eq!(result.outcome, ConsumeOutcome::Consumed);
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
            .reserve(
                &test_policy(),
                Action::Approve,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/mario",
            )
            .await
            .unwrap();
        // The one UPDATE grant in the factory: the approval CAS row.
        approvals.revoke(&test_policy(), &approval_id, "operator/mario").await.unwrap();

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
                .reserve(
                    &test_policy(),
                    Action::Approve,
                    REQUEST_ID,
                    "happy-gate",
                    "plan-v2",
                    "operator/mario",
                )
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

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn identity_denied_reserve_and_revoke_write_nothing() {
    with_disposable_database("identity", |writer, _| async move {
        let approvals = Approvals::new(writer.clone());
        let policy = test_policy();
        let count = || async {
            sqlx::query("SELECT count(*)::bigint AS rows FROM approvals")
                .fetch_one(&writer)
                .await
                .unwrap()
                .try_get::<i64, _>("rows")
                .unwrap()
        };

        // An undeclared principal cannot reserve: fail closed, no insert.
        match approvals
            .reserve(
                &policy,
                Action::Approve,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/ghost",
            )
            .await
        {
            Err(ApprovalsError::Denied {
                principal,
                action,
                rule,
            }) => {
                assert_eq!(principal, "operator/ghost");
                assert_eq!(action, Action::Approve);
                assert_eq!(rule, "principal_not_declared");
            }
            other => panic!("expected Denied, got {other:?}"),
        }
        assert_eq!(count().await, 0);

        // A declared principal without the grant cannot reserve either.
        match approvals
            .reserve(
                &policy,
                Action::Approve,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "agent/builder",
            )
            .await
        {
            Err(ApprovalsError::Denied {
                principal,
                action,
                rule,
            }) => {
                assert_eq!(principal, "agent/builder");
                assert_eq!(action, Action::Approve);
                assert_eq!(rule, "action_not_granted");
            }
            other => panic!("expected Denied, got {other:?}"),
        }
        assert_eq!(count().await, 0);

        // Only approve and resolve-escalation can mint an approval row,
        // even for a principal that holds other grants.
        match approvals
            .reserve(
                &policy,
                Action::Revoke,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/mario",
            )
            .await
        {
            Err(ApprovalsError::Denied { rule, .. }) => {
                assert_eq!(rule, "action_not_reservable");
            }
            other => panic!("expected Denied, got {other:?}"),
        }
        assert_eq!(count().await, 0);

        // A granted resolve-escalation reserve succeeds.
        let approval_id = approvals
            .reserve(
                &policy,
                Action::ResolveEscalation,
                REQUEST_ID,
                "happy-gate",
                DIGEST,
                "operator/mario",
            )
            .await
            .unwrap();
        assert_eq!(count().await, 1);

        // A denied revoke leaves the reserved row untouched.
        match approvals
            .revoke(&policy, &approval_id, "agent/builder")
            .await
        {
            Err(ApprovalsError::Denied {
                principal,
                action,
                rule,
            }) => {
                assert_eq!(principal, "agent/builder");
                assert_eq!(action, Action::Revoke);
                assert_eq!(rule, "action_not_granted");
            }
            other => panic!("expected Denied, got {other:?}"),
        }
        match approvals
            .revoke(&policy, &approval_id, "operator/ghost")
            .await
        {
            Err(ApprovalsError::Denied { rule, .. }) => {
                assert_eq!(rule, "principal_not_declared");
            }
            other => panic!("expected Denied, got {other:?}"),
        }
        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Reserved);
        assert_eq!(row.consumer_key, None);
        assert_eq!(row.state_changed_by, None);

        // The granted revoke still works after the denials.
        approvals
            .revoke(&policy, &approval_id, "operator/sam")
            .await
            .unwrap();
        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Revoked);
    })
    .await;
}
