//! Version-mixed chain persistence coverage for evidence-envelope.v1
//! (SALSA-2-01): the chain is version-agnostic — v0 and v1 records coexist,
//! the store persists exact bytes, the hash definition is unchanged, and
//! invalid v1 envelopes cause no append or head advancement through either
//! append path.

use evidence::{ChainVerification, EvidenceStore, verify_chain};
use sqlx::{Connection, PgConnection, PgPool};

const V0_REQUEST_ID: &str = "01900000-0000-7000-8000-000000000011";
const V1_REQUEST_ID: &str = "01900000-0000-7000-8000-000000000012";
const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const DIGEST_A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn v0_envelope_bytes() -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v0","request_id":"{V0_REQUEST_ID}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
    )
    .into_bytes()
}

fn v1_envelope_bytes() -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v1","request_id":"{V1_REQUEST_ID}","request_type":"execute","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{{"stage_id":"01900000-0000-7000-8000-000000000013","name":"code","kind":"probabilistic","actor":{{"performer":{{"kind":"model","id":"route:codegen"}},"accountable":"factory/coder"}},"verdict_kind":"pass-fail","verdict":"pass","started_at":"2026-11-20T16:00:00Z","ended_at":"2026-11-20T16:01:00Z","attempts":1,"artifacts":["{DIGEST_A}"],"model_invocations":[{{"provider":"example","model":"m","input_tokens":1,"output_tokens":1,"cost_usd":0.0,"accounting":"gateway-metered"}}]}}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"approvals":[{{"gate":"happy-gate","approver":"mario","approved_digest":"{DIGEST_A}","granted_at":"2026-11-20T16:05:00Z"}}],"pull_request":{{"repo":"example/app","number":1,"url":"recorded as plain text"}},"outcome":{{"status":"pending"}}}}"#
    )
    .into_bytes()
}

/// An invalid v1 envelope: the accountable producer of the approved digest
/// approves its own output (coded-invariant violation, not a decode error).
fn invalid_v1_envelope_bytes() -> Vec<u8> {
    let valid = String::from_utf8(v1_envelope_bytes()).unwrap();
    valid
        .replace(r#""approver":"mario""#, r#""approver":"factory/coder""#)
        .into_bytes()
}

#[tokio::test]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn mixed_version_chain_appends_and_verifies_clean() {
    let migrate_url = std::env::var("FACTORY_MIGRATE_DATABASE_URL")
        .expect("FACTORY_MIGRATE_DATABASE_URL must identify factory_migrate");
    let writer_url = std::env::var("FACTORY_WRITER_DATABASE_URL")
        .expect("FACTORY_WRITER_DATABASE_URL must identify factory_writer");
    let mut test_lock = PgConnection::connect(&migrate_url).await.unwrap();
    sqlx::query("SELECT pg_advisory_lock(106)")
        .execute(&mut test_lock)
        .await
        .unwrap();
    let migrate_pool = PgPool::connect(&migrate_url).await.unwrap();

    sqlx::raw_sql(
        "DROP TABLE IF EXISTS evidence_records, chain_head, mint_audit, attribution CASCADE",
    )
    .execute(&migrate_pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0001_evidence_store.sql"))
        .execute(&migrate_pool)
        .await
        .unwrap();

    let writer_pool = PgPool::connect(&writer_url).await.unwrap();
    let store = EvidenceStore::new(writer_pool.clone());
    assert_eq!(store.head().await.unwrap().last_hash, GENESIS_HASH);

    // Earlier record is v0; a later v1 record joins the same chain.
    let v0_bytes = v0_envelope_bytes();
    let (v0_seq, _) = store.append(&v0_bytes).await.unwrap();
    assert_eq!(v0_seq, 1);
    let v1_bytes = v1_envelope_bytes();
    let (v1_seq, _) = store.append_idempotent(&v1_bytes).await.unwrap();
    assert_eq!(v1_seq, 2);

    // Persisted payload bytes are exactly the supplied bytes.
    assert_eq!(
        store.get_by_seq(v0_seq).await.unwrap().unwrap().envelope,
        v0_bytes
    );
    assert_eq!(
        store.get_by_seq(v1_seq).await.unwrap().unwrap().envelope,
        v1_bytes
    );

    // The version-mixed chain verifies clean.
    match verify_chain(&writer_pool).await.unwrap() {
        ChainVerification::Clean {
            records_checked, ..
        } => assert_eq!(records_checked, 2),
        ChainVerification::Broken(broken) => panic!("mixed-version chain broke: {broken:?}"),
    }

    // Invalid v1 envelopes are rejected by BOTH append paths before any
    // write: no record insert, no head advancement.
    let invalid = invalid_v1_envelope_bytes();
    let head_before = store.head().await.unwrap();
    assert!(store.append(&invalid).await.is_err());
    assert!(store.append_idempotent(&invalid).await.is_err());
    assert!(
        store
            .append(br#"{"schema_version":"evidence-envelope.v2"}"#)
            .await
            .is_err()
    );
    assert_eq!(store.head().await.unwrap(), head_before);

    // Idempotent replay of the exact v1 bytes returns the existing row.
    let (replay_seq, _) = store.append_idempotent(&v1_bytes).await.unwrap();
    assert_eq!(replay_seq, v1_seq);

    sqlx::query("SELECT pg_advisory_unlock(106)")
        .execute(&mut test_lock)
        .await
        .unwrap();
}
