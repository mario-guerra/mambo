//! SALSA-2-08: conformance for the blessed consume-through-CAS path.
//!
//! Disposable-database tests (same pattern as `approvals/tests/postgres.rs`:
//! explicit `SALSA_TEST_*` credentials, a throwaway database per test,
//! teardown; never the factory database) covering the full N5 matrix for
//! `orchestration::consumption::consume_verified`: wrong digest with the
//! approval intact, absent artifact, corrupted artifact, revoked approval,
//! fresh consumption, idempotent replay, divergent replay, and
//! narration-failure recovery with no duplicate narration.

use std::{
    str::FromStr,
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use approvals::{ApprovalState, Approvals, ApprovalsError, ConsumeOutcome, consumer_key};
use artifact_store::{ArtifactStore, Provenance, digest};
use evidence::EvidenceStore;
use identity::{Action, IdentityPolicy};
use orchestration::consumption::{ConsumptionError, consume_verified};
use sqlx::{PgPool, postgres::PgConnectOptions};

const REQUEST_ID: &str = "01900000-0000-7000-8000-000000000d01";

static DISAMBIGUATOR: AtomicU32 = AtomicU32::new(0);

/// A manufactured test policy granting the operator role to the test
/// principals; tests never depend on the live repository config.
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

[[roles]]
name = "operator"
actions = ["approve", "revoke", "resolve-escalation"]
"#,
    )
    .expect("test policy loads")
}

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
        "salsa_consume_{label}_{}_{}_{}",
        std::process::id(),
        suffix,
        DISAMBIGUATOR.fetch_add(1, Ordering::Relaxed)
    )
}

/// Creates a disposable database with the approvals, artifact, and evidence
/// schemas applied by the migrate role, runs `body` with a writer pool and
/// a migrator pool, then drops the database.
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
        include_str!("../../approvals/migrations/0001_approvals.sql"),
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

fn pending_v0(request_id: &str) -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v0","request_id":"{request_id}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
    )
    .into_bytes()
}

/// One fully seeded fixture: a request with evidence, a plan artifact in
/// the CAS, and a reserved approval bound to the plan digest. Returns
/// (plan digest, approval id).
async fn seed(
    approvals: &Approvals,
    artifacts: &ArtifactStore,
    evidence: &EvidenceStore,
) -> (String, String) {
    evidence.append(&pending_v0(REQUEST_ID)).await.unwrap();
    let plan = b"the approved planning package".to_vec();
    let plan_digest = digest(&plan);
    artifacts
        .put(&plan, "text/markdown", Provenance::Factory)
        .await
        .unwrap();
    let approval_id = approvals
        .reserve(
            &test_policy(),
            Action::Approve,
            REQUEST_ID,
            "plan-approval",
            &plan_digest,
            "operator/mario",
        )
        .await
        .unwrap();
    (plan_digest, approval_id)
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn wrong_or_absent_digest_fails_closed_before_any_transition() {
    with_disposable_database("wrong", |writer, _| async move {
        let approvals = Approvals::new(writer.clone());
        let artifacts = ArtifactStore::new(writer.clone());
        let evidence = EvidenceStore::new(writer.clone());
        let (plan_digest, approval_id) = seed(&approvals, &artifacts, &evidence).await;
        let key = consumer_key(REQUEST_ID, "code", 1);

        // Absent digest: fails before any state transition.
        let absent = format!("sha256:{}", "0".repeat(64));
        match consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &absent,
        )
        .await
        {
            Err(ConsumptionError::ArtifactMissing { digest }) => assert_eq!(digest, absent),
            other => panic!("expected ArtifactMissing, got {other:?}"),
        }

        // Wrong digest that DOES exist in the CAS: the artifact read
        // succeeds but the digest-asserting CAS refuses the transition.
        let decoy = b"a different artifact".to_vec();
        let decoy_digest = digest(&decoy);
        artifacts
            .put(&decoy, "text/markdown", Provenance::Factory)
            .await
            .unwrap();
        match consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &decoy_digest,
        )
        .await
        {
            Err(ConsumptionError::Approval(ApprovalsError::DigestMismatch {
                approved_digest,
                asserted_digest,
            })) => {
                assert_eq!(approved_digest, plan_digest);
                assert_eq!(asserted_digest, decoy_digest);
            }
            other => panic!("expected DigestMismatch, got {other:?}"),
        }

        // No transition happened and nothing was narrated.
        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Reserved);
        assert_eq!(row.consumer_key, None);
        assert_eq!(
            evidence.get_by_request_id(REQUEST_ID).await.unwrap().len(),
            1
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn corrupted_artifact_fails_closed_before_any_transition() {
    with_disposable_database("corrupt", |writer, migrator| async move {
        let approvals = Approvals::new(writer.clone());
        let artifacts = ArtifactStore::new(writer.clone());
        let evidence = EvidenceStore::new(writer.clone());
        let (plan_digest, approval_id) = seed(&approvals, &artifacts, &evidence).await;

        // Corrupt the stored bytes out-of-band (the writer role cannot).
        sqlx::query("UPDATE artifacts SET content = $1 WHERE digest = $2")
            .bind(b"tampered".as_slice())
            .bind(&plan_digest)
            .execute(&migrator)
            .await
            .unwrap();

        let key = consumer_key(REQUEST_ID, "code", 1);
        match consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &plan_digest,
        )
        .await
        {
            Err(ConsumptionError::Artifact(_)) => {}
            other => panic!("expected a verifying-read failure, got {other:?}"),
        }
        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Reserved);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn revoked_approval_never_releases_artifact_bytes() {
    with_disposable_database("revoked", |writer, _| async move {
        let approvals = Approvals::new(writer.clone());
        let artifacts = ArtifactStore::new(writer.clone());
        let evidence = EvidenceStore::new(writer.clone());
        let (plan_digest, approval_id) = seed(&approvals, &artifacts, &evidence).await;
        approvals
            .revoke(&test_policy(), &approval_id, "operator/sam")
            .await
            .unwrap();

        let key = consumer_key(REQUEST_ID, "code", 1);
        match consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &plan_digest,
        )
        .await
        {
            Err(ConsumptionError::Approval(ApprovalsError::AlreadyRevoked { by })) => {
                assert_eq!(by, "operator/sam");
            }
            other => panic!("expected AlreadyRevoked, got {other:?}"),
        }
        assert_eq!(
            evidence.get_by_request_id(REQUEST_ID).await.unwrap().len(),
            1
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn consume_replay_and_divergent_replay_follow_the_blessed_semantics() {
    with_disposable_database("replay", |writer, _| async move {
        let approvals = Approvals::new(writer.clone());
        let artifacts = ArtifactStore::new(writer.clone());
        let evidence = EvidenceStore::new(writer.clone());
        let (plan_digest, approval_id) = seed(&approvals, &artifacts, &evidence).await;
        let key = consumer_key(REQUEST_ID, "code", 1);

        // Fresh consumption: transition + exactly one narration.
        let consumed = consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &plan_digest,
        )
        .await
        .unwrap();
        assert_eq!(consumed.outcome, ConsumeOutcome::Consumed);
        assert_eq!(digest(&consumed.artifact.content), plan_digest);
        assert!(consumed.narration.appended);

        // Replay of the committed durable step: same key, same digest —
        // idempotent success returning the SAME narration, no second act.
        let replayed = consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &plan_digest,
        )
        .await
        .unwrap();
        assert_eq!(replayed.outcome, ConsumeOutcome::Replayed);
        assert!(!replayed.narration.appended);
        assert_eq!(replayed.narration.seq, consumed.narration.seq);
        assert_eq!(replayed.narration.entry, consumed.narration.entry);

        // Divergent replay: same key, different digest — fails closed.
        let decoy = b"a different artifact".to_vec();
        let decoy_digest = digest(&decoy);
        artifacts
            .put(&decoy, "text/markdown", Provenance::Factory)
            .await
            .unwrap();
        match consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &decoy_digest,
        )
        .await
        {
            Err(ConsumptionError::Approval(ApprovalsError::DigestMismatch { .. })) => {}
            other => panic!("expected DigestMismatch on divergent replay, got {other:?}"),
        }

        // Exactly one narration exists: seed record + one narration record.
        assert_eq!(
            evidence.get_by_request_id(REQUEST_ID).await.unwrap().len(),
            2
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn narration_failure_after_cas_is_healed_by_replaying_the_durable_step() {
    with_disposable_database("heal", |writer, _| async move {
        let approvals = Approvals::new(writer.clone());
        let artifacts = ArtifactStore::new(writer.clone());
        let evidence = EvidenceStore::new(writer.clone());
        let (plan_digest, approval_id) = seed(&approvals, &artifacts, &evidence).await;
        let key = consumer_key(REQUEST_ID, "code", 1);

        // Inject a narration failure: an evidence store whose pool is
        // closed. The CAS commits, then the narration step fails.
        let broken_pool = PgPool::connect_with(writer.connect_options().as_ref().clone())
            .await
            .unwrap();
        broken_pool.close().await;
        let broken_evidence = EvidenceStore::new(broken_pool);
        match consume_verified(
            &approvals,
            &artifacts,
            &broken_evidence,
            &approval_id,
            &key,
            &plan_digest,
        )
        .await
        {
            Err(ConsumptionError::Narration(_)) => {}
            other => panic!("expected Narration failure, got {other:?}"),
        }
        // The approval is consumed (the CAS committed) but not narrated.
        let row = approvals.get(&approval_id).await.unwrap().unwrap();
        assert_eq!(row.state, ApprovalState::Consumed);
        assert_eq!(
            evidence.get_by_request_id(REQUEST_ID).await.unwrap().len(),
            1
        );

        // Replaying the same durable step heals it: the CAS replays and
        // the narration is appended — exactly once.
        let healed = consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &plan_digest,
        )
        .await
        .unwrap();
        assert_eq!(healed.outcome, ConsumeOutcome::Replayed);
        assert!(healed.narration.appended);
        assert_eq!(
            evidence.get_by_request_id(REQUEST_ID).await.unwrap().len(),
            2
        );

        // A further replay returns the committed narration, no duplicate.
        let again = consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &plan_digest,
        )
        .await
        .unwrap();
        assert!(!again.narration.appended);
        assert_eq!(
            evidence.get_by_request_id(REQUEST_ID).await.unwrap().len(),
            2
        );
    })
    .await;
}
