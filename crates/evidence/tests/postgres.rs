use std::process::{Command, Output};

use evidence::{ChainBreakReason, ChainVerification, EvidenceStore, verify_chain};
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection, PgPool, Row};

const REQUEST_ID: &str = "01900000-0000-7000-8000-000000000001";
const GENESIS_HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn envelope_bytes(nonce: usize) -> Vec<u8> {
    format!(
        r#"{{"schema_version":"evidence-envelope.v0","request_id":"{REQUEST_ID}","provenance":{{"workflow_version":"test-{nonce}","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"pending"}}}}"#
    )
    .into_bytes()
}

fn hash_record(seq: i64, previous_hash: &str, envelope: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(seq.to_string().as_bytes());
    hasher.update(b"\n");
    hasher.update(previous_hash.as_bytes());
    hasher.update(b"\n");
    hasher.update(envelope);
    hex::encode(hasher.finalize())
}

#[tokio::test]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn postgres_conformance_smoke() {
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
    let initial_head = store.head().await.unwrap();
    assert_eq!(initial_head.last_seq, 0);
    assert_eq!(initial_head.last_hash, GENESIS_HASH);

    let mut tasks = Vec::new();
    for nonce in 0..64 {
        let task_store = store.clone();
        tasks.push(tokio::spawn(async move {
            let bytes = envelope_bytes(nonce);
            let appended = task_store.append(&bytes).await.unwrap();
            (appended, bytes)
        }));
    }

    let mut appended = Vec::new();
    for task in tasks {
        appended.push(task.await.unwrap());
    }
    appended.sort_by_key(|((seq, _), _)| *seq);
    assert_eq!(
        appended
            .iter()
            .map(|((seq, _), _)| *seq)
            .collect::<Vec<_>>(),
        (1..=64).collect::<Vec<_>>()
    );

    let mut previous_hash = GENESIS_HASH.to_owned();
    for ((seq, returned_hash), original_bytes) in &appended {
        let stored = store.get_by_seq(*seq).await.unwrap().unwrap();
        assert_eq!(&stored.envelope, original_bytes);
        assert_eq!(stored.prev_record_hash, previous_hash);
        assert_eq!(stored.record_hash, *returned_hash);
        assert_eq!(
            stored.record_hash,
            hash_record(*seq, &stored.prev_record_hash, &stored.envelope)
        );
        previous_hash = stored.record_hash;
    }

    let mut aborted = writer_pool.begin().await.unwrap();
    let row =
        sqlx::query("SELECT last_seq, last_hash FROM chain_head WHERE singleton = TRUE FOR UPDATE")
            .fetch_one(&mut *aborted)
            .await
            .unwrap();
    let aborted_seq: i64 = row.get::<i64, _>("last_seq") + 1;
    let aborted_previous: String = row.get("last_hash");
    let aborted_bytes = envelope_bytes(1000);
    let aborted_hash = hash_record(aborted_seq, &aborted_previous, &aborted_bytes);
    sqlx::query(
        "INSERT INTO evidence_records \
         (seq, request_id, prev_record_hash, record_hash, envelope) \
         VALUES ($1, $2::uuid, $3, $4, $5)",
    )
    .bind(aborted_seq)
    .bind(REQUEST_ID)
    .bind(&aborted_previous)
    .bind(&aborted_hash)
    .bind(&aborted_bytes)
    .execute(&mut *aborted)
    .await
    .unwrap();
    sqlx::query("UPDATE chain_head SET last_seq = $1, last_hash = $2 WHERE singleton = TRUE")
        .bind(aborted_seq)
        .bind(&aborted_hash)
        .execute(&mut *aborted)
        .await
        .unwrap();
    aborted.rollback().await.unwrap();

    let (seq_after_abort, _) = store.append(&envelope_bytes(1001)).await.unwrap();
    assert_eq!(seq_after_abort, aborted_seq);

    let head_before_invalid = store.head().await.unwrap();
    assert!(
        store
            .append(br#"{"schema_version":"wrong"}"#)
            .await
            .is_err()
    );
    assert_eq!(store.head().await.unwrap(), head_before_invalid);

    let update_error = sqlx::query("UPDATE evidence_records SET envelope = envelope WHERE seq = 1")
        .execute(&writer_pool)
        .await
        .unwrap_err();
    assert!(update_error.as_database_error().is_some());
    let delete_error = sqlx::query("DELETE FROM evidence_records WHERE seq = 1")
        .execute(&writer_pool)
        .await
        .unwrap_err();
    assert!(delete_error.as_database_error().is_some());

    let records = store.get_by_request_id(REQUEST_ID).await.unwrap();
    assert_eq!(records.len(), 65);
}

async fn reset_evidence_store(migrate_pool: &PgPool) {
    sqlx::raw_sql(
        "DROP TABLE IF EXISTS evidence_records, chain_head, mint_audit, attribution CASCADE",
    )
    .execute(migrate_pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0001_evidence_store.sql"))
        .execute(migrate_pool)
        .await
        .unwrap();
}

async fn append_records(store: &EvidenceStore, count: usize) {
    for nonce in 0..count {
        store.append(&envelope_bytes(nonce)).await.unwrap();
    }
}

fn run_mambo_evidence(arguments: &[&str]) -> Output {
    let mut command = if let Ok(binary) = std::env::var("MAMBO_TEST_BIN") {
        Command::new(binary)
    } else {
        let mut cargo = Command::new(env!("CARGO"));
        cargo
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/.."))
            .args(["run", "--quiet", "-p", "mambo-cli", "--"]);
        cargo
    };
    command.arg("evidence").args(arguments).output().unwrap()
}

#[tokio::test]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn evidence_cli_retrieves_all_modes_and_serves_broken_chain() {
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
    let writer_pool = PgPool::connect(&writer_url).await.unwrap();
    let store = EvidenceStore::new(writer_pool);

    reset_evidence_store(&migrate_pool).await;
    let first = envelope_bytes(700);
    let second = envelope_bytes(701);
    store.append(&first).await.unwrap();
    store.append(&second).await.unwrap();

    let default = run_mambo_evidence(&[REQUEST_ID]);
    assert!(default.status.success());
    assert!(default.stdout.starts_with(b"{\n  \"schema_version\":"));
    assert_eq!(
        String::from_utf8(default.stdout)
            .unwrap()
            .matches("\"schema_version\"")
            .count(),
        2
    );

    let raw = run_mambo_evidence(&[REQUEST_ID, "--raw"]);
    assert!(raw.status.success());
    assert_eq!(raw.stdout, [first.as_slice(), second.as_slice()].concat());

    let hashes = run_mambo_evidence(&[REQUEST_ID, "--hash"]);
    assert!(hashes.status.success());
    let hash_output = String::from_utf8(hashes.stdout).unwrap();
    assert_eq!(hash_output.lines().count(), 2);
    assert!(hash_output.lines().all(|line| {
        line.contains("seq=")
            && line.contains(" record_hash=")
            && line.contains(" prev_record_hash=")
    }));

    let verified = run_mambo_evidence(&[REQUEST_ID, "--verify"]);
    assert!(verified.status.success());
    assert!(
        String::from_utf8(verified.stderr)
            .unwrap()
            .contains("evidence chain verification: clean")
    );

    let missing = run_mambo_evidence(&["01900000-0000-7000-8000-000000000099"]);
    assert_eq!(missing.status.code(), Some(2));

    sqlx::query("UPDATE evidence_records SET record_hash = repeat('f', 64) WHERE seq = 1")
        .execute(&migrate_pool)
        .await
        .unwrap();
    let broken = run_mambo_evidence(&[REQUEST_ID, "--verify"]);
    assert_eq!(broken.status.code(), Some(1));
    assert!(broken.stdout.starts_with(b"{\n  \"schema_version\":"));
    assert!(
        String::from_utf8(broken.stderr)
            .unwrap()
            .contains("WARNING: EVIDENCE CHAIN VERIFICATION FAILED")
    );

    reset_evidence_store(&migrate_pool).await;
}

#[tokio::test]
#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]
async fn verify_chain_detects_corruption_and_head_forks() {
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
    let writer_pool = PgPool::connect(&writer_url).await.unwrap();
    let store = EvidenceStore::new(writer_pool.clone());

    reset_evidence_store(&migrate_pool).await;
    append_records(&store, 3).await;
    assert_eq!(
        verify_chain(&writer_pool).await.unwrap(),
        ChainVerification::Clean {
            records_checked: 3,
            chain_head: store.head().await.unwrap(),
        }
    );

    sqlx::query("UPDATE evidence_records SET envelope = set_byte(envelope, 0, get_byte(envelope, 0) # 1) WHERE seq = 2")
        .execute(&migrate_pool)
        .await
        .unwrap();
    assert_eq!(
        verify_chain(&writer_pool).await.unwrap(),
        ChainVerification::Broken(evidence::ChainBreak {
            seq: 2,
            reason: ChainBreakReason::RecordHashMismatch,
        })
    );

    reset_evidence_store(&migrate_pool).await;
    append_records(&store, 3).await;
    sqlx::query("DELETE FROM evidence_records WHERE seq = 2")
        .execute(&migrate_pool)
        .await
        .unwrap();
    assert_eq!(
        verify_chain(&writer_pool).await.unwrap(),
        ChainVerification::Broken(evidence::ChainBreak {
            seq: 2,
            reason: ChainBreakReason::SequenceGap,
        })
    );

    reset_evidence_store(&migrate_pool).await;
    append_records(&store, 3).await;
    sqlx::query(
        "UPDATE chain_head SET last_seq = 1, last_hash = \
         (SELECT record_hash FROM evidence_records WHERE seq = 1) WHERE singleton = TRUE",
    )
    .execute(&migrate_pool)
    .await
    .unwrap();
    assert!(store.append(&envelope_bytes(99)).await.is_err());
    assert_eq!(
        verify_chain(&writer_pool).await.unwrap(),
        ChainVerification::Broken(evidence::ChainBreak {
            seq: 4,
            reason: ChainBreakReason::ChainHeadMismatch,
        })
    );
}
