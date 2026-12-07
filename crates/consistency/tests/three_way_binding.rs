//! SALSA-2-08: the plan's Phase-5 walkthrough as executable evidence.
//!
//! One disposable-database test drives the full lifecycle through the
//! blessed consumption path and verifies the three-way digest binding
//! (gate = approval = consumption) with the same evaluator `mambo check
//! consistency` uses, after every step:
//!
//! approve → consume with the WRONG digest (rejected, nothing recorded) →
//! consume with the right digest → replay (idempotent, no second
//! narration) → three-way binding green + evidence chain clean.
//!
//! Disposable databases only (explicit `MAMBO_TEST_*` credentials,
//! create/drop per test); never the factory database.

use std::{
    collections::BTreeMap,
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

use approvals::{ApprovalState, Approvals, ApprovalsError, ConsumeOutcome, consumer_key};
use artifact_store::{ArtifactStore, Provenance, digest};
use identity::{Action, IdentityPolicy};

use consistency::binding::{
    BindingApproval, BindingApprovalState, BindingRecord, DigestBindingReport, check_digest_binding,
};
use evidence::{ChainVerification, EvidenceStore, verify_chain};
use orchestration::consumption::{ConsumptionError, consume_verified};
use sqlx::{PgPool, postgres::PgConnectOptions};

const REQUEST_ID: &str = "01900000-0000-7000-8000-00000000f501";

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

async fn with_disposable_database<F, Fut>(label: &str, body: F)
where
    F: FnOnce(PgPool) -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let database = format!("mambo_binding_{label}_{}_{}", std::process::id(), suffix);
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
    for migration in [
        include_str!("../../approvals/migrations/0001_approvals.sql"),
        include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
        include_str!("../../evidence/migrations/0001_evidence_store.sql"),
    ] {
        sqlx::raw_sql(migration).execute(&migrator).await.unwrap();
    }
    migrator.close().await;
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    body(writer.clone()).await;
    writer.close().await;
    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&maintenance)
        .await
        .unwrap();
    maintenance.close().await;
}

/// A v1 planning record whose `architect` stage produced `plan_digest` and
/// whose `approvals[]` entry narrates the grant — the shape `mambo approve
/// plan` leaves behind, seeded directly so the walkthrough exercises the
/// stores, not the CLI binary.
fn planning_record(plan_digest: &str) -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v1","request_id":"{REQUEST_ID}","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-00000000f5aa","name":"architect","kind":"probabilistic","actor":{{"performer":{{"kind":"model","id":"route:standard"}},"accountable":"planner"}},"verdict_kind":"pass-fail","verdict":"pass","started_at":"2026-11-22T16:00:00Z","ended_at":"2026-11-22T16:01:00Z","attempts":1,"artifacts":["{plan_digest}"],"model_invocations":[{{"provider":"example","model":"m","input_tokens":1,"output_tokens":1,"cost_usd":0.0,"accounting":"gateway-metered"}}]}}],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"approvals":[{{"gate":"plan-approval","approver":"operator/mario","approved_digest":"{plan_digest}","granted_at":"2026-11-22T16:05:00Z"}}],"outcome":{{"status":"accepted","acceptance_basis":["human-verdict"]}}}}"#
    )
    .into_bytes()
}

/// Builds the binding inputs exactly the way `mambo check consistency`
/// does: the request's stored records, its approval rows as plain data,
/// and a verifying CAS read for every consumed digest.
async fn binding_report(
    approvals: &Approvals,
    artifacts: &ArtifactStore,
    evidence: &EvidenceStore,
) -> DigestBindingReport {
    let records = evidence.get_by_request_id(REQUEST_ID).await.unwrap();
    let rows = approvals.for_request(REQUEST_ID).await.unwrap();
    let mut cas_verified = BTreeMap::new();
    for row in &rows {
        if row.state == ApprovalState::Consumed {
            let verified = matches!(artifacts.get(&row.approved_digest).await, Ok(Some(_)));
            cas_verified.insert(row.approved_digest.clone(), verified);
        }
    }
    let binding_rows: Vec<BindingApproval> = rows
        .iter()
        .map(|row| BindingApproval {
            approval_id: row.approval_id.clone(),
            gate: row.gate.clone(),
            approver: row.approver.clone(),
            approved_digest: row.approved_digest.clone(),
            state: match row.state {
                ApprovalState::Reserved => BindingApprovalState::Reserved,
                ApprovalState::Consumed => BindingApprovalState::Consumed,
                ApprovalState::Revoked => BindingApprovalState::Revoked,
            },
            consumer_key: row.consumer_key.clone(),
        })
        .collect();
    let binding_records: Vec<BindingRecord<'_>> = records
        .iter()
        .map(|record| BindingRecord {
            seq: record.seq,
            envelope: &record.envelope,
        })
        .collect();
    check_digest_binding(&binding_records, &binding_rows, &cas_verified).unwrap()
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn walkthrough_approve_reject_wrong_digest_consume_replay_stays_green() {
    with_disposable_database("walk", |writer| async move {
        let approvals = Approvals::new(writer.clone());
        let artifacts = ArtifactStore::new(writer.clone());
        let evidence = EvidenceStore::new(writer.clone());

        // Approve: plan in the CAS, planning + grant evidence appended,
        // approval reserved against the plan digest.
        let plan = b"the approved planning package".to_vec();
        let plan_digest = digest(&plan);
        artifacts
            .put(&plan, "text/markdown", Provenance::Factory)
            .await
            .unwrap();
        evidence
            .append(&planning_record(&plan_digest))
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
        let report = binding_report(&approvals, &artifacts, &evidence).await;
        assert!(report.is_clean(), "after approve: {report:?}");
        assert_eq!(report.informational.len(), 1, "unconsumed note expected");

        // Consume with the WRONG digest: rejected, approval intact,
        // nothing narrated, binding still green.
        let key = consumer_key(REQUEST_ID, "code", 1);
        let wrong = b"a different artifact".to_vec();
        let wrong_digest = digest(&wrong);
        artifacts
            .put(&wrong, "text/markdown", Provenance::Factory)
            .await
            .unwrap();
        match consume_verified(
            &approvals,
            &artifacts,
            &evidence,
            &approval_id,
            &key,
            &wrong_digest,
        )
        .await
        {
            Err(ConsumptionError::Approval(ApprovalsError::DigestMismatch {
                approved_digest,
                asserted_digest,
            })) => {
                assert_eq!(approved_digest, plan_digest);
                assert_eq!(asserted_digest, wrong_digest);
            }
            other => panic!("expected DigestMismatch, got {other:?}"),
        }
        let row = &approvals.for_request(REQUEST_ID).await.unwrap()[0];
        assert_eq!(row.state, ApprovalState::Reserved);
        let report = binding_report(&approvals, &artifacts, &evidence).await;
        assert!(report.is_clean(), "after rejected consume: {report:?}");

        // Consume with the right digest: consumed and narrated.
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
        assert_eq!(consumed.artifact.content, plan);
        assert!(consumed.narration.appended);
        let report = binding_report(&approvals, &artifacts, &evidence).await;
        assert!(report.is_clean(), "after consume: {report:?}");
        assert!(report.informational.is_empty());

        // Replay: idempotent, returns the original narration, appends
        // nothing new.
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

        // Consistency green: the binding report is clean with exactly one
        // approval checked, and the evidence hash chain verifies clean
        // over the planning record plus the single narration record.
        let report = binding_report(&approvals, &artifacts, &evidence).await;
        assert!(report.is_clean(), "after replay: {report:?}");
        assert_eq!(report.approvals_checked, 1);
        match verify_chain(&writer).await.unwrap() {
            ChainVerification::Clean {
                records_checked, ..
            } => assert_eq!(records_checked, 2),
            ChainVerification::Broken(chain_break) => {
                panic!("chain broken at seq {}", chain_break.seq)
            }
        }
    })
    .await;
}
