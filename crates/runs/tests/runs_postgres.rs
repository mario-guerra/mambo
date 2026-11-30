//! Disposable-PostgreSQL conformance for the SALSA-3-17 runs index: the
//! full queue decision table against real rows, deterministic ordering with
//! the request-id tie-break, aggregate windows, latest-record selection by
//! `max(seq)`, the unreadable-envelope row, batched approval corroboration,
//! and both `intake_records` schema generations (with and without
//! `declared_ticket_path`).
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06,
//! `crates/model-gateway/tests/ledger_postgres.rs` precedent) every test
//! provisions its own scratch database from `SALSA_TEST_ADMIN_DATABASE_URL`,
//! applies the evidence/intake/approvals migrations via
//! `SALSA_TEST_MIGRATE_DATABASE_URL`, exercises the store through
//! `SALSA_TEST_WRITER_DATABASE_URL`, then drops the database and asserts
//! zero residue. No test here ever touches a database named `factory`.

use std::future::Future;
use std::panic;
use std::pin::Pin;

use evidence::EvidenceStore;
use runs::{Queue, RunsFilter, RunsStore, SubStatus, UNKNOWN};
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable scratch-database harness (SALSA_TEST_*_DATABASE_URL
// convention, after crates/model-gateway/tests/ledger_postgres.rs).
// ---------------------------------------------------------------------

/// The dev stack's `factory` database is production state, never a test
/// fixture (E3-06). Fail closed before any connection or DDL. The error
/// carries only the offending name and its source — never a URL or
/// credentials.
fn ensure_not_factory(database: &str, source: &str) -> Result<(), String> {
    if database.eq_ignore_ascii_case("factory") {
        Err(format!(
            "refusing to touch the `factory` database (named by {source}): \
             DB-backed tests must target a disposable scratch database"
        ))
    } else {
        Ok(())
    }
}

/// Unique, bounded (≤ 63 bytes), `[a-z0-9_]`-safe scratch identifier.
fn scratch_database_name() -> String {
    format!(
        "salsa_runs_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

/// Retargets a PostgreSQL URL at `database`, rejecting any `factory`
/// target (both the URL's own database name and the retarget name) before
/// any connection. Diagnostics never include the URL.
fn retarget(url: &str, source: &str, database: &str) -> Result<String, String> {
    ensure_not_factory(database, "the harness retarget name")?;
    let (prefix, tail) = url
        .rsplit_once('/')
        .ok_or_else(|| format!("{source} must hold a PostgreSQL URL with a database path"))?;
    let (dbname, query) = match tail.split_once('?') {
        Some((dbname, query)) => (dbname, Some(query)),
        None => (tail, None),
    };
    ensure_not_factory(dbname, source)?;
    Ok(match query {
        Some(query) => format!("{prefix}/{database}?{query}"),
        None => format!("{prefix}/{database}"),
    })
}

/// Reads `environment` (fail closed when absent) and retargets it at
/// `database` through the factory guard.
fn guarded_url(environment: &str, database: &str) -> String {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    match retarget(&url, environment, database) {
        Ok(url) => url,
        Err(message) => panic!("{message}"),
    }
}

/// Scratch-database handles passed to each test body: the migrate-role
/// pool (seeding, DDL, timestamp control) and the writer-role pool the
/// store under test runs on.
struct ScratchDb {
    migrate: PgPool,
    writer: PgPool,
}

type TestBody = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Full disposable lifecycle: provision → migrate → test → cleanup →
/// residue-check. Migration and the test body run inside a spawned task so
/// any panic is captured and cleanup still runs; the captured outcome is
/// returned after the drop and the zero-residue assertion succeed.
async fn try_in_scratch_database(
    test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static,
) -> Result<(), tokio::task::JoinError> {
    let database = scratch_database_name();
    let mut admin =
        PgConnection::connect(&guarded_url("SALSA_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    let migrate_url = guarded_url("SALSA_TEST_MIGRATE_DATABASE_URL", &database);
    let writer_url = guarded_url("SALSA_TEST_WRITER_DATABASE_URL", &database);

    let outcome = tokio::spawn(async move {
        let migrate = PgPool::connect(&migrate_url).await.expect("migrate pool");
        for sql in [
            include_str!("../../evidence/migrations/0001_evidence_store.sql"),
            include_str!("../../intake/migrations/0001_intake_records.sql"),
            include_str!("../../approvals/migrations/0001_approvals.sql"),
        ] {
            sqlx::raw_sql(sql)
                .execute(&migrate)
                .await
                .expect("migrate: apply migration to the scratch database");
        }
        let writer = PgPool::connect(&writer_url).await.expect("writer pool");
        test(ScratchDb { migrate, writer }).await;
    })
    .await;

    // WITH (FORCE) terminates any pooled connection the body left behind.
    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&mut admin)
        .await
        .unwrap_or_else(|error| panic!("cleanup: drop scratch database {database}: {error}"));
    let residue: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
            .bind(&database)
            .fetch_one(&mut admin)
            .await
            .expect("residue-check: query pg_database");
    assert_eq!(
        residue, 0,
        "residue-check: scratch database {database} still exists after teardown"
    );
    outcome
}

/// Runs `test` through the disposable lifecycle and re-raises its original
/// failure (if any) after cleanup and the residue check pass.
async fn in_scratch_database(test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static) {
    if let Err(error) = try_in_scratch_database(test).await {
        match error.try_into_panic() {
            Ok(payload) => panic::resume_unwind(payload),
            Err(error) => panic!("test: runs test task failed: {error}"),
        }
    }
}

// ---------------------------------------------------------------------
// Fixture builders and seeding helpers.
// ---------------------------------------------------------------------

/// Fixed epoch base (2025-12-29T07:20:00Z) for deterministic activity
/// windows; per-record offsets are whole seconds.
const EPOCH_BASE: f64 = 1_766_992_800.0;

fn v0_envelope(request_id: &str, status: &str, outcome_extra: serde_json::Value) -> Vec<u8> {
    let mut outcome = json!({ "status": status });
    merge(&mut outcome, &outcome_extra);
    serde_json::to_vec(&json!({
        "schema_version": "evidence-envelope.v0",
        "request_id": request_id,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T1", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": outcome,
    }))
    .expect("serializable fixture")
}

fn versioned_envelope(
    schema_version: &str,
    request_id: &str,
    request_type: &str,
    risk_tier: &str,
    status: &str,
    outcome_extra: serde_json::Value,
    top_level_extra: serde_json::Value,
) -> Vec<u8> {
    let mut outcome = json!({ "status": status });
    merge(&mut outcome, &outcome_extra);
    let mut envelope = json!({
        "schema_version": schema_version,
        "request_id": request_id,
        "request_type": request_type,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": risk_tier, "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": outcome,
    });
    merge(&mut envelope, &top_level_extra);
    serde_json::to_vec(&envelope).expect("serializable fixture")
}

fn merge(target: &mut serde_json::Value, extra: &serde_json::Value) {
    if let Some(object) = extra.as_object() {
        for (key, value) in object {
            target[key] = value.clone();
        }
    }
}

/// Appends an envelope through the production store and pins its
/// `inserted_at` to `EPOCH_BASE + offset_seconds` for deterministic
/// ordering assertions (test-only write through the table owner).
async fn seed_evidence(db: &ScratchDb, envelope: &[u8], offset_seconds: f64) -> i64 {
    let (seq, _hash) = EvidenceStore::new(db.writer.clone())
        .append(envelope)
        .await
        .expect("seed: append evidence envelope");
    sqlx::query("UPDATE evidence_records SET inserted_at = to_timestamp($1) WHERE seq = $2")
        .bind(EPOCH_BASE + offset_seconds)
        .bind(seq)
        .execute(&db.migrate)
        .await
        .expect("seed: pin inserted_at");
    seq
}

/// Inserts a stored record whose envelope bytes are not valid JSON — the
/// unreadable fixture the production store can no longer produce (seed-era
/// corruption). Direct SQL through the table owner; chain columns carry
/// well-formed placeholder hashes.
async fn seed_unreadable(db: &ScratchDb, seq: i64, request_id: &str, offset_seconds: f64) {
    sqlx::query(
        "INSERT INTO evidence_records (seq, request_id, prev_record_hash, record_hash, envelope, inserted_at) \
         VALUES ($1, $2::uuid, repeat('a', 64), repeat('b', 64), $3, to_timestamp($4))",
    )
    .bind(seq)
    .bind(request_id)
    .bind(b"not json".as_slice())
    .bind(EPOCH_BASE + offset_seconds)
    .execute(&db.migrate)
    .await
    .expect("seed: insert unreadable evidence record");
}

async fn seed_intake(db: &ScratchDb, request_id: &str, risk_tier: &str, offset_seconds: f64) {
    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, submitted_at, \
         risk_tier, target_refs, policy_rule, policy_decision, disposition, admitted_at) \
         VALUES ($1::uuid, $2, 'operator/mario', to_timestamp($3), $4, '[]'::jsonb, \
         'risk-tiers.v0', 'auto-proceed', 'admitted', to_timestamp($3))",
    )
    .bind(request_id)
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind(EPOCH_BASE + offset_seconds)
    .bind(risk_tier)
    .execute(&db.migrate)
    .await
    .expect("seed: insert intake record");
}

async fn seed_approval(db: &ScratchDb, request_id: &str, gate: &str, state: &str) {
    sqlx::query(
        "INSERT INTO approvals (approval_id, request_id, gate, approved_digest, approver, state, \
         consumer_key, state_changed_by) \
         VALUES ($1::uuid, $2::uuid, $3, $4, 'operator/mario', $5, \
         CASE WHEN $5 = 'reserved' THEN NULL ELSE 'consumer' END, \
         CASE WHEN $5 = 'reserved' THEN NULL ELSE 'operator/mario' END)",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(request_id)
    .bind(gate)
    .bind(format!("sha256:{}", "d".repeat(64)))
    .bind(state)
    .execute(&db.migrate)
    .await
    .expect("seed: insert approvals row");
}

// ---------------------------------------------------------------------
// Harness regression coverage — no database required, never ignored.
// ---------------------------------------------------------------------

#[test]
fn factory_database_is_rejected_before_any_connection_or_ddl() {
    // The retarget name is guarded…
    assert!(ensure_not_factory("factory", "a test").is_err());
    assert!(ensure_not_factory("FACTORY", "a test").is_err());
    assert!(ensure_not_factory("salsa_runs_1_a", "a test").is_ok());
    // …and so is the configured URL's own database name, pre-connection.
    let url = "postgres://user:secret@localhost:5432/factory";
    let error = retarget(url, "SALSA_TEST_ADMIN_DATABASE_URL", "postgres").unwrap_err();
    assert!(error.contains("factory"), "{error}");
    assert!(!error.contains("secret"), "credentials leaked: {error}");
    // Retargeting at `factory` is rejected even from a safe URL.
    let safe = "postgres://user:secret@localhost:5432/postgres";
    assert!(retarget(safe, "a test", "factory").is_err());
    // A safe URL retargets cleanly, preserving any query string.
    assert_eq!(
        retarget(safe, "a test", "salsa_runs_1_a").expect("retargets"),
        "postgres://user:secret@localhost:5432/salsa_runs_1_a"
    );
    assert_eq!(
        retarget(
            "postgres://user:secret@localhost:5432/postgres?sslmode=disable",
            "a test",
            "salsa_runs_1_a"
        )
        .expect("retargets"),
        "postgres://user:secret@localhost:5432/salsa_runs_1_a?sslmode=disable"
    );
}

#[test]
fn scratch_database_names_are_safe_bounded_and_unique() {
    let first = scratch_database_name();
    let second = scratch_database_name();
    assert_ne!(first, second);
    for name in [&first, &second] {
        assert!(name.starts_with("salsa_runs_"), "{name}");
        assert!(name.len() <= 63, "identifier too long: {name}");
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            "unsafe identifier: {name}"
        );
        assert!(ensure_not_factory(name, "generated").is_ok());
    }
}

// ---------------------------------------------------------------------
// Gated suites — disposable PostgreSQL required.
// ---------------------------------------------------------------------

// Request ids (UUIDv7 shape; ascending text order matches byte order).
const RUN_A: &str = "019b0000-0000-7000-8000-00000000000a"; // intake-only
const RUN_B: &str = "019b0000-0000-7000-8000-00000000000b"; // escalated gate
const RUN_C: &str = "019b0000-0000-7000-8000-00000000000c"; // accepted grant
const RUN_D: &str = "019b0000-0000-7000-8000-00000000000d"; // unreadable
const RUN_E: &str = "019b0000-0000-7000-8000-00000000000e"; // dispatched
const RUN_F: &str = "019b0000-0000-7000-8000-00000000000f"; // completed
const RUN_G: &str = "019b0000-0000-7000-8000-000000000010"; // abandoned

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn runs_index_classifies_orders_and_filters() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // A: admitted at intake (offset 50), no evidence yet (E3).
            seed_intake(&db, RUN_A, "T0", 50.0).await;
            // B: pending (10) superseded by escalated-with-gate (20); the
            // max(seq) record decides, min/max bound the window.
            seed_evidence(&db, &v0_envelope(RUN_B, "pending", json!({})), 10.0).await;
            seed_evidence(
                &db,
                &v0_envelope(
                    RUN_B,
                    "escalated",
                    json!({ "escalation": { "gate": "plan-approval", "iterations": 3, "defects": [] } }),
                ),
                20.0,
            )
            .await;
            // C: accepted v1 grant (30) with an intake row (T1) the envelope
            // tier (T2) outranks, plus a consumed approvals-ledger row.
            seed_intake(&db, RUN_C, "T1", 29.0).await;
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v1",
                    RUN_C,
                    "plan",
                    "T2",
                    "accepted",
                    json!({ "acceptance_basis": ["human-verdict"] }),
                    json!({ "approvals": [{
                        "gate": "plan-approval",
                        "approver": "operator/mario",
                        "approved_digest": format!("sha256:{}", "d".repeat(64)),
                        "granted_at": "2025-12-29T07:20:30Z",
                    }] }),
                ),
                30.0,
            )
            .await;
            seed_approval(&db, RUN_C, "plan-approval", "consumed").await;
            // D: unreadable stored bytes (40) with an intake fallback (T3) —
            // never panics, never disappears, never fails the listing.
            seed_intake(&db, RUN_D, "T3", 39.0).await;
            seed_unreadable(&db, 999_001, RUN_D, 40.0).await;
            // E: v2 pending with a consumption narration (20 — ties with B;
            // the request-id tie-break orders B before E).
            seed_approval(&db, RUN_E, "plan-approval", "consumed").await;
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    RUN_E,
                    "plan",
                    "T2",
                    "pending",
                    json!({}),
                    json!({ "consumptions": [{
                        "approval_id": Uuid::now_v7().to_string(),
                        "gate": "plan-approval",
                        "approved_digest": format!("sha256:{}", "d".repeat(64)),
                        "consumer_key": format!("{RUN_E}/code/1"),
                        "consumed_at": "2025-12-29T07:20:20Z",
                    }] }),
                ),
                20.0,
            )
            .await;
            // F: accepted execute terminal (45).
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    RUN_F,
                    "execute",
                    "T2",
                    "accepted",
                    json!({ "acceptance_basis": ["ci-green"] }),
                    json!({}),
                ),
                45.0,
            )
            .await;
            // G: abandoned kill record (5 — oldest activity, listed last).
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    RUN_G,
                    "plan",
                    "T1",
                    "abandoned",
                    json!({}),
                    json!({}),
                ),
                5.0,
            )
            .await;

            let store = RunsStore::new(db.writer.clone());
            let listing = store.list(&RunsFilter::default()).await.expect("lists");

            // Deterministic order: last activity desc, request id asc on the
            // B/E tie.
            let order: Vec<&str> = listing
                .iter()
                .map(|summary| summary.request_id.as_str())
                .collect();
            assert_eq!(order, vec![RUN_A, RUN_F, RUN_D, RUN_C, RUN_B, RUN_E, RUN_G]);

            let by_id = |id: &str| {
                listing
                    .iter()
                    .find(|summary| summary.request_id == id)
                    .unwrap_or_else(|| panic!("run {id} missing from the listing"))
            };

            let a = by_id(RUN_A);
            assert_eq!(a.queue, Queue::InFlight);
            assert_eq!(a.sub_status, SubStatus::Planning);
            assert_eq!(a.workflow_type, UNKNOWN);
            assert_eq!(a.risk_tier, "T0");
            assert_eq!(a.ticket_path, UNKNOWN);
            assert_eq!(a.evidence_record_count, 0);
            assert_eq!(a.first_activity_at, a.last_activity_at);

            let b = by_id(RUN_B);
            assert_eq!(b.queue, Queue::Escalated);
            assert_eq!(
                b.sub_status,
                SubStatus::EscalationGate("plan-approval".to_owned())
            );
            assert_eq!(b.workflow_type, "plan");
            assert_eq!(b.risk_tier, "T1");
            assert_eq!(b.evidence_record_count, 2);
            assert_eq!(
                (b.last_activity_at - b.first_activity_at).num_seconds(),
                10,
                "window must span min..max inserted_at"
            );

            let c = by_id(RUN_C);
            assert_eq!(c.queue, Queue::InFlight);
            assert_eq!(c.sub_status, SubStatus::Ratified);
            assert_eq!(c.workflow_type, "plan");
            assert_eq!(c.risk_tier, "T2", "envelope tier outranks intake tier");

            let d = by_id(RUN_D);
            assert_eq!(d.queue, Queue::Escalated);
            assert_eq!(d.sub_status, SubStatus::Unreadable);
            assert_eq!(d.workflow_type, UNKNOWN);
            assert_eq!(d.risk_tier, "T3", "intake tier backs an unreadable envelope");
            assert_eq!(d.evidence_record_count, 1);

            let e = by_id(RUN_E);
            assert_eq!(e.queue, Queue::InFlight);
            assert_eq!(e.sub_status, SubStatus::ExecutionDispatched);

            let f = by_id(RUN_F);
            assert_eq!(f.queue, Queue::Terminal);
            assert_eq!(f.sub_status, SubStatus::Completed);
            assert_eq!(f.workflow_type, "execute");

            let g = by_id(RUN_G);
            assert_eq!(g.queue, Queue::Terminal);
            assert_eq!(g.sub_status, SubStatus::Abandoned);

            // Every run lands in exactly one queue: the four filtered
            // listings partition the full listing.
            let mut filtered_total = 0;
            for queue in [
                Queue::InFlight,
                Queue::AwaitingRatification,
                Queue::Escalated,
                Queue::Terminal,
            ] {
                let filtered = store
                    .list(&RunsFilter { queue: Some(queue) })
                    .await
                    .expect("filtered listing");
                assert!(
                    filtered.iter().all(|summary| summary.queue == queue),
                    "filter must only return {queue} runs"
                );
                filtered_total += filtered.len();
            }
            assert_eq!(filtered_total, listing.len());

            // Filtered order is the full order restricted to the queue.
            let escalated = store
                .list(&RunsFilter {
                    queue: Some(Queue::Escalated),
                })
                .await
                .expect("escalated listing");
            let escalated_ids: Vec<&str> = escalated
                .iter()
                .map(|summary| summary.request_id.as_str())
                .collect();
            assert_eq!(escalated_ids, vec![RUN_D, RUN_B]);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn ticket_path_follows_the_connected_schema_generation() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_intake(&db, RUN_A, "T1", 10.0).await;
            seed_intake(&db, RUN_B, "T1", 11.0).await;
            seed_evidence(&db, &v0_envelope(RUN_C, "pending", json!({})), 12.0).await;

            let store = RunsStore::new(db.writer.clone());

            // Current generation: no declared_ticket_path column anywhere.
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            assert_eq!(listing.len(), 3);
            assert!(
                listing.iter().all(|summary| summary.ticket_path == UNKNOWN),
                "absent column ⇒ every ticket_path is unknown"
            );

            // Future generation: a later ticket's migration adds the column
            // (simulated here in the scratch database only).
            sqlx::raw_sql("ALTER TABLE intake_records ADD COLUMN declared_ticket_path TEXT")
                .execute(&db.migrate)
                .await
                .expect("simulate the future schema generation");
            sqlx::query(
                "UPDATE intake_records SET declared_ticket_path = $1 WHERE request_id = $2::uuid",
            )
            .bind("docs/tickets/phase-3/SALSA-3-17-runs-index.md")
            .bind(RUN_A)
            .execute(&db.migrate)
            .await
            .expect("declare a ticket path");
            sqlx::query(
                "UPDATE intake_records SET declared_ticket_path = '' WHERE request_id = $1::uuid",
            )
            .bind(RUN_B)
            .execute(&db.migrate)
            .await
            .expect("declare an empty ticket path");

            // The same store instance sees the new column on its next call:
            // the capability check runs per list(), never cached.
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            let path_of = |id: &str| {
                listing
                    .iter()
                    .find(|summary| summary.request_id == id)
                    .unwrap_or_else(|| panic!("run {id} missing"))
                    .ticket_path
                    .clone()
            };
            assert_eq!(
                path_of(RUN_A),
                "docs/tickets/phase-3/SALSA-3-17-runs-index.md",
                "declared value passes through verbatim"
            );
            assert_eq!(path_of(RUN_B), UNKNOWN, "empty declared value ⇒ unknown");
            assert_eq!(path_of(RUN_C), UNKNOWN, "no intake row ⇒ unknown");
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn empty_database_lists_nothing() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let store = RunsStore::new(db.writer.clone());
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            assert!(listing.is_empty());
        })
    })
    .await;
}
