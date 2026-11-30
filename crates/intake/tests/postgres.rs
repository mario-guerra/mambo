//! Database-gated integration tests for the durable intake admission
//! records (SALSA-3-12, E3-01): the `intake/0001` migration applies
//! cleanly, admission records round-trip and survive a store restart,
//! duplicate inserts are first-writer-wins, the dispatch correlation
//! requires an existing record (no invocation without a record, enforced
//! by the schema itself), and the writer role cannot UPDATE or DELETE
//! admission history.
//!
//! `#[ignore]`d: they require a disposable PostgreSQL with the factory
//! role topology (infra/compose) via `SALSA_TEST_ADMIN_DATABASE_URL`,
//! `SALSA_TEST_MIGRATE_DATABASE_URL`, and `SALSA_TEST_WRITER_DATABASE_URL`.
//! Per E3-06/E3-07 they never touch the live `factory` database: every
//! test creates its own scratch database and drops it afterwards.

use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};
use contracts::{PolicyDecisionValue, RiskTier};
use intake::{IntakeRecord, IntakeStore};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;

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

/// The crate's migrations in `salsa migrate` registry order; tests that
/// prove historical-row compatibility apply a prefix of this list.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_intake_records.sql"),
    include_str!("../migrations/0002_declared_ticket_path.sql"),
];

async fn disposable_db() -> Disposable {
    disposable_db_with(MIGRATIONS).await
}

async fn disposable_db_with(migrations: &[&str]) -> Disposable {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let database = format!(
        "salsa_intake_store_{}_{unique}_{}",
        std::process::id(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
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
    for migration in migrations {
        sqlx::raw_sql(migration).execute(&migrator).await.unwrap();
    }
    let writer = PgPool::connect_with(isolated_options(
        "SALSA_TEST_WRITER_DATABASE_URL",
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

const REQUEST_ID: &str = "018f47a1-7b6c-7abc-8def-0123456789ab";
const OTHER_REQUEST_ID: &str = "018f47a1-7b6c-7abc-8def-0123456789ac";

fn admission_record(request_id: &str) -> IntakeRecord {
    IntakeRecord {
        request_id: request_id.to_owned(),
        ticket_digest: format!("sha256:{}", "a".repeat(64)),
        requester_principal: "operator".to_owned(),
        submitted_at: DateTime::<Utc>::from_timestamp_micros(1_763_380_800_000_000)
            .expect("fixture timestamp"),
        risk_tier: RiskTier::T2,
        target_refs: vec![format!("example/service@{}", "b".repeat(40))],
        policy_rule: "risk-tiers v0".to_owned(),
        policy_decision: PolicyDecisionValue::AutoProceed,
        declared_ticket_path: None,
    }
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn admission_records_round_trip_and_survive_a_store_restart() {
    let db = disposable_db().await;
    let store = IntakeStore::Postgres(db.writer.clone());

    assert!(store.find_record(REQUEST_ID).await.unwrap().is_none());
    let record = admission_record(REQUEST_ID);
    store.insert_record(&record).await.unwrap();
    assert_eq!(store.find_record(REQUEST_ID).await.unwrap(), Some(record));
    assert!(store.find_invocation(REQUEST_ID).await.unwrap().is_none());

    let invocation = store
        .record_invocation(REQUEST_ID, "inv_live123")
        .await
        .unwrap();
    assert_eq!(invocation, "inv_live123");

    // Restart durability: a brand-new store over the same database still
    // answers both lookups — nothing lived in process memory.
    let restarted = IntakeStore::Postgres(db.writer.clone());
    let read = restarted.find_record(REQUEST_ID).await.unwrap().unwrap();
    assert_eq!(read.ticket_digest, format!("sha256:{}", "a".repeat(64)));
    assert_eq!(read.risk_tier, RiskTier::T2);
    assert_eq!(read.policy_decision, PolicyDecisionValue::AutoProceed);
    assert_eq!(
        read.target_refs,
        vec![format!("example/service@{}", "b".repeat(40))]
    );
    assert_eq!(
        restarted.find_invocation(REQUEST_ID).await.unwrap(),
        Some("inv_live123".to_owned())
    );

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn duplicate_writes_are_first_writer_wins_and_never_mutate_history() {
    let db = disposable_db().await;
    let store = IntakeStore::Postgres(db.writer.clone());

    let original = admission_record(REQUEST_ID);
    store.insert_record(&original).await.unwrap();

    // A concurrent duplicate insert (same id, different content) changes
    // nothing: ON CONFLICT DO NOTHING + the authoritative re-read. The
    // declared ticket path is part of that immutable history (SALSA-3-21).
    let mut rival = admission_record(REQUEST_ID);
    rival.ticket_digest = format!("sha256:{}", "c".repeat(64));
    rival.requester_principal = "rival".to_owned();
    rival.declared_ticket_path = Some("docs/tickets/rival.md".to_owned());
    store.insert_record(&rival).await.unwrap();
    assert_eq!(store.find_record(REQUEST_ID).await.unwrap(), Some(original));

    // The dispatch-correlation race has one winner, returned to everyone.
    let first = store
        .record_invocation(REQUEST_ID, "inv_first")
        .await
        .unwrap();
    let second = store
        .record_invocation(REQUEST_ID, "inv_second")
        .await
        .unwrap();
    assert_eq!(first, "inv_first");
    assert_eq!(second, "inv_first");

    db.drop_database().await;
}

/// SALSA-3-21: a plan admission's declared ticket path round-trips
/// verbatim (no normalization anywhere between bind and decode), and a
/// non-plan admission stores SQL NULL that decodes as `None`.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn declared_ticket_path_round_trips_verbatim_and_non_plan_rows_are_null() {
    let db = disposable_db().await;
    let store = IntakeStore::Postgres(db.writer.clone());

    // A deliberately exact, non-normalized value: any trimming, separator
    // rewriting, or canonicalization would break the equality below.
    let declared = "docs/tickets/./SALSA-3-21  persist path.md";
    let mut plan = admission_record(REQUEST_ID);
    plan.declared_ticket_path = Some(declared.to_owned());
    store.insert_record(&plan).await.unwrap();
    let read = store.find_record(REQUEST_ID).await.unwrap().unwrap();
    assert_eq!(read.declared_ticket_path.as_deref(), Some(declared));
    assert_eq!(read, plan);

    // Non-plan shape: the fixture's `None` must land as SQL NULL.
    store
        .insert_record(&admission_record(OTHER_REQUEST_ID))
        .await
        .unwrap();
    let null_in_sql: bool = sqlx::query_scalar(
        "SELECT declared_ticket_path IS NULL FROM intake_records WHERE request_id = $1::uuid",
    )
    .bind(OTHER_REQUEST_ID)
    .fetch_one(&db.writer)
    .await
    .unwrap();
    assert!(null_in_sql, "non-plan admissions must store SQL NULL");
    let read = store.find_record(OTHER_REQUEST_ID).await.unwrap().unwrap();
    assert_eq!(read.declared_ticket_path, None);

    db.drop_database().await;
}

/// SALSA-3-21 historical compatibility: a row written under the 0001
/// schema (before `declared_ticket_path` existed) stays readable through
/// the current store mapping after 0002 is applied, decoding as `None` —
/// no backfill, no rewrite.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn rows_admitted_before_0002_read_back_with_a_null_declared_ticket_path() {
    // Apply only 0001, so the insert below is a genuine old-shape row.
    let db = disposable_db_with(&MIGRATIONS[..1]).await;
    sqlx::query(
        "INSERT INTO intake_records \
         (request_id, ticket_digest, requester_principal, submitted_at, risk_tier, \
          target_refs, policy_rule, policy_decision, disposition) \
         VALUES ($1::uuid, $2, 'operator', now(), 'T2', '[]'::jsonb, \
                 'risk-tiers v0', 'auto-proceed', 'admitted')",
    )
    .bind(REQUEST_ID)
    .bind(format!("sha256:{}", "a".repeat(64)))
    .execute(&db.writer)
    .await
    .unwrap();

    // The additive migration lands after the row already exists.
    sqlx::raw_sql(MIGRATIONS[1])
        .execute(&db.migrator)
        .await
        .unwrap();

    let store = IntakeStore::Postgres(db.writer.clone());
    let read = store.find_record(REQUEST_ID).await.unwrap().unwrap();
    assert_eq!(read.declared_ticket_path, None);
    assert_eq!(read.requester_principal, "operator");

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn schema_refuses_orphan_dispatches_and_malformed_records() {
    let db = disposable_db().await;
    let store = IntakeStore::Postgres(db.writer.clone());

    // No invocation without a record: the FK refuses the orphan even
    // through a direct insert, independent of application ordering.
    let orphan = sqlx::query(
        "INSERT INTO intake_dispatches (request_id, invocation_id) VALUES ($1::uuid, 'inv_x')",
    )
    .bind(OTHER_REQUEST_ID)
    .execute(&db.writer)
    .await;
    assert!(orphan.is_err(), "dispatches must reference a record");

    // A non-canonical digest is refused by the CHECK.
    let mut malformed = admission_record(REQUEST_ID);
    malformed.ticket_digest = "not-a-digest".to_owned();
    assert!(store.insert_record(&malformed).await.is_err());

    // An unknown disposition is refused: this ledger only records
    // admissions until a later migration widens the CHECK.
    let refused = sqlx::query(
        "INSERT INTO intake_records \
         (request_id, ticket_digest, requester_principal, submitted_at, risk_tier, \
          target_refs, policy_rule, policy_decision, disposition) \
         VALUES ($1::uuid, $2, 'operator', now(), 'T2', '[]'::jsonb, \
                 'risk-tiers v0', 'auto-proceed', 'refused')",
    )
    .bind(REQUEST_ID)
    .bind(format!("sha256:{}", "d".repeat(64)))
    .execute(&db.writer)
    .await;
    assert!(refused.is_err(), "disposition CHECK admits only 'admitted'");

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn the_writer_role_cannot_update_or_delete_admission_history() {
    let db = disposable_db().await;
    let store = IntakeStore::Postgres(db.writer.clone());
    store
        .insert_record(&admission_record(REQUEST_ID))
        .await
        .unwrap();
    store
        .record_invocation(REQUEST_ID, "inv_live123")
        .await
        .unwrap();

    for statement in [
        "UPDATE intake_records SET risk_tier = 'T0'",
        "DELETE FROM intake_records",
        "UPDATE intake_dispatches SET invocation_id = 'forged'",
        "DELETE FROM intake_dispatches",
        "TRUNCATE intake_dispatches, intake_records",
    ] {
        let outcome = sqlx::raw_sql(statement).execute(&db.writer).await;
        assert!(
            outcome.is_err(),
            "factory_writer must not be able to run: {statement}"
        );
    }

    db.drop_database().await;
}
