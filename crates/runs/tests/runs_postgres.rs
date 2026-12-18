//! Disposable-PostgreSQL conformance for the SALSA-3-17 runs index: the
//! full queue decision table against real rows, deterministic ordering with
//! the request-id tie-break, aggregate windows, latest-record selection by
//! `max(seq)`, the unreadable-envelope row, batched approval corroboration,
//! and both `intake_records` schema generations (with and without
//! `declared_ticket_path`).
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06,
//! `crates/model-gateway/tests/ledger_postgres.rs` precedent) every test
//! provisions its own scratch database from `MAMBO_TEST_ADMIN_DATABASE_URL`,
//! applies the evidence/intake/approvals migrations via
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, exercises the store through
//! `MAMBO_TEST_WRITER_DATABASE_URL`, then drops the database and asserts
//! zero residue. No test here ever touches a database named `factory`.

use std::future::Future;
use std::panic;
use std::pin::Pin;

use evidence::EvidenceStore;
use runs::{Queue, RunSpend, RunsFilter, RunsStore, SubStatus, TimelineEvent, UNKNOWN};
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable scratch-database harness (MAMBO_TEST_*_DATABASE_URL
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
        "mambo_runs_{}_{}",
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
    /// The guarded writer-role URL for this scratch database (used by the
    /// SALSA-3-18 topology test to route a pool through the counting relay).
    writer_url: String,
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
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    let migrate_url = guarded_url("MAMBO_TEST_MIGRATE_DATABASE_URL", &database);
    let writer_url = guarded_url("MAMBO_TEST_WRITER_DATABASE_URL", &database);

    let outcome = tokio::spawn(async move {
        let migrate = PgPool::connect(&migrate_url).await.expect("migrate pool");
        for sql in [
            include_str!("../../evidence/migrations/0001_evidence_store.sql"),
            include_str!("../../intake/migrations/0001_intake_records.sql"),
            include_str!("../../approvals/migrations/0001_approvals.sql"),
            include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
            // MAMBO-8-01 (D11): the listing's envelope read joins the
            // CAS for the disposition rationale, so the scratch schema
            // carries the artifact store like every other factory one.
            include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
        ] {
            sqlx::raw_sql(sql)
                .execute(&migrate)
                .await
                .expect("migrate: apply migration to the scratch database");
        }
        let writer = PgPool::connect(&writer_url).await.expect("writer pool");
        test(ScratchDb {
            migrate,
            writer,
            writer_url,
        })
        .await;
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

fn program_envelope(request_id: &str, status: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema_version": "program-evidence.v0",
        "request_id": request_id,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": { "status": status },
    }))
    .expect("serializable program fixture")
}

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
    assert!(ensure_not_factory("mambo_runs_1_a", "a test").is_ok());
    // …and so is the configured URL's own database name, pre-connection.
    let url = "postgres://user:secret@localhost:5432/factory";
    let error = retarget(url, "MAMBO_TEST_ADMIN_DATABASE_URL", "postgres").unwrap_err();
    assert!(error.contains("factory"), "{error}");
    assert!(!error.contains("secret"), "credentials leaked: {error}");
    // Retargeting at `factory` is rejected even from a safe URL.
    let safe = "postgres://user:secret@localhost:5432/postgres";
    assert!(retarget(safe, "a test", "factory").is_err());
    // A safe URL retargets cleanly, preserving any query string.
    assert_eq!(
        retarget(safe, "a test", "mambo_runs_1_a").expect("retargets"),
        "postgres://user:secret@localhost:5432/mambo_runs_1_a"
    );
    assert_eq!(
        retarget(
            "postgres://user:secret@localhost:5432/postgres?sslmode=disable",
            "a test",
            "mambo_runs_1_a"
        )
        .expect("retargets"),
        "postgres://user:secret@localhost:5432/mambo_runs_1_a?sslmode=disable"
    );
}

#[test]
fn scratch_database_names_are_safe_bounded_and_unique() {
    let first = scratch_database_name();
    let second = scratch_database_name();
    assert_ne!(first, second);
    for name in [&first, &second] {
        assert!(name.starts_with("mambo_runs_"), "{name}");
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn program_rework_generation_reconciles_list_and_show() {
    const PROGRAM: &str = "019b0000-0000-7000-8000-000000000099";
    in_scratch_database(|db| {
        Box::pin(async move {
            sqlx::raw_sql(include_str!(
                "../../run-state/migrations/0001_run_state.sql"
            ))
            .execute(&db.migrate)
            .await
            .expect("apply run-state migration");
            seed_evidence(&db, &program_envelope(PROGRAM, "rejected"), 10.0).await;

            let active_key = format!("{PROGRAM}--decomposition-1");
            sqlx::query(
                "INSERT INTO run_state (run_key, workflow, payload, status, step, enqueued_at, updated_at) VALUES ($1, 'program-decomposition', '{}'::jsonb, 'in_flight', 'decomposition-running', to_timestamp($2), to_timestamp($3))",
            )
            .bind(&active_key)
            .bind(EPOCH_BASE + 20.0)
            .bind(EPOCH_BASE + 30.0)
            .execute(&db.migrate)
            .await
            .expect("seed active generation");

            let store = RunsStore::new(db.writer.clone());
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            let listed = listing
                .iter()
                .find(|summary| summary.request_id == PROGRAM)
                .expect("program listed");
            assert_eq!(listed.queue, Queue::InFlight);
            assert_eq!(listed.sub_status, SubStatus::Planning);
            assert_eq!(listed.last_activity_at.timestamp(), (EPOCH_BASE + 30.0) as i64);
            assert_eq!(
                listed.program_activity.as_ref().expect("activity").label,
                "decomposition"
            );
            let shown = store.show(PROGRAM).await.expect("shows").expect("detail");
            assert_eq!(shown.summary, *listed, "list/show share one projection");

            // Durable evidence newer than the active projection closes the
            // parent again; consumers must never resurrect it from stale state.
            seed_evidence(&db, &program_envelope(PROGRAM, "rejected"), 40.0).await;
            let shown = store.show(PROGRAM).await.expect("shows").expect("detail");
            assert_eq!(shown.summary.queue, Queue::Terminal);
            assert_eq!(shown.summary.sub_status, SubStatus::Rejected);

            // A later terminal generation defeats an older active one even
            // when that stale row's updated_at is subsequently touched.
            let retry_key = format!("{PROGRAM}--decomposition-retry-1");
            sqlx::query(
                "INSERT INTO run_state (run_key, workflow, payload, status, step, enqueued_at, updated_at) VALUES ($1, 'program-decomposition', '{}'::jsonb, 'terminal', 'decomposition-planned', to_timestamp($2), to_timestamp($3))",
            )
            .bind(&retry_key)
            .bind(EPOCH_BASE + 50.0)
            .bind(EPOCH_BASE + 60.0)
            .execute(&db.migrate)
            .await
            .expect("seed terminal retry");
            sqlx::query("UPDATE run_state SET updated_at = to_timestamp($2) WHERE run_key = $1")
                .bind(&active_key)
                .bind(EPOCH_BASE + 70.0)
                .execute(&db.migrate)
                .await
                .expect("touch stale generation");
            let shown = store.show(PROGRAM).await.expect("shows").expect("detail");
            assert_eq!(shown.summary.queue, Queue::Terminal);
            assert_eq!(
                shown
                    .summary
                    .program_activity
                    .as_ref()
                    .expect("newest generation")
                    .label,
                "decomposition rework 1"
            );
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
                    .list(&RunsFilter {
                        queue: Some(queue),
                        orphans: false,
                    })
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
                    orphans: false,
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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

// ---------------------------------------------------------------------
// SALSA-3-18: per-request timeline (`show`) and spend roll-ups (`spend`).
// ---------------------------------------------------------------------

/// A valid deterministic stage object (v0 and v1/v2 compatible shape).
fn stage_json(
    stage_id: &str,
    verdict: &str,
    attempts: u64,
    started_at: &str,
    ended_at: &str,
) -> serde_json::Value {
    json!({
        "stage_id": stage_id,
        "name": "architect",
        "kind": "deterministic",
        "verdict_kind": "pass-fail",
        "verdict": verdict,
        "started_at": started_at,
        "ended_at": ended_at,
        "attempts": attempts,
    })
}

/// Inserts one model-gateway attribution row (`request_id`/`stage_id` are
/// TEXT by design — spend may precede intake or reference unknown stages).
async fn seed_attribution(
    db: &ScratchDb,
    request_id: &str,
    stage_id: &str,
    input_tokens: i64,
    cached_input_tokens: Option<i64>,
    output_tokens: i64,
    cost_usd: f64,
) {
    sqlx::query(
        "INSERT INTO model_gateway_attribution (request_id, stage_id, provider, model, \
         input_tokens, cached_input_tokens, output_tokens, cost_usd, accounting_class, \
         routing_table_version) \
         VALUES ($1, $2, 'test-provider', 'test-model', $3, $4, $5, $6, 'gateway-metered', 'v0')",
    )
    .bind(request_id)
    .bind(stage_id)
    .bind(input_tokens)
    .bind(cached_input_tokens)
    .bind(output_tokens)
    .bind(cost_usd)
    .execute(&db.migrate)
    .await
    .expect("seed: insert attribution row");
}

/// Inserts an approvals row with a pinned `granted_at` for byte-stable
/// timeline assertions.
async fn seed_approval_pinned(
    db: &ScratchDb,
    approval_id: &str,
    request_id: &str,
    gate: &str,
    state: &str,
    granted_at_offset: f64,
) {
    sqlx::query(
        "INSERT INTO approvals (approval_id, request_id, gate, approved_digest, approver, state, \
         consumer_key, state_changed_by, granted_at) \
         VALUES ($1::uuid, $2::uuid, $3, $4, 'operator/mario', $5, \
         CASE WHEN $5 = 'reserved' THEN NULL ELSE 'consumer' END, \
         CASE WHEN $5 = 'reserved' THEN NULL ELSE 'operator/mario' END, to_timestamp($6))",
    )
    .bind(approval_id)
    .bind(request_id)
    .bind(gate)
    .bind(format!("sha256:{}", "d".repeat(64)))
    .bind(state)
    .bind(EPOCH_BASE + granted_at_offset)
    .execute(&db.migrate)
    .await
    .expect("seed: insert pinned approvals row");
}

const STAGE_A: &str = "019b0000-0000-7000-8000-0000000000a1";
const STAGE_B: &str = "019b0000-0000-7000-8000-0000000000a2";
const APPROVAL_1: &str = "019b0000-0000-7000-8000-0000000000f1";

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn show_builds_the_timeline_merges_stages_and_attaches_spend() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // Record 1 (v0): stages A and B. Record 2 (v2): stage A
            // replaced (new verdict/attempts/timestamps), one consumption,
            // an escalation with an inline disposition. Record 3: seed-era
            // corruption (not JSON). Plus intake, one approval, and
            // attribution for stage A and for an orphan stage id.
            let record1 = versioned_envelope(
                "evidence-envelope.v0",
                RUN_A,
                "plan",
                "T1",
                "pending",
                json!({}),
                json!({ "stages": [
                    stage_json(STAGE_A, "pass", 1, "2025-12-29T08:00:00Z", "2025-12-29T08:05:00Z"),
                    stage_json(STAGE_B, "pass", 1, "2025-12-29T08:10:00Z", "2025-12-29T08:15:00Z"),
                ] }),
            );
            // v0 carries no request_type; strip it by rebuilding.
            let mut record1_value: serde_json::Value =
                serde_json::from_slice(&record1).expect("fixture json");
            record1_value
                .as_object_mut()
                .expect("object")
                .remove("request_type");
            let record1 = serde_json::to_vec(&record1_value).expect("fixture bytes");
            seed_evidence(&db, &record1, 10.0).await;

            let record2 = versioned_envelope(
                "evidence-envelope.v2",
                RUN_A,
                "plan",
                "T1",
                "escalated",
                json!({ "escalation": {
                    "gate": "plan-approval",
                    "iterations": 2,
                    "defects": ["architect and critique disagree"],
                    "disposition": {
                        "text": "proceed with the architect variant",
                        "author": "operator/mario",
                        "ruling": "approve",
                        "defect_digests": [format!("sha256:{}", "b".repeat(64))],
                    },
                } }),
                json!({
                    "stages": [
                        stage_json(STAGE_A, "fail", 2, "2025-12-29T09:00:00Z", "2025-12-29T09:05:00Z"),
                    ],
                    "consumptions": [{
                        "approval_id": APPROVAL_1,
                        "gate": "plan-approval",
                        "approved_digest": format!("sha256:{}", "a".repeat(64)),
                        "consumer_key": "builder",
                        "consumed_at": "2025-12-29T09:10:00Z",
                    }],
                }),
            );
            seed_evidence(&db, &record2, 20.0).await;
            seed_unreadable(&db, 1_000, RUN_A, 30.0).await;
            seed_intake(&db, RUN_A, "T1", 5.0).await;
            seed_approval_pinned(&db, APPROVAL_1, RUN_A, "plan-approval", "consumed", 15.0).await;

            seed_attribution(&db, RUN_A, STAGE_A, 100, Some(10), 50, 0.50).await;
            seed_attribution(&db, RUN_A, STAGE_A, 200, None, 60, 0.25).await;
            seed_attribution(&db, RUN_A, "pre-intake-stage", 30, Some(5), 7, 0.25).await;

            let store = RunsStore::new(db.writer.clone());
            let detail = store
                .show(RUN_A)
                .await
                .expect("show succeeds")
                .expect("run exists");

            // Header byte-compatibility: identical struct to the run's own
            // `list` entry (same classification, window, count).
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            let listed = listing
                .iter()
                .find(|summary| summary.request_id == RUN_A)
                .expect("listed");
            assert_eq!(&detail.summary, listed);
            assert_eq!(detail.summary.evidence_record_count, 3);

            // Event order is the §6.4 total order over `at`:
            // unattributed (last_activity 07:20:30) → stage A (09:00 — the
            // *replaced* content) → consumption (09:10)… with stage B
            // (08:10), the approval (07:20:15), the escalation (09:05 = max
            // ended_at of the latest record's own stages), and the
            // unreadable record (09:10, rank 5 after consumption's rank 2).
            let kinds: Vec<String> = detail
                .events
                .iter()
                .map(|event| match event {
                    TimelineEvent::Stage { stage_id, .. } => format!("stage:{stage_id}"),
                    TimelineEvent::Approval { approval_id, .. } => {
                        format!("approval:{approval_id}")
                    }
                    TimelineEvent::Consumption { consumer_key, .. } => {
                        format!("consumption:{consumer_key}")
                    }
                    TimelineEvent::Escalation { gate, .. } => format!("escalation:{gate}"),
                    TimelineEvent::Disposition { author, .. } => format!("disposition:{author}"),
                    TimelineEvent::UnreadableRecord { seq, .. } => format!("unreadable:{seq}"),
                    TimelineEvent::UnattributedStageSpend { stage_id, .. } => {
                        format!("unattributed:{stage_id}")
                    }
                    TimelineEvent::Resume { basis, .. } => format!("resume:{basis}"),
                })
                .collect();
            assert_eq!(
                kinds,
                vec![
                    format!("approval:{APPROVAL_1}"),
                    "unattributed:pre-intake-stage".to_owned(),
                    format!("stage:{STAGE_B}"),
                    format!("stage:{STAGE_A}"),
                    "escalation:plan-approval".to_owned(),
                    "consumption:builder".to_owned(),
                    "unreadable:1000".to_owned(),
                ]
            );

            // Stage A carries the *latest* record's content and version
            // label, plus its SQL-aggregated spend row.
            let stage_a = detail
                .events
                .iter()
                .find_map(|event| match event {
                    TimelineEvent::Stage {
                        stage_id,
                        verdict,
                        attempts,
                        schema_version,
                        spend,
                        ..
                    } if stage_id == STAGE_A => {
                        Some((verdict.clone(), *attempts, schema_version.clone(), spend.clone()))
                    }
                    _ => None,
                })
                .expect("stage A present");
            assert_eq!(stage_a.0, "fail");
            assert_eq!(stage_a.1, 2);
            assert_eq!(stage_a.2, "evidence-envelope.v2");
            assert_eq!(
                stage_a.3,
                Some(RunSpend {
                    cost_usd: 0.75,
                    input_tokens: 300,
                    cached_input_tokens: 10,
                    output_tokens: 110,
                    invocations: 2,
                })
            );

            // Stage B retains the v0 record's content; no attribution rows
            // ⇒ spend: None (never a fabricated zero row).
            let stage_b = detail
                .events
                .iter()
                .find_map(|event| match event {
                    TimelineEvent::Stage {
                        stage_id,
                        schema_version,
                        spend,
                        ..
                    } if stage_id == STAGE_B => Some((schema_version.clone(), spend.clone())),
                    _ => None,
                })
                .expect("stage B present");
            assert_eq!(stage_b.0, "evidence-envelope.v0");
            assert_eq!(stage_b.1, None);

            // The escalation carries the inline disposition verbatim.
            let escalation = detail
                .events
                .iter()
                .find_map(|event| match event {
                    TimelineEvent::Escalation {
                        iterations,
                        defects,
                        disposition,
                        ..
                    } => Some((*iterations, defects.clone(), disposition.clone())),
                    _ => None,
                })
                .expect("escalation present");
            assert_eq!(escalation.0, 2);
            assert_eq!(escalation.1, vec!["architect and critique disagree".to_owned()]);
            let disposition = escalation.2.expect("inline disposition");
            assert_eq!(disposition.ruling, "approve");
            assert_eq!(disposition.text, "proceed with the architect variant");

            // The unreadable record degrades, never errors.
            let unreadable = detail
                .events
                .iter()
                .find_map(|event| match event {
                    TimelineEvent::UnreadableRecord { seq, detail, .. } => {
                        Some((*seq, detail.clone()))
                    }
                    _ => None,
                })
                .expect("unreadable present");
            assert_eq!(unreadable.0, 1_000);
            assert!(!unreadable.1.is_empty());

            // The request total is the Q4 `()` grouping-set row.
            assert_eq!(
                detail.spend,
                RunSpend {
                    cost_usd: 1.0,
                    input_tokens: 330,
                    cached_input_tokens: 15,
                    output_tokens: 117,
                    invocations: 3,
                }
            );

            // Not in the run universe ⇒ Ok(None), not an error.
            let missing = store
                .show("019b0000-0000-7000-8000-0000000000ff")
                .await
                .expect("show succeeds");
            assert!(missing.is_none());
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn show_renders_disposition_resolution_and_empty_attribution_total() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // A v2 disposition-resolution record (accepted + human-verdict
            // + outcome.disposition); no attribution rows at all.
            let record = versioned_envelope(
                "evidence-envelope.v2",
                RUN_C,
                "plan",
                "T2",
                "accepted",
                json!({
                    "acceptance_basis": ["human-verdict"],
                    "disposition": {
                        "artifact_digest": format!("sha256:{}", "e".repeat(64)),
                        "author": "operator/mario",
                        "resolves_evidence_seq": 1,
                        "resolves_record_hash": "f".repeat(64),
                    },
                }),
                json!({}),
            );
            seed_evidence(&db, &record, 10.0).await;

            let store = RunsStore::new(db.writer.clone());
            let detail = store
                .show(RUN_C)
                .await
                .expect("show succeeds")
                .expect("run exists");

            let disposition = detail
                .events
                .iter()
                .find_map(|event| match event {
                    TimelineEvent::Disposition {
                        at,
                        artifact_digest,
                        author,
                        resolves_evidence_seq,
                        resolves_record_hash,
                        ..
                    } => Some((
                        *at,
                        artifact_digest.clone(),
                        author.clone(),
                        *resolves_evidence_seq,
                        resolves_record_hash.clone(),
                    )),
                    _ => None,
                })
                .expect("disposition event");
            assert_eq!(disposition.0, detail.summary.last_activity_at);
            assert_eq!(disposition.1, format!("sha256:{}", "e".repeat(64)));
            assert_eq!(disposition.2, "operator/mario");
            assert_eq!(disposition.3, 1);
            assert_eq!(disposition.4, "f".repeat(64));

            // Empty attribution ⇒ the Q4 `()` grouping set still returns
            // exactly one all-zero total row.
            assert_eq!(
                detail.spend,
                RunSpend {
                    cost_usd: 0.0,
                    input_tokens: 0,
                    cached_input_tokens: 0,
                    output_tokens: 0,
                    invocations: 0,
                }
            );
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn spend_groups_by_ticket_with_capability_gate_and_reconciles() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let store = RunsStore::new(db.writer.clone());

            // Empty attribution ⇒ zero group rows, all-zero grand total.
            let report = store.spend().await.expect("spend succeeds");
            assert!(report.groups.is_empty());
            assert_eq!(report.total.invocations, 0);
            assert!((report.total.cost_usd - 0.0).abs() < f64::EPSILON);

            // Column-absent generation: every row groups under `unknown`.
            seed_attribution(&db, RUN_A, STAGE_A, 100, Some(10), 50, 1.00).await;
            seed_attribution(&db, RUN_B, STAGE_B, 20, None, 5, 0.50).await;
            let report = store.spend().await.expect("spend succeeds");
            assert_eq!(report.groups.len(), 1);
            assert_eq!(report.groups[0].ticket_path, UNKNOWN);
            assert_eq!(report.groups[0].requests.len(), 2);
            assert_eq!(report.total.invocations, 2);

            // Future generation: SALSA-3-21's migration adds the column.
            sqlx::raw_sql(include_str!(
                "../../intake/migrations/0002_declared_ticket_path.sql"
            ))
            .execute(&db.migrate)
            .await
            .expect("apply the declared_ticket_path migration");

            // RUN_A and RUN_E share a declared ticket; RUN_C declares a
            // different one; RUN_B's intake declares NULL; RUN_D declares
            // the empty string; `no intake` has attribution only.
            for (run, offset) in [(RUN_A, 5.0), (RUN_B, 6.0), (RUN_C, 7.0), (RUN_D, 8.0), (RUN_E, 9.0)] {
                seed_intake(&db, run, "T1", offset).await;
            }
            for (run, path) in [
                (RUN_A, "docs/tickets/phase-3/a.md"),
                (RUN_E, "docs/tickets/phase-3/a.md"),
                (RUN_C, "docs/tickets/phase-3/b.md"),
            ] {
                sqlx::query(
                    "UPDATE intake_records SET declared_ticket_path = $1 WHERE request_id = $2::uuid",
                )
                .bind(path)
                .bind(run)
                .execute(&db.migrate)
                .await
                .expect("declare a ticket path");
            }
            sqlx::query(
                "UPDATE intake_records SET declared_ticket_path = '' WHERE request_id = $1::uuid",
            )
            .bind(RUN_D)
            .execute(&db.migrate)
            .await
            .expect("declare an empty ticket path");

            seed_attribution(&db, RUN_E, STAGE_B, 40, Some(4), 9, 0.25).await;
            seed_attribution(&db, RUN_C, STAGE_A, 10, None, 2, 0.10).await;
            seed_attribution(&db, RUN_D, STAGE_A, 11, None, 3, 0.05).await;
            seed_attribution(&db, "no intake", "free stage", 12, Some(1), 4, 0.15).await;

            let report = store.spend().await.expect("spend succeeds");
            let shapes: Vec<(String, Vec<String>)> = report
                .groups
                .iter()
                .map(|group| {
                    (
                        group.ticket_path.clone(),
                        group
                            .requests
                            .iter()
                            .map(|request| request.request_id.clone())
                            .collect(),
                    )
                })
                .collect();
            // Groups bytewise-ascending with `unknown` last; request ids
            // bytewise-ascending within each group. NULL, empty-string, and
            // missing-intake attribution all land in `unknown` — no row is
            // ever dropped.
            assert_eq!(
                shapes,
                vec![
                    (
                        "docs/tickets/phase-3/a.md".to_owned(),
                        vec![RUN_A.to_owned(), RUN_E.to_owned()],
                    ),
                    ("docs/tickets/phase-3/b.md".to_owned(), vec![RUN_C.to_owned()]),
                    (
                        UNKNOWN.to_owned(),
                        vec![RUN_B.to_owned(), RUN_D.to_owned(), "no intake".to_owned()],
                    ),
                ]
            );
            // SQL-produced ticket totals (never re-summed in Rust).
            assert_eq!(report.groups[0].totals.invocations, 2);
            assert!((report.groups[0].totals.cost_usd - 1.25).abs() < 1e-12);
            assert_eq!(report.groups[2].totals.invocations, 3);
            assert_eq!(report.total.invocations, 6);

            // AC2-style reconciliation: a direct SQL aggregate with the
            // byte-identical expressions must equal the reported grand
            // total exactly (both values are PostgreSQL-produced).
            let row = sqlx::query(
                "SELECT coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
                 coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
                 coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
                 coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
                 count(*)::bigint AS invocations FROM model_gateway_attribution",
            )
            .fetch_one(&db.migrate)
            .await
            .expect("reconciliation query");
            use sqlx::Row as _;
            let direct_cost: f64 = row.try_get("cost_usd").expect("cost");
            let direct_invocations: i64 = row.try_get("invocations").expect("invocations");
            let direct_input: i64 = row.try_get("input_tokens").expect("input");
            assert_eq!(report.total.cost_usd.to_bits(), direct_cost.to_bits());
            assert_eq!(report.total.invocations, direct_invocations);
            assert_eq!(report.total.input_tokens, direct_input);

            // By-model breakdown: every seeded row shares one
            // (provider, model) pair, so exactly one SQL-summed row.
            assert_eq!(report.models.len(), 1);
            assert_eq!(report.models[0].provider, "test-provider");
            assert_eq!(report.models[0].model, "test-model");
            assert_eq!(report.models[0].totals.invocations, 6);
            assert!((report.models[0].totals.cost_usd - 2.05).abs() < 1e-12);

            // By-stage breakdown with no stage names anywhere: every row
            // groups under `unknown`.
            assert_eq!(report.stages.len(), 1);
            assert_eq!(report.stages[0].stage_name, UNKNOWN);
            assert_eq!(report.stages[0].totals.invocations, 6);

            // Envelope-sourced stage names (direct insert: the production
            // store validates envelopes on write; the read side must
            // tolerate any bytes). STAGE_A is named `code`, STAGE_B gets a
            // provisional envelope alias; `free stage` stays unnamed.
            let named = serde_json::to_vec(&json!({
                "stages": [
                    { "stage_id": STAGE_A, "name": "code" },
                    { "stage_id": STAGE_B, "name": "envelope-alias" },
                ],
            }))
            .expect("serializable fixture");
            sqlx::query(
                "INSERT INTO evidence_records (seq, request_id, prev_record_hash, record_hash, envelope, inserted_at) \
                 VALUES ($1, $2::uuid, repeat('a', 64), repeat('b', 64), $3, to_timestamp($4))",
            )
            .bind(1_i64)
            .bind(RUN_A)
            .bind(&named)
            .bind(EPOCH_BASE + 1.0)
            .execute(&db.migrate)
            .await
            .expect("seed: insert stage-naming evidence record");
            // An unreadable envelope must never fail `spend` — the scan
            // skips it (read-side tolerance invariant).
            seed_unreadable(&db, 2, RUN_B, 2.0).await;

            let report = store.spend().await.expect("spend tolerates unreadable envelopes");
            let stage_shapes: Vec<(String, i64)> = report
                .stages
                .iter()
                .map(|stage| (stage.stage_name.clone(), stage.totals.invocations))
                .collect();
            // STAGE_A rows (1.00 + 0.10 + 0.05) under `code`, STAGE_B rows
            // (0.50 + 0.25) under the envelope alias, `free stage` (0.15)
            // under `unknown`; cost-descending order.
            assert_eq!(
                stage_shapes,
                vec![
                    ("code".to_owned(), 3),
                    ("envelope-alias".to_owned(), 2),
                    (UNKNOWN.to_owned(), 1),
                ]
            );
            assert!((report.stages[0].totals.cost_usd - 1.15).abs() < 1e-12);
            assert!((report.stages[1].totals.cost_usd - 0.75).abs() < 1e-12);
            assert!((report.stages[2].totals.cost_usd - 0.15).abs() < 1e-12);

            // Future generation: the execution-state migration adds
            // `execution_operations`; an operations row naming STAGE_B
            // takes precedence over the envelope alias (first name wins,
            // operations source first).
            sqlx::raw_sql(include_str!(
                "../../orchestration/migrations/0001_execution_state.sql"
            ))
            .execute(&db.migrate)
            .await
            .expect("apply the execution-state migration");
            sqlx::query(
                "INSERT INTO execution_operations (request_id, stage_name, attempt, stage_id, input_digest_set) \
                 VALUES ($1::uuid, 'review', 1, $2::uuid, '[]'::jsonb)",
            )
            .bind(RUN_B)
            .bind(STAGE_B)
            .execute(&db.migrate)
            .await
            .expect("seed: insert execution operation");

            let report = store.spend().await.expect("spend succeeds");
            let stage_shapes: Vec<(String, i64)> = report
                .stages
                .iter()
                .map(|stage| (stage.stage_name.clone(), stage.totals.invocations))
                .collect();
            assert_eq!(
                stage_shapes,
                vec![
                    ("code".to_owned(), 3),
                    ("review".to_owned(), 2),
                    (UNKNOWN.to_owned(), 1),
                ]
            );
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-5-04: live-progress reads (stage facts + operation rows).
// ---------------------------------------------------------------------

/// A stage object with an explicit pipeline name (the shared `stage_json`
/// fixture hardcodes `architect`).
fn named_stage(
    name: &str,
    stage_id: &str,
    verdict: &str,
    attempts: u64,
    started_at: &str,
    ended_at: &str,
) -> serde_json::Value {
    let verdict_kind = match verdict {
        "go" | "hold" => "go-hold",
        "report" => "report-only",
        _ => "pass-fail",
    };
    json!({
        "stage_id": stage_id,
        "name": name,
        "kind": "deterministic",
        "verdict_kind": verdict_kind,
        "verdict": verdict,
        "started_at": started_at,
        "ended_at": ended_at,
        "attempts": attempts,
    })
}

/// MAMBO-8-01 (D11): the listing's one batched envelope read also brings
/// back the head of the disposition rationale, so an index row can say
/// *why* a run was ruled on without a read of its own. Proven here on a
/// real database: a disposition whose document is stored returns the
/// rationale text; a disposition whose document is absent returns empty
/// (the preview then says `—`); and an envelope that is not even UTF-8
/// cannot fault the query for everyone else.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn the_listing_joins_the_disposition_rationale_for_the_floor() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let stored_digest = format!("sha256:{}", "e".repeat(64));
            let rationale = "# Disposition: MAMBO-3-46 round-11 execution take 1 — REJECT (re-arm)\n\n\
                 - Gate: review (attempt 3 of 3 exhausted)\n\
                 - Decision: reject\n\
                 - Approver: operator/mario-guerra\n";
            sqlx::query(
                "INSERT INTO artifacts (digest, content, size_bytes, media_type, provenance) \
                 VALUES ($1, $2, $3, 'text/markdown', 'factory')",
            )
            .bind(&stored_digest)
            .bind(rationale.as_bytes())
            .bind(i64::try_from(rationale.len()).expect("fixture fits"))
            .execute(&db.migrate)
            .await
            .expect("seed: store the rationale document");

            // RUN_A: disposition whose document is in the store.
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    RUN_A,
                    "plan",
                    "T2",
                    "rejected",
                    json!({
                        "disposition": {
                            "artifact_digest": stored_digest,
                            "author": "operator/mario-guerra",
                            "resolves_evidence_seq": 1,
                            "resolves_record_hash": "f".repeat(64),
                        },
                    }),
                    json!({}),
                ),
                1.0,
            )
            .await;
            // RUN_B: disposition whose document is not stored.
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    RUN_B,
                    "plan",
                    "T2",
                    "accepted",
                    json!({
                        "acceptance_basis": ["human-verdict"],
                        "disposition": {
                            "artifact_digest": format!("sha256:{}", "a".repeat(64)),
                            "author": "operator/mario-guerra",
                            "resolves_evidence_seq": 1,
                            "resolves_record_hash": "f".repeat(64),
                        },
                    }),
                    json!({}),
                ),
                2.0,
            )
            .await;
            // RUN_C: bytes no reader can decode — the join must not care.
            seed_unreadable(&db, 9_001, RUN_C, 3.0).await;

            let store = RunsStore::new(db.writer.clone());
            let ids = vec![RUN_A.to_owned(), RUN_B.to_owned(), RUN_C.to_owned()];
            let facts = store
                .latest_envelope_facts(&ids)
                .await
                .expect("one batched envelope read");

            let ruled = facts
                .get(RUN_A)
                .and_then(|facts| facts.outcome.disposition.as_ref())
                .expect("RUN_A records a disposition");
            assert_eq!(ruled.author, "operator/mario-guerra");
            assert!(
                ruled.rationale.starts_with("# Disposition: MAMBO-3-46"),
                "the rationale rides along: {:?}",
                ruled.rationale
            );
            assert!(ruled.rationale.contains("- Gate: review"));

            let unstored = facts
                .get(RUN_B)
                .and_then(|facts| facts.outcome.disposition.as_ref())
                .expect("RUN_B records a disposition");
            assert!(
                unstored.rationale.is_empty(),
                "no document, no prose — the preview says a dash"
            );

            let unreadable = facts.get(RUN_C).expect("RUN_C still has an entry");
            assert!(unreadable.outcome.disposition.is_none());
            assert!(unreadable.outcome.status.is_empty());
        })
    })
    .await;
}

/// MAMBO-5-04: `stage_facts` decodes the newest stored envelope per run
/// (one batched query); `stage_operations` is an empty map before the
/// execution-state migration (capability probe, never an error) and
/// afterwards returns typed rows in dispatch order — including the open
/// `dispatched` row that marks a stage in progress before its first
/// evidence lands.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn stage_facts_and_stage_operations_feed_live_progress() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let store = RunsStore::new(db.writer.clone());

            // Two envelopes for RUN_A: facts must come from the newest only.
            let older = versioned_envelope(
                "evidence-envelope.v2",
                RUN_A,
                "execute",
                "T2",
                "pending",
                json!({}),
                json!({ "stages": [
                    named_stage(
                        "code", STAGE_A, "report", 1,
                        "2025-12-29T08:00:00Z", "2025-12-29T08:05:00Z",
                    ),
                ] }),
            );
            seed_evidence(&db, &older, 1.0).await;
            let newer = versioned_envelope(
                "evidence-envelope.v2",
                RUN_A,
                "execute",
                "T2",
                "pending",
                json!({}),
                json!({ "stages": [
                    named_stage(
                        "code", STAGE_A, "report", 1,
                        "2025-12-29T08:00:00Z", "2025-12-29T08:05:00Z",
                    ),
                    named_stage(
                        "review", STAGE_B, "hold", 2,
                        "2025-12-29T08:10:00Z", "2025-12-29T08:15:00Z",
                    ),
                ] }),
            );
            seed_evidence(&db, &newer, 2.0).await;

            let ids = vec![RUN_A.to_owned(), RUN_B.to_owned()];
            let facts = store.stage_facts(&ids).await.expect("stage facts");
            let run_a = facts.get(RUN_A).expect("facts for RUN_A");
            assert_eq!(run_a.len(), 2, "newest envelope only: {run_a:?}");
            assert_eq!(run_a[0].name, "code");
            assert_eq!(run_a[0].verdict, "report");
            assert_eq!(run_a[0].attempts, 1);
            assert_eq!(run_a[1].name, "review");
            assert_eq!(run_a[1].verdict, "hold");
            assert_eq!(run_a[1].attempts, 2);
            assert!(!facts.contains_key(RUN_B), "no evidence, no entry");

            // Before the execution-state migration: capability probe says
            // no, the result is an empty map, never an error.
            let probe = store.stage_operations(&ids).await.expect("ops probe");
            assert!(probe.is_empty(), "schema predates execution plane");

            sqlx::raw_sql(include_str!(
                "../../orchestration/migrations/0001_execution_state.sql"
            ))
            .execute(&db.migrate)
            .await
            .expect("apply the execution-state migration");
            // A completed review attempt (held) and an open dispatched
            // second attempt — the in-progress marker.
            sqlx::query(
                "INSERT INTO execution_operations \
                 (request_id, stage_name, attempt, stage_id, state, input_digest_set, \
                  stage_verdict, completion_disposition, created_at, completed_at) \
                 VALUES ($1::uuid, 'review', 1, $2::uuid, 'completed', '[]'::jsonb, \
                         'hold', 'completed', to_timestamp($3), to_timestamp($4))",
            )
            .bind(RUN_A)
            .bind(STAGE_A)
            .bind(EPOCH_BASE + 10.0)
            .bind(EPOCH_BASE + 20.0)
            .execute(&db.migrate)
            .await
            .expect("seed: completed operation row");
            sqlx::query(
                "INSERT INTO execution_operations \
                 (request_id, stage_name, attempt, stage_id, input_digest_set, created_at) \
                 VALUES ($1::uuid, 'review', 2, $2::uuid, '[]'::jsonb, to_timestamp($3))",
            )
            .bind(RUN_A)
            .bind(STAGE_B)
            .bind(EPOCH_BASE + 30.0)
            .execute(&db.migrate)
            .await
            .expect("seed: dispatched operation row");

            let ops = store
                .stage_operations(&ids)
                .await
                .expect("stage operations");
            let run_a = ops.get(RUN_A).expect("operations for RUN_A");
            assert_eq!(run_a.len(), 2, "dispatch order: {run_a:?}");
            assert_eq!(run_a[0].stage_name, "review");
            assert_eq!(run_a[0].attempt, 1);
            assert!(run_a[0].completed);
            assert_eq!(run_a[0].stage_verdict.as_deref(), Some("hold"));
            assert_eq!(run_a[0].dispatched_at.timestamp(), 1_766_992_810);
            assert_eq!(
                run_a[0].completed_at.map(|at| at.timestamp()),
                Some(1_766_992_820)
            );
            assert_eq!(run_a[1].attempt, 2);
            assert!(!run_a[1].completed, "dispatched row is open");
            assert_eq!(run_a[1].stage_verdict, None);
            assert_eq!(run_a[1].completed_at, None);
            assert_eq!(run_a[1].dispatched_at.timestamp(), 1_766_992_830);
            assert!(!ops.contains_key(RUN_B), "no rows, no entry");
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// SALSA-3-18: query-topology proof — a counting TCP relay (std-only)
// between the pool and the scratch server, with an N+1 negative control.
// ---------------------------------------------------------------------

/// Incremental PostgreSQL frontend-frame parser: skips untyped startup
/// frames (SSLRequest 80877103 / GSSENCRequest 80877104 leave the parser in
/// startup state; the StartupMessage completes it), then counts every
/// tagged `B` (Bind — one extended-protocol execution, counted even when
/// the prepared statement is cached) and `Q` (simple query) frame.
/// Insensitive to read-boundary placement.
struct FrameCounter {
    buffer: Vec<u8>,
    startup_done: bool,
    executions: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl FrameCounter {
    fn feed(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
        loop {
            if self.startup_done {
                if self.buffer.len() < 5 {
                    return;
                }
                let tag = self.buffer[0];
                let length =
                    u32::from_be_bytes(self.buffer[1..5].try_into().expect("four length bytes"))
                        as usize;
                if self.buffer.len() < 1 + length {
                    return;
                }
                if tag == b'B' || tag == b'Q' {
                    self.executions
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                }
                self.buffer.drain(..1 + length);
            } else {
                if self.buffer.len() < 8 {
                    return;
                }
                let length =
                    u32::from_be_bytes(self.buffer[0..4].try_into().expect("four length bytes"))
                        as usize;
                if self.buffer.len() < length {
                    return;
                }
                let code = u32::from_be_bytes(self.buffer[4..8].try_into().expect("code bytes"));
                // SSLRequest/GSSENCRequest precede the real StartupMessage.
                if code != 80_877_103 && code != 80_877_104 {
                    self.startup_done = true;
                }
                self.buffer.drain(..length);
            }
        }
    }
}

/// Starts the relay on 127.0.0.1:0 forwarding to `upstream`; returns its
/// bound address. Frontend bytes are counted then forwarded verbatim;
/// backend bytes are copied verbatim. Threads exit on EOF/error.
fn start_counting_relay(
    upstream: String,
    executions: std::sync::Arc<std::sync::atomic::AtomicUsize>,
) -> std::net::SocketAddr {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("relay bind");
    let address = listener.local_addr().expect("relay address");
    std::thread::spawn(move || {
        for client in listener.incoming() {
            let Ok(client) = client else { break };
            let Ok(server) = std::net::TcpStream::connect(&upstream) else {
                break;
            };
            let mut client_reader = client.try_clone().expect("clone client");
            let mut server_writer = server.try_clone().expect("clone server");
            let mut counter = FrameCounter {
                buffer: Vec::new(),
                startup_done: false,
                executions: executions.clone(),
            };
            std::thread::spawn(move || {
                let mut chunk = [0_u8; 8192];
                loop {
                    match client_reader.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            counter.feed(&chunk[..n]);
                            if server_writer.write_all(&chunk[..n]).is_err() {
                                break;
                            }
                        }
                    }
                }
                let _ = server_writer.shutdown(std::net::Shutdown::Write);
            });
            let mut server_reader = server;
            let mut client_writer = client;
            std::thread::spawn(move || {
                let _ = std::io::copy(&mut server_reader, &mut client_writer);
                let _ = client_writer.shutdown(std::net::Shutdown::Write);
            });
        }
    });
    address
}

/// Rewrites a PostgreSQL URL's host:port at the relay and forces
/// `sslmode=disable` so the relayed byte stream stays plaintext.
fn relay_url(url: &str, relay: std::net::SocketAddr) -> (String, String) {
    let (scheme, rest) = url.split_once("://").expect("postgres URL scheme");
    let (authority, path) = rest.split_once('/').expect("postgres URL path");
    let (userinfo, host_port) = match authority.rsplit_once('@') {
        Some((userinfo, host_port)) => (Some(userinfo), host_port),
        None => (None, authority),
    };
    let relayed_authority = match userinfo {
        Some(userinfo) => format!("{userinfo}@{relay}"),
        None => relay.to_string(),
    };
    let separator = if path.contains('?') { '&' } else { '?' };
    (
        format!("{scheme}://{relayed_authority}/{path}{separator}sslmode=disable"),
        host_port.to_owned(),
    )
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn query_topology_is_fixed_and_the_relay_detects_n_plus_one() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    in_scratch_database(|db| {
        Box::pin(async move {
            // Small cardinality: one record, two stages, two attribution rows.
            let record = versioned_envelope(
                "evidence-envelope.v2",
                RUN_A,
                "plan",
                "T1",
                "pending",
                json!({}),
                json!({ "stages": [
                    stage_json(STAGE_A, "pass", 1, "2025-12-29T08:00:00Z", "2025-12-29T08:05:00Z"),
                    stage_json(STAGE_B, "pass", 1, "2025-12-29T08:10:00Z", "2025-12-29T08:15:00Z"),
                ] }),
            );
            seed_evidence(&db, &record, 10.0).await;
            seed_intake(&db, RUN_A, "T1", 5.0).await;
            seed_approval_pinned(&db, APPROVAL_1, RUN_A, "plan-approval", "reserved", 15.0).await;
            seed_attribution(&db, RUN_A, STAGE_A, 10, None, 2, 0.10).await;
            seed_attribution(&db, RUN_A, STAGE_B, 11, None, 3, 0.15).await;

            let executions = Arc::new(AtomicUsize::new(0));
            // First pass extracts the upstream host:port; the relay address
            // from the second pass is the one actually used.
            let (_, upstream) = relay_url(&db.writer_url, "0.0.0.0:0".parse().expect("address"));
            let relay = start_counting_relay(upstream, executions.clone());
            let (relayed_url, _) = relay_url(&db.writer_url, relay);

            let pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(1)
                .connect(&relayed_url)
                .await
                .expect("pool through the relay");
            let store = RunsStore::new(pool.clone());

            // Warm-up: establishes the single connection; its own frames
            // precede every snapshot.
            sqlx::raw_sql("SELECT 1")
                .execute(&pool)
                .await
                .expect("warm-up");

            let delta = |executions: &Arc<AtomicUsize>, before: usize| {
                executions.load(Ordering::SeqCst) - before
            };

            // show (found), small cardinality.
            let before = executions.load(Ordering::SeqCst);
            store.show(RUN_A).await.expect("show").expect("found");
            let show_small = delta(&executions, before);

            // Grow the cardinality (6 more stages in a later record, more
            // attribution) — seeded through the direct pools, not the relay.
            let more_stages: Vec<serde_json::Value> = (0..6)
                .map(|index| {
                    stage_json(
                        &format!("019b0000-0000-7000-8000-0000000000b{index}"),
                        "pass",
                        1,
                        "2025-12-29T10:00:00Z",
                        "2025-12-29T10:05:00Z",
                    )
                })
                .collect();
            let bigger = versioned_envelope(
                "evidence-envelope.v2",
                RUN_A,
                "plan",
                "T1",
                "pending",
                json!({}),
                json!({ "stages": more_stages }),
            );
            seed_evidence(&db, &bigger, 20.0).await;
            for index in 0..6 {
                seed_attribution(
                    &db,
                    RUN_A,
                    &format!("019b0000-0000-7000-8000-0000000000b{index}"),
                    5,
                    None,
                    1,
                    0.01,
                )
                .await;
            }

            // show (found), large cardinality: the delta must not move.
            let before = executions.load(Ordering::SeqCst);
            store.show(RUN_A).await.expect("show").expect("found");
            let show_large = delta(&executions, before);
            assert_eq!(
                show_small, show_large,
                "show topology must be fixed across result cardinality"
            );
            // {Q0, Q1, Q3, Q4} are extended-protocol Binds; Q2
            // (EvidenceStore::get_by_request_id) wraps its SELECT in an
            // explicit transaction — BEGIN (Q) + SET TRANSACTION (B) +
            // SELECT (B) + COMMIT (Q) — so the fixed constant is 4 + 4 = 8.
            assert_eq!(show_small, 8, "show executes the fixed query set");

            // show (not found): exactly {Q0, Q1}.
            let before = executions.load(Ordering::SeqCst);
            let missing = store
                .show("019b0000-0000-7000-8000-0000000000ff")
                .await
                .expect("show");
            assert!(missing.is_none());
            assert_eq!(delta(&executions, before), 2);

            // spend at two cardinalities: exactly {Q0, Q5, Q6, the
            // by-model roll-up, the envelope stage-name scan, the by-stage
            // roll-up} — this scratch schema lacks `execution_operations`,
            // so that source never executes.
            let before = executions.load(Ordering::SeqCst);
            store.spend().await.expect("spend");
            let spend_small = delta(&executions, before);
            seed_attribution(&db, RUN_B, "another stage", 7, Some(2), 2, 0.02).await;
            seed_attribution(&db, RUN_C, "third stage", 8, None, 2, 0.03).await;
            let before = executions.load(Ordering::SeqCst);
            store.spend().await.expect("spend");
            let spend_large = delta(&executions, before);
            assert_eq!(spend_small, spend_large);
            assert_eq!(spend_small, 6, "spend executes the fixed query set");

            // Negative control: a deliberate per-item loop must register as
            // linear growth — the instrument's sensitivity is asserted on
            // every run.
            for n in [3_usize, 9] {
                let before = executions.load(Ordering::SeqCst);
                for index in 0..n {
                    sqlx::query("SELECT 1 FROM model_gateway_attribution WHERE stage_id = $1")
                        .bind(format!("control-{index}"))
                        .fetch_all(&pool)
                        .await
                        .expect("negative-control query");
                }
                assert_eq!(
                    delta(&executions, before),
                    n,
                    "the relay must detect per-item query growth"
                );
            }

            pool.close().await;
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// SALSA-3-33: dispatch-time visibility and the ticket-centric rollup.
// ---------------------------------------------------------------------

/// Applies the SALSA-3-33 schema generation to a scratch database: the
/// `declared_ticket_path` intake column plus the `execution_dispatches`
/// visibility table (index metadata only — never evidence).
async fn apply_dispatch_generation(db: &ScratchDb) {
    for sql in [
        include_str!("../../intake/migrations/0002_declared_ticket_path.sql"),
        include_str!("../../orchestration/migrations/0002_execution_dispatches.sql"),
    ] {
        sqlx::raw_sql(sql)
            .execute(&db.migrate)
            .await
            .expect("apply the SALSA-3-33 schema generation");
    }
}

/// Inserts a dispatch-visibility row with a pinned `dispatched_at`
/// (the shape `orchestration::execution::dispatch::record_dispatch`
/// writes; the write path itself is covered in
/// `crates/orchestration/tests/dispatch_postgres.rs`).
async fn seed_dispatch(
    db: &ScratchDb,
    request_id: &str,
    planning_request_id: &str,
    ticket_path: Option<&str>,
    risk_tier: Option<&str>,
    offset_seconds: f64,
) {
    sqlx::query(
        "INSERT INTO execution_dispatches (request_id, planning_request_id, ticket_path, \
         risk_tier, dispatched_at) VALUES ($1::uuid, $2::uuid, $3, $4, to_timestamp($5))",
    )
    .bind(request_id)
    .bind(planning_request_id)
    .bind(ticket_path)
    .bind(risk_tier)
    .bind(EPOCH_BASE + offset_seconds)
    .execute(&db.migrate)
    .await
    .expect("seed: insert execution_dispatches row");
}

const TICKET: &str = "docs/tickets/phase-3/SALSA-3-33-work-item-status.md";
const PLAN_RUN: &str = "019b0000-0000-7000-8000-000000000021";
const EXEC_RUN_1: &str = "019b0000-0000-7000-8000-000000000022";
const EXEC_RUN_2: &str = "019b0000-0000-7000-8000-000000000023";

/// AC2: an execution run is visible in the index from the moment its
/// dispatch row lands — queue `in-flight`, sub-status
/// `dispatched-awaiting-evidence`, carried ticket path and tier — and the
/// first evidence record upgrades the classification without losing the
/// carried ticket path. The timeline stays evidence-only throughout.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn dispatch_rows_are_visible_before_evidence_and_upgrade_when_it_lands() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_dispatch_generation(&db).await;
            seed_dispatch(&db, EXEC_RUN_1, PLAN_RUN, Some(TICKET), Some("T2"), 60.0).await;

            let store = RunsStore::new(db.writer.clone());
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            assert_eq!(listing.len(), 1, "the dispatch row alone creates the run");
            let run = &listing[0];
            assert_eq!(run.request_id, EXEC_RUN_1);
            assert_eq!(run.queue, Queue::InFlight);
            assert_eq!(run.sub_status, SubStatus::DispatchedAwaitingEvidence);
            assert_eq!(run.workflow_type, "execute");
            assert_eq!(run.ticket_path, TICKET, "ticket path carried at dispatch");
            assert_eq!(run.risk_tier, "T2", "risk tier carried at dispatch");
            assert_eq!(run.evidence_record_count, 0);
            assert_eq!(run.first_activity_at, run.last_activity_at);

            // `show` agrees and fabricates no timeline events: index rows
            // are not evidence.
            let detail = store
                .show(EXEC_RUN_1)
                .await
                .expect("show succeeds")
                .expect("dispatched run is visible");
            assert_eq!(
                detail.summary.sub_status,
                SubStatus::DispatchedAwaitingEvidence
            );
            assert_eq!(detail.summary.ticket_path, TICKET);
            assert!(detail.events.is_empty(), "no fabricated evidence events");

            // First (terminal) evidence record upgrades the classification;
            // the dispatch row keeps backing the ticket path for an
            // envelope that declares none.
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    EXEC_RUN_1,
                    "execute",
                    "T2",
                    "accepted",
                    json!({ "acceptance_basis": ["ci-green"] }),
                    json!({}),
                ),
                70.0,
            )
            .await;
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            assert_eq!(listing.len(), 1, "evidence and dispatch rows merge");
            let run = &listing[0];
            assert_eq!(run.queue, Queue::Terminal);
            assert_eq!(run.sub_status, SubStatus::Completed);
            assert_eq!(run.ticket_path, TICKET, "path survives the upgrade");
            assert_eq!(run.evidence_record_count, 1);
        })
    })
    .await;
}

/// AC3: `--orphans` returns exactly the runs whose ticket path is unknown,
/// and composes with the queue filter.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn orphans_filter_lists_only_unknown_ticket_runs() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_dispatch_generation(&db).await;
            // RUN_A declares a ticket; RUN_B has intake without a declared
            // path; RUN_C is evidence-only.
            seed_intake(&db, RUN_A, "T1", 10.0).await;
            sqlx::query(
                "UPDATE intake_records SET declared_ticket_path = $1 WHERE request_id = $2::uuid",
            )
            .bind(TICKET)
            .bind(RUN_A)
            .execute(&db.migrate)
            .await
            .expect("declare a ticket path");
            seed_intake(&db, RUN_B, "T1", 11.0).await;
            seed_evidence(&db, &v0_envelope(RUN_C, "pending", json!({})), 12.0).await;

            let store = RunsStore::new(db.writer.clone());
            let orphans = store
                .list(&RunsFilter {
                    queue: None,
                    orphans: true,
                })
                .await
                .expect("orphans listing");
            let ids: Vec<&str> = orphans
                .iter()
                .map(|summary| summary.request_id.as_str())
                .collect();
            assert_eq!(ids, vec![RUN_C, RUN_B], "only unknown-ticket runs");
            assert!(orphans.iter().all(|summary| summary.ticket_path == UNKNOWN));

            // Composes with the queue filter: RUN_B is planning/in-flight,
            // RUN_C (pending envelope) awaits ratification.
            let in_flight_orphans = store
                .list(&RunsFilter {
                    queue: Some(Queue::InFlight),
                    orphans: true,
                })
                .await
                .expect("filtered orphans listing");
            let ids: Vec<&str> = in_flight_orphans
                .iter()
                .map(|summary| summary.request_id.as_str())
                .collect();
            assert_eq!(ids, vec![RUN_B], "queue and orphans filters compose");
        })
    })
    .await;
}

/// AC1: the ticket rollup — every run for the ticket in dispatch order
/// with take numbers, the current run and its latest stage, cumulative
/// ticket spend (SQL-produced), and open escalations. Selector semantics:
/// full path and unambiguous short id resolve; an ambiguous short id is
/// refused with candidates; an unmatched selector reports no runs.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn ticket_status_rolls_up_takes_current_spend_and_escalations() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_dispatch_generation(&db).await;

            // Planning run (take-less) with the declared ticket path.
            seed_intake(&db, PLAN_RUN, "T2", 10.0).await;
            sqlx::query(
                "UPDATE intake_records SET declared_ticket_path = $1 WHERE request_id = $2::uuid",
            )
            .bind(TICKET)
            .bind(PLAN_RUN)
            .execute(&db.migrate)
            .await
            .expect("declare a ticket path");

            // Take 1: dispatched, evidence landed, escalated at a gate.
            seed_dispatch(&db, EXEC_RUN_1, PLAN_RUN, Some(TICKET), Some("T2"), 20.0).await;
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    EXEC_RUN_1,
                    "execute",
                    "T2",
                    "escalated",
                    json!({ "escalation": { "gate": "merge-approval", "iterations": 2, "defects": ["review-fail"] } }),
                    json!({}),
                ),
                25.0,
            )
            .await;

            // Take 2: dispatched, awaiting evidence — the current run.
            seed_dispatch(&db, EXEC_RUN_2, PLAN_RUN, Some(TICKET), Some("T2"), 30.0).await;

            // Spend rows for this ticket plus one foreign row that must
            // not leak into the rollup.
            seed_attribution(&db, PLAN_RUN, STAGE_A, 100, Some(10), 50, 1.00).await;
            seed_attribution(&db, EXEC_RUN_1, STAGE_B, 20, None, 5, 0.50).await;
            seed_attribution(&db, "unrelated-run", STAGE_B, 999, None, 999, 9.99).await;

            let store = RunsStore::new(db.writer.clone());
            let outcome = store.ticket_status(TICKET).await.expect("rollup");
            let status = match outcome {
                runs::TicketStatusOutcome::Status(status) => status,
                other => panic!("expected a rollup, got {other:?}"),
            };
            assert_eq!(status.ticket_path, TICKET);

            let shape: Vec<(&str, Option<i64>, bool)> = status
                .runs
                .iter()
                .map(|run| (run.summary.request_id.as_str(), run.take, run.current))
                .collect();
            assert_eq!(
                shape,
                vec![
                    (PLAN_RUN, None, false),
                    (EXEC_RUN_1, Some(1), false),
                    (EXEC_RUN_2, Some(2), true),
                ],
                "dispatch order with takes over execution runs only"
            );

            let current = status.current.expect("a current run exists");
            assert_eq!(current.request_id, EXEC_RUN_2);
            assert_eq!(current.take, Some(2));
            assert_eq!(current.queue, Queue::InFlight);
            assert_eq!(current.sub_status, SubStatus::DispatchedAwaitingEvidence);
            assert!(current.stage.is_none(), "no evidence ⇒ no stage yet");

            assert_eq!(status.spend.invocations, 2, "foreign rows excluded");
            assert!((status.spend.cost_usd - 1.50).abs() < 1e-12);
            assert_eq!(status.spend.input_tokens, 120);

            assert_eq!(status.open_escalations.len(), 1);
            assert_eq!(status.open_escalations[0].request_id, EXEC_RUN_1);
            assert_eq!(status.open_escalations[0].gate, "merge-approval");

            // Short-id resolution hits the same ticket.
            let by_short = store
                .ticket_status("SALSA-3-33")
                .await
                .expect("short id resolves");
            match by_short {
                runs::TicketStatusOutcome::Status(short_status) => {
                    assert_eq!(short_status.ticket_path, TICKET);
                    assert_eq!(short_status.runs.len(), 3);
                }
                other => panic!("expected a rollup, got {other:?}"),
            }

            // Unmatched selector: clean no-runs, not an error.
            match store.ticket_status("SALSA-9-99").await.expect("no runs") {
                runs::TicketStatusOutcome::NoRuns { ticket } => {
                    assert_eq!(ticket, "SALSA-9-99");
                }
                other => panic!("expected no runs, got {other:?}"),
            }

            // Ambiguous short id: refused with both candidate paths.
            seed_intake(&db, RUN_A, "T1", 40.0).await;
            sqlx::query(
                "UPDATE intake_records SET declared_ticket_path = $1 WHERE request_id = $2::uuid",
            )
            .bind("docs/tickets/phase-3/SALSA-3-33b-follow-up.md")
            .bind(RUN_A)
            .execute(&db.migrate)
            .await
            .expect("declare the colliding ticket path");
            match store.ticket_status("SALSA-3").await.expect("ambiguous") {
                runs::TicketStatusOutcome::Ambiguous { ticket, candidates } => {
                    assert_eq!(ticket, "SALSA-3");
                    assert_eq!(
                        candidates,
                        vec![
                            TICKET.to_owned(),
                            "docs/tickets/phase-3/SALSA-3-33b-follow-up.md".to_owned(),
                        ]
                    );
                }
                other => panic!("expected ambiguity, got {other:?}"),
            }
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-5-07 (gap #78): a killed child execution closes the parent plan
// run's queue state, derived from durable records only.
// ---------------------------------------------------------------------

const KILL_PLAN: &str = "019b0000-0000-7000-8000-000000000021";
const KILL_EXEC: &str = "019b0000-0000-7000-8000-000000000022";
const LIVE_PLAN: &str = "019b0000-0000-7000-8000-000000000023";
const LIVE_EXEC: &str = "019b0000-0000-7000-8000-000000000024";

/// A planning run's execution-dispatch narration: v2 `pending` whose last
/// consumption binds the child execution id to this planning request.
fn dispatch_narration_envelope(planning_id: &str, execution_id: &str) -> Vec<u8> {
    versioned_envelope(
        "evidence-envelope.v2",
        planning_id,
        "plan",
        "T2",
        "pending",
        json!({}),
        json!({ "consumptions": [{
            "approval_id": Uuid::now_v7().to_string(),
            "gate": "happy-gate",
            "approved_digest": format!("sha256:{}", "a".repeat(64)),
            "consumer_key": format!(
                "execution:{execution_id}:{planning_id}:0:sha256:{}",
                "a".repeat(64)
            ),
            "consumed_at": "2025-12-29T07:20:20Z",
        }] }),
    )
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn killed_child_execution_closes_the_parent_plans_queue_state() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // Parent A dispatched child A; the child's terminal evidence is
            // the kill switch's abandoned execute record.
            seed_evidence(
                &db,
                &dispatch_narration_envelope(KILL_PLAN, KILL_EXEC),
                10.0,
            )
            .await;
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v2",
                    KILL_EXEC,
                    "execute",
                    "T2",
                    "abandoned",
                    json!({}),
                    json!({}),
                ),
                20.0,
            )
            .await;
            // Parent B dispatched child B, which is still running (its only
            // record is... none yet): the parent must stay in flight.
            seed_evidence(
                &db,
                &dispatch_narration_envelope(LIVE_PLAN, LIVE_EXEC),
                30.0,
            )
            .await;

            let store = RunsStore::new(db.writer.clone());

            // `list`: the killed child's parent leaves execution-dispatched
            // for escalated / execution-killed; the live one does not.
            let listing = store.list(&RunsFilter::default()).await.expect("lists");
            let by_id = |id: &str| {
                listing
                    .iter()
                    .find(|summary| summary.request_id == id)
                    .unwrap_or_else(|| panic!("run {id} listed"))
            };
            let killed_parent = by_id(KILL_PLAN);
            assert_eq!(killed_parent.queue, Queue::Escalated);
            assert_eq!(killed_parent.sub_status, SubStatus::ExecutionKilled);
            let live_parent = by_id(LIVE_PLAN);
            assert_eq!(live_parent.queue, Queue::InFlight);
            assert_eq!(live_parent.sub_status, SubStatus::ExecutionDispatched);
            let killed_child = by_id(KILL_EXEC);
            assert_eq!(killed_child.queue, Queue::Terminal);
            assert_eq!(killed_child.sub_status, SubStatus::Abandoned);

            // `show`: the single-run path derives the same closure.
            let killed_detail = store
                .show(KILL_PLAN)
                .await
                .expect("show runs")
                .expect("found");
            assert_eq!(killed_detail.summary.queue, Queue::Escalated);
            assert_eq!(killed_detail.summary.sub_status, SubStatus::ExecutionKilled);
            let live_detail = store
                .show(LIVE_PLAN)
                .await
                .expect("show runs")
                .expect("found");
            assert_eq!(live_detail.summary.queue, Queue::InFlight);
            assert_eq!(
                live_detail.summary.sub_status,
                SubStatus::ExecutionDispatched
            );
        })
    })
    .await;
}
