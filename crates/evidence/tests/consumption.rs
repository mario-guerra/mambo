//! SALSA-2-08 (E2-18): the event-scoped consumption-narration append.
//! Covers append-or-return against live PostgreSQL: the first append writes
//! exactly one v2 narration record; a semantically identical retry returns
//! the committed record without writing; reuse of the `approval_id` with
//! any differing identity field fails closed with `ConflictingConsumption`
//! and writes nothing; concurrent narrators of one consumption produce
//! exactly one narration; and the chain stays verifiably intact throughout.

use std::{
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

use contracts::EvidenceConsumptionV2;
use evidence::{ChainVerification, EvidenceError, EvidenceStore, verify_chain};
use sqlx::{PgPool, postgres::PgConnectOptions};

const REQUEST_A: &str = "01900000-0000-7000-8000-0000000000b1";
const REQUEST_B: &str = "01900000-0000-7000-8000-0000000000b2";
const APPROVAL_A: &str = "01900000-0000-7000-8000-0000000000c1";
const APPROVAL_B: &str = "01900000-0000-7000-8000-0000000000c2";
const APPROVAL_C: &str = "01900000-0000-7000-8000-0000000000c3";
const DIGEST_A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DIGEST_B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

fn pending_v0(request_id: &str) -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v0","request_id":"{request_id}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
    )
    .into_bytes()
}

fn entry(approval_id: &str, gate: &str, digest: &str, consumer_key: &str) -> EvidenceConsumptionV2 {
    EvidenceConsumptionV2 {
        approval_id: approval_id.parse().unwrap(),
        gate: gate.to_owned(),
        approved_digest: digest.to_owned(),
        consumer_key: consumer_key.to_owned(),
        consumed_at: "2026-11-22T20:00:00Z".parse().unwrap(),
    }
}

fn assert_conflict(result: &Result<evidence::ConsumptionNarration, EvidenceError>) {
    match result {
        Err(EvidenceError::ConflictingConsumption(_)) => {}
        other => panic!("expected ConflictingConsumption, got {other:?}"),
    }
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn consumption_narration_is_append_or_return_keyed_by_approval_id() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let database = format!("salsa_consumption_test_{}_{}", std::process::id(), suffix);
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
    sqlx::raw_sql(include_str!("../migrations/0001_evidence_store.sql"))
        .execute(&migrator)
        .await
        .unwrap();
    let writer = PgPool::connect_with(isolated_options(
        "SALSA_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    let store = EvidenceStore::new(writer.clone());

    // Narrating a consumption for a request with no evidence fails closed.
    let key = format!("{REQUEST_A}/code/1");
    let consumption = entry(APPROVAL_A, "plan-approval", DIGEST_A, &key);
    assert!(matches!(
        store.append_consumption(REQUEST_A, &consumption).await,
        Err(EvidenceError::InvalidEnvelope(_))
    ));

    store.append(&pending_v0(REQUEST_A)).await.unwrap();
    store.append(&pending_v0(REQUEST_B)).await.unwrap();

    // First narration: appended as a new chained v2 record.
    let first = store
        .append_consumption(REQUEST_A, &consumption)
        .await
        .unwrap();
    assert!(first.appended);
    assert_eq!(first.entry, consumption);

    // Semantically identical retry: returns the committed record, writes
    // nothing — even when the retry carries a different consumed_at.
    let mut retry = consumption.clone();
    retry.consumed_at = "2026-11-23T09:00:00Z".parse().unwrap();
    let replay = store.append_consumption(REQUEST_A, &retry).await.unwrap();
    assert!(!replay.appended);
    assert_eq!(replay.seq, first.seq);
    assert_eq!(replay.record_hash, first.record_hash);
    // The original narration is returned unchanged (original consumed_at).
    assert_eq!(replay.entry, consumption);

    // Conflicting reuse of the approval_id — differing gate, digest, or
    // consumer key — is an integrity failure and writes nothing.
    let wrong_digest = entry(APPROVAL_A, "plan-approval", DIGEST_B, &key);
    assert_conflict(&store.append_consumption(REQUEST_A, &wrong_digest).await);
    let wrong_gate = entry(APPROVAL_A, "other-gate", DIGEST_A, &key);
    assert_conflict(&store.append_consumption(REQUEST_A, &wrong_gate).await);
    let wrong_key = entry(
        APPROVAL_A,
        "plan-approval",
        DIGEST_A,
        &format!("{REQUEST_A}/code/2"),
    );
    assert_conflict(&store.append_consumption(REQUEST_A, &wrong_key).await);

    // A different approval narrates independently on its own request.
    let other = entry(
        APPROVAL_B,
        "plan-approval",
        DIGEST_B,
        &format!("{REQUEST_B}/code/1"),
    );
    let second = store.append_consumption(REQUEST_B, &other).await.unwrap();
    assert!(second.appended);
    assert_ne!(second.seq, first.seq);

    // Exactly one narration record exists per approval_id and the chain is
    // intact: the conflicting attempts wrote nothing.
    let records = store.get_by_request_id(REQUEST_A).await.unwrap();
    assert_eq!(records.len(), 2);
    let narrations = records
        .iter()
        .filter(|record| {
            serde_json::from_slice::<serde_json::Value>(&record.envelope)
                .unwrap()
                .get("consumptions")
                .is_some()
        })
        .count();
    assert_eq!(narrations, 1);
    assert!(matches!(
        verify_chain(&writer).await.unwrap(),
        ChainVerification::Clean {
            records_checked: 4,
            ..
        }
    ));

    // Concurrent narrators of one consumption: both succeed, exactly one
    // appends; the serialization point is the store, not the caller.
    let fresh = entry(
        APPROVAL_C,
        "plan-approval",
        DIGEST_B,
        &format!("{REQUEST_A}/review/1"),
    );
    let race: Vec<_> = (0..4)
        .map(|_| {
            let store = store.clone();
            let fresh = fresh.clone();
            tokio::spawn(async move { store.append_consumption(REQUEST_A, &fresh).await })
        })
        .collect();
    let mut appended = 0;
    for task in race {
        let narration = task.await.unwrap().unwrap();
        if narration.appended {
            appended += 1;
        }
    }
    assert_eq!(appended, 1);

    writer.close().await;
    migrator.close().await;
    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&maintenance)
        .await
        .unwrap();
    maintenance.close().await;
}
