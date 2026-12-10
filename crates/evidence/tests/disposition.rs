//! SALSA-2-14 §4.4: the conditional disposition-resolution append. Covers
//! the observe-then-append TOCTOU surface against live PostgreSQL: the
//! append succeeds only while the named escalation is still the request's
//! latest record; every stale path fails closed with a stable
//! `StaleResolution` error and writes nothing; a concurrent duplicate
//! resolution loses deterministically.

use std::{
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};

use evidence::{ChainVerification, EvidenceError, EvidenceStore, verify_chain};
use sqlx::{PgPool, postgres::PgConnectOptions};

const REQUEST_A: &str = "01900000-0000-7000-8000-0000000000aa";
const REQUEST_B: &str = "01900000-0000-7000-8000-0000000000ab";
const DIGEST_A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

fn escalated_v0(request_id: &str) -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v0","request_id":"{request_id}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"escalated","escalation":{{"gate":"critique","iterations":3,"defects":["named defect"]}}}}}}"#
    )
    .into_bytes()
}

fn pending_v0(request_id: &str) -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v0","request_id":"{request_id}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
    )
    .into_bytes()
}

/// MAMBO-8-03: a NEW disposition resolution — declared v3, carrying the
/// author's one-line reason. This is the only shape the disposition
/// append path accepts now.
fn resolution_v3(request_id: &str, status: &str, seq: i64, record_hash: &str) -> Vec<u8> {
    resolution(
        "evidence-envelope.v3",
        request_id,
        status,
        seq,
        record_hash,
        Some("the recorded defects were weighed and answered"),
    )
}

/// A historical (pre-v3) resolution: declared v2, stating no reason.
/// Still readable and still chain-verifiable; no longer appendable
/// through the disposition path.
fn resolution_v2(request_id: &str, status: &str, seq: i64, record_hash: &str) -> Vec<u8> {
    resolution(
        "evidence-envelope.v2",
        request_id,
        status,
        seq,
        record_hash,
        None,
    )
}

fn resolution(
    schema_version: &str,
    request_id: &str,
    status: &str,
    seq: i64,
    record_hash: &str,
    summary: Option<&str>,
) -> Vec<u8> {
    let basis = if status == "accepted" {
        r#""acceptance_basis":["human-verdict"],"#
    } else {
        ""
    };
    let summary = summary.map_or_else(String::new, |line| format!(r#","summary":"{line}""#));
    format!(
        r#"{{"schema_version":"{schema_version}","request_id":"{request_id}","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T2","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"{status}",{basis}"disposition":{{"artifact_digest":"{DIGEST_A}","author":"mario","resolves_evidence_seq":{seq},"resolves_record_hash":"{record_hash}"{summary}}}}}}}"#
    )
    .into_bytes()
}

fn assert_stale(result: Result<(i64, String), EvidenceError>) {
    match result {
        Err(EvidenceError::StaleResolution(_)) => {}
        other => panic!("expected StaleResolution, got {other:?}"),
    }
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn conditional_resolution_append_is_toctou_safe() {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let database = format!("mambo_disposition_test_{}_{}", std::process::id(), suffix);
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
    sqlx::raw_sql(include_str!("../migrations/0001_evidence_store.sql"))
        .execute(&migrator)
        .await
        .unwrap();
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    let store = EvidenceStore::new(writer.clone());

    // Baseline: an escalated record for request A.
    let (escalation_seq, escalation_hash) = store.append(&escalated_v0(REQUEST_A)).await.unwrap();

    // Prevalidation failures never reach the locks: a linkage naming the
    // wrong seq/hash, and a request mismatch between argument and envelope.
    assert!(matches!(
        store
            .append_disposition_resolution(
                REQUEST_A,
                escalation_seq,
                &escalation_hash,
                &resolution_v3(REQUEST_A, "accepted", escalation_seq + 1, &escalation_hash),
            )
            .await,
        Err(EvidenceError::InvalidEnvelope(_))
    ));
    assert!(matches!(
        store
            .append_disposition_resolution(
                REQUEST_B,
                escalation_seq,
                &escalation_hash,
                &resolution_v3(REQUEST_A, "accepted", escalation_seq, &escalation_hash),
            )
            .await,
        Err(EvidenceError::InvalidEnvelope(_))
    ));

    // MAMBO-8-03: a NEW resolution that declares v2 is refused before
    // any lock is taken — the record kind moved to v3 and the reason is
    // no longer optional. A v3 resolution that states no reason, and one
    // that only echoes the ruling word, are refused the same way.
    for (envelope, expectation) in [
        (
            resolution_v2(REQUEST_A, "accepted", escalation_seq, &escalation_hash),
            "a v2 resolution is no longer accepted",
        ),
        (
            resolution(
                "evidence-envelope.v3",
                REQUEST_A,
                "accepted",
                escalation_seq,
                &escalation_hash,
                None,
            ),
            "a v3 resolution must carry its summary",
        ),
        (
            resolution(
                "evidence-envelope.v3",
                REQUEST_A,
                "accepted",
                escalation_seq,
                &escalation_hash,
                Some("accepted"),
            ),
            "a summary that only repeats the ruling states no reason",
        ),
    ] {
        assert!(
            matches!(
                store
                    .append_disposition_resolution(
                        REQUEST_A,
                        escalation_seq,
                        &escalation_hash,
                        &envelope,
                    )
                    .await,
                Err(EvidenceError::InvalidEnvelope(_))
            ),
            "{expectation}"
        );
    }
    assert_eq!(
        store.get_by_request_id(REQUEST_A).await.unwrap().len(),
        1,
        "every refused resolution appended nothing"
    );

    // An ordinary append slips in between observation and resolution: the
    // resolution is stale, fails closed, and writes nothing.
    let head_before = store.head().await.unwrap();
    store.append(&escalated_v0(REQUEST_A)).await.unwrap();
    assert_stale(
        store
            .append_disposition_resolution(
                REQUEST_A,
                escalation_seq,
                &escalation_hash,
                &resolution_v3(REQUEST_A, "accepted", escalation_seq, &escalation_hash),
            )
            .await,
    );
    let head_after = store.head().await.unwrap();
    assert_eq!(head_after.last_seq, head_before.last_seq + 1);

    // The repeated escalation is a NEW escalation: only a disposition naming
    // its own seq/hash resolves it. Two concurrent resolvers race; exactly
    // one wins and the loser is stale with no duplicate append.
    let records = store.get_by_request_id(REQUEST_A).await.unwrap();
    let latest = records.last().unwrap().clone();
    let accept = resolution_v3(REQUEST_A, "accepted", latest.seq, &latest.record_hash);
    let reject = resolution_v3(REQUEST_A, "rejected", latest.seq, &latest.record_hash);
    let (first_store, second_store) = (store.clone(), store.clone());
    let (expected_seq, expected_hash) = (latest.seq, latest.record_hash.clone());
    let (seq_two, hash_two) = (latest.seq, latest.record_hash.clone());
    let first = tokio::spawn(async move {
        first_store
            .append_disposition_resolution(REQUEST_A, expected_seq, &expected_hash, &accept)
            .await
    });
    let second = tokio::spawn(async move {
        second_store
            .append_disposition_resolution(REQUEST_A, seq_two, &hash_two, &reject)
            .await
    });
    let outcomes = [first.await.unwrap(), second.await.unwrap()];
    let winners = outcomes.iter().filter(|result| result.is_ok()).count();
    assert_eq!(winners, 1, "exactly one concurrent resolution may commit");
    assert_stale(outcomes.into_iter().find(Result::is_err).unwrap());

    // Replaying the winning resolution after commit is stale, not retried:
    // the escalation is no longer the latest record.
    let replay = resolution_v3(REQUEST_A, "accepted", latest.seq, &latest.record_hash);
    assert_stale(
        store
            .append_disposition_resolution(REQUEST_A, latest.seq, &latest.record_hash, &replay)
            .await,
    );

    // A request whose latest record is not escalated cannot be resolved.
    let (pending_seq, pending_hash) = store.append(&pending_v0(REQUEST_B)).await.unwrap();
    assert_stale(
        store
            .append_disposition_resolution(
                REQUEST_B,
                pending_seq,
                &pending_hash,
                &resolution_v3(REQUEST_B, "rejected", pending_seq, &pending_hash),
            )
            .await,
    );

    // MAMBO-8-03: history is mixed. A pre-v3 (declared v2) disposition
    // record — the shape every resolution had before this ticket — is
    // still appendable as an ordinary record, still readable, and still
    // hashes into the same chain. Nothing was backfilled to reach it.
    let (historical_seq, historical_hash) = store.append(&escalated_v0(REQUEST_B)).await.unwrap();
    store
        .append(&resolution_v2(
            REQUEST_B,
            "rejected",
            historical_seq,
            &historical_hash,
        ))
        .await
        .unwrap();
    let historical = store.get_by_request_id(REQUEST_B).await.unwrap();
    let latest_historical = historical.last().unwrap();
    evidence::validate_declared(&latest_historical.envelope)
        .expect("a pre-v3 disposition record stays readable");

    // The chain stays verifiably clean: every stale path wrote nothing and
    // the one successful resolution is correctly chained.
    let verification = verify_chain(&writer).await.unwrap();
    match verification {
        ChainVerification::Clean {
            records_checked, ..
        } => assert_eq!(records_checked, 6),
        ChainVerification::Broken(break_point) => {
            panic!("chain broken after conditional appends: {break_point:?}")
        }
    }

    writer.close().await;
    migrator.close().await;
    sqlx::raw_sql(&format!("DROP DATABASE {database} (FORCE)"))
        .execute(&maintenance)
        .await
        .unwrap();
    maintenance.close().await;
}
