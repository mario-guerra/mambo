//! Database-gated integration tests for the immutable credential audit
//! schema (SALSA-2-13): mint/outcome cardinality, the revoked-XOR-exception
//! constraint, the typed exception prefix, disposition uniqueness and FKs,
//! publication-record round trips, and the writer role's lack of UPDATE
//! and DELETE on every one of these tables.
//!
//! `#[ignore]`d: they require a disposable PostgreSQL with the factory
//! role topology (infra/compose) via `MAMBO_TEST_ADMIN_DATABASE_URL`,
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, and `MAMBO_TEST_WRITER_DATABASE_URL`.

use std::str::FromStr;

use chrono::{Duration, Utc};
use gh::persistence::{
    CredentialLedger, GhStoreError, PublicationLedger, PublicationRecord, PublicationTarget,
    REVOCATION_EXCEPTION_PREFIX,
};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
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
        "mambo_gh_store_{}_{}",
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
    sqlx::raw_sql(include_str!("../migrations/0001_credential_audit.sql"))
        .execute(&migrator)
        .await
        .unwrap();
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

const PERMISSIONS: &str = r#"{"contents":"write","pull_requests":"write"}"#;

async fn seeded_mint(ledger: &CredentialLedger) -> Uuid {
    ledger
        .insert_mint(
            Uuid::now_v7(),
            42,
            "mario-guerra/mambo",
            PERMISSIONS,
            Utc::now(),
            Utc::now() + Duration::hours(1),
        )
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn mint_outcome_cardinality_is_one_and_the_projection_round_trips() {
    let db = disposable_db().await;
    let ledger = CredentialLedger::new(db.writer.clone());

    let mint_id = seeded_mint(&ledger).await;
    let rows = ledger.audit_rows().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mint_id, mint_id);
    assert_eq!(rows[0].installation_id, 42);
    assert_eq!(rows[0].repository, "mario-guerra/mambo");
    assert!(rows[0].revoked_at.is_none() && rows[0].revocation_exception.is_none());

    ledger.record_revoked(mint_id, Utc::now()).await.unwrap();
    let row = ledger.audit_row(mint_id).await.unwrap().unwrap();
    assert!(row.revoked_at.is_some());
    assert!(row.revocation_exception.is_none());

    // A second outcome row for the same mint is impossible: finalization
    // is terminal.
    let second = ledger
        .record_revocation_exception(
            mint_id,
            &format!("{REVOCATION_EXCEPTION_PREFIX}transport: later"),
        )
        .await;
    assert!(matches!(second, Err(GhStoreError(_))), "{second:?}");
    // And still exactly one projection row.
    assert_eq!(ledger.audit_rows().await.unwrap().len(), 1);

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn outcome_mutual_exclusion_and_exception_prefix_are_schema_enforced() {
    let db = disposable_db().await;
    let ledger = CredentialLedger::new(db.writer.clone());
    let mint_id = seeded_mint(&ledger).await;

    // Both-set is refused by the XOR CHECK even through raw SQL.
    let both = sqlx::query(
        "INSERT INTO credential_revocation_outcomes (mint_id, revoked_at, revocation_exception) \
         VALUES ($1::uuid, now(), $2)",
    )
    .bind(mint_id.to_string())
    .bind(format!("{REVOCATION_EXCEPTION_PREFIX}transport: x"))
    .execute(&db.writer)
    .await;
    assert!(both.is_err(), "revoked_at XOR revocation_exception");

    // Neither-set is refused too.
    let neither =
        sqlx::query("INSERT INTO credential_revocation_outcomes (mint_id) VALUES ($1::uuid)")
            .bind(mint_id.to_string())
            .execute(&db.writer)
            .await;
    assert!(neither.is_err(), "an outcome must record exactly one fact");

    // A free-text exception without the typed prefix is refused.
    let untyped = sqlx::query(
        "INSERT INTO credential_revocation_outcomes (mint_id, revocation_exception) \
         VALUES ($1::uuid, 'revocation went wrong')",
    )
    .bind(mint_id.to_string())
    .execute(&db.writer)
    .await;
    assert!(
        untyped.is_err(),
        "exception rows must carry the typed prefix"
    );

    // The ledger's typed exception is accepted and reads back verbatim.
    let exception = format!("{REVOCATION_EXCEPTION_PREFIX}transport: connection reset");
    ledger
        .record_revocation_exception(mint_id, &exception)
        .await
        .unwrap();
    let row = ledger.audit_row(mint_id).await.unwrap().unwrap();
    assert_eq!(
        row.revocation_exception.as_deref(),
        Some(exception.as_str())
    );
    assert!(row.revoked_at.is_none());

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn dispositions_are_unique_fk_bound_and_non_blank() {
    let db = disposable_db().await;
    let ledger = CredentialLedger::new(db.writer.clone());
    let mint_id = seeded_mint(&ledger).await;
    ledger
        .record_revocation_exception(
            mint_id,
            &format!("{REVOCATION_EXCEPTION_PREFIX}transport: reset"),
        )
        .await
        .unwrap();

    // Unknown mint row: the FK refuses.
    let unknown = ledger
        .insert_disposition(Uuid::now_v7(), "operator/mario-guerra", "rotated key")
        .await;
    assert!(unknown.is_err(), "dispositions must reference a mint row");

    // Blank note: the CHECK refuses.
    let blank = ledger
        .insert_disposition(mint_id, "operator/mario-guerra", "   ")
        .await;
    assert!(blank.is_err(), "a disposition needs a non-blank note");

    ledger
        .insert_disposition(mint_id, "operator/mario-guerra", "rotated the app key")
        .await
        .unwrap();
    let rows = ledger.dispositions().await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].mint_id, mint_id);
    assert_eq!(rows[0].resolved_by, "operator/mario-guerra");
    assert_eq!(rows[0].note, "rotated the app key");
    assert!(ledger.disposition_for(mint_id).await.unwrap().is_some());

    // One disposition per mint, forever.
    let duplicate = ledger
        .insert_disposition(mint_id, "operator/mario-guerra", "again")
        .await;
    assert!(duplicate.is_err(), "dispositions are one-per-mint");

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn publication_records_round_trip_and_refuse_duplicates() {
    let db = disposable_db().await;
    let ledger = PublicationLedger::new(db.writer.clone());
    let record = PublicationRecord {
        request_id: Uuid::now_v7(),
        result_tree_digest: format!("sha256:{}", "a".repeat(64)),
        branch: "mambo/req".to_owned(),
        head_sha: "b".repeat(40),
        target: PublicationTarget::Github,
        pr_number: Some(7),
        pr_url: Some("https://github.com/mario-guerra/mambo/pull/7".to_owned()),
        comment_id: Some(99),
        created_at: Utc::now(),
    };
    ledger.insert(&record).await.unwrap();
    let read = ledger.get(record.request_id).await.unwrap().unwrap();
    assert_eq!(read.result_tree_digest, record.result_tree_digest);
    assert_eq!(read.branch, record.branch);
    assert_eq!(read.target, PublicationTarget::Github);
    assert_eq!(read.pr_number, Some(7));
    assert_eq!(ledger.all().await.unwrap().len(), 1);

    // One publication record per request, forever.
    assert!(ledger.insert(&record).await.is_err());

    // A non-canonical digest is refused by the CHECK.
    let mut malformed = record.clone();
    malformed.request_id = Uuid::now_v7();
    malformed.result_tree_digest = "not-a-digest".to_owned();
    assert!(ledger.insert(&malformed).await.is_err());

    // SALSA-3-08: a local record round-trips with no PR-shaped fields.
    let local = PublicationRecord {
        request_id: Uuid::now_v7(),
        result_tree_digest: format!("sha256:{}", "e".repeat(64)),
        branch: "mambo/local".to_owned(),
        head_sha: "f".repeat(40),
        target: PublicationTarget::Local,
        pr_number: None,
        pr_url: None,
        comment_id: None,
        created_at: Utc::now(),
    };
    ledger.insert(&local).await.unwrap();
    let read = ledger.get(local.request_id).await.unwrap().unwrap();
    assert_eq!(read.target, PublicationTarget::Local);
    assert_eq!(read.pr_number, None);
    assert_eq!(read.pr_url, None);
    assert_eq!(read.comment_id, None);

    // The target-shape CHECK refuses mixed shapes: a local record with a
    // PR number, and a github record missing one.
    let mut mixed = local.clone();
    mixed.request_id = Uuid::now_v7();
    mixed.pr_number = Some(12);
    assert!(ledger.insert(&mixed).await.is_err());
    let mut partial = record.clone();
    partial.request_id = Uuid::now_v7();
    partial.comment_id = None;
    assert!(ledger.insert(&partial).await.is_err());

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn the_writer_role_cannot_update_or_delete_audit_history() {
    let db = disposable_db().await;
    let ledger = CredentialLedger::new(db.writer.clone());
    let mint_id = seeded_mint(&ledger).await;
    ledger.record_revoked(mint_id, Utc::now()).await.unwrap();
    ledger
        .insert_disposition(mint_id, "operator/mario-guerra", "note")
        .await
        .err(); // cleanly-revoked rows are not defects; ignore the refusal here
    let publications = PublicationLedger::new(db.writer.clone());
    publications
        .insert(&PublicationRecord {
            request_id: Uuid::now_v7(),
            result_tree_digest: format!("sha256:{}", "c".repeat(64)),
            branch: "mambo/x".to_owned(),
            head_sha: "d".repeat(40),
            target: PublicationTarget::Github,
            pr_number: Some(1),
            pr_url: Some("https://example.invalid/pr/1".to_owned()),
            comment_id: Some(2),
            created_at: Utc::now(),
        })
        .await
        .unwrap();

    for statement in [
        "UPDATE credential_mints SET repository = 'evil/repo'",
        "DELETE FROM credential_mints",
        "UPDATE credential_revocation_outcomes SET revoked_at = now()",
        "DELETE FROM credential_revocation_outcomes",
        "UPDATE publication_records SET pr_number = 999",
        "DELETE FROM publication_records",
        "UPDATE credential_dispositions SET note = 'rewritten'",
        "DELETE FROM credential_dispositions",
    ] {
        let outcome = sqlx::raw_sql(statement).execute(&db.writer).await;
        assert!(
            outcome.is_err(),
            "factory_writer must not be able to run: {statement}"
        );
    }

    db.drop_database().await;
}
