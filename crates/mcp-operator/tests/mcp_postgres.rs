//! Disposable-PostgreSQL conformance for the MAMBO-5-08 operator MCP
//! server: the full tool surface against real rows (AC1), the re-arm
//! decision tree over durable escalation facts (AC2), the shared
//! dashboard transcript path byte-for-byte (AC3), hard bounds and the
//! binary refusal (AC4), and typed not-found errors everywhere (AC6).
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06,
//! `crates/dashboard/tests/dashboard_postgres.rs` precedent) every test
//! provisions its own scratch database from
//! `MAMBO_TEST_ADMIN_DATABASE_URL`, applies the migrations via
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, exercises the server through its
//! production `read_only_pool` over `MAMBO_TEST_WRITER_DATABASE_URL`,
//! then drops the database and asserts zero residue. No test here ever
//! touches a database named `factory`.

use std::future::Future;
use std::panic;
use std::pin::Pin;

use dashboard::read_only_pool;
use evidence::EvidenceStore;
use mcp_operator::{Operator, ToolFailure, catalog};
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable scratch-database harness (MAMBO_TEST_*_DATABASE_URL
// convention, copied from crates/dashboard/tests/dashboard_postgres.rs).
// ---------------------------------------------------------------------

/// The dev stack's `factory` database is production state, never a test
/// fixture (E3-06). Fail closed before any connection or DDL.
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
        "mambo_mcp_operator_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

/// Retargets a PostgreSQL URL at `database`, rejecting any `factory`
/// target before any connection. Diagnostics never include the URL.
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

/// Scratch-database handles passed to each test body.
struct ScratchDb {
    migrate: PgPool,
    writer: PgPool,
    writer_url: String,
}

impl ScratchDb {
    /// The system under test: the operator server over the production
    /// read-only pool (the exact pool `main` builds), no routing table,
    /// with the connection URL registered as a secret.
    fn operator(&self) -> Operator {
        let pool = read_only_pool(&self.writer_url).expect("parseable scratch writer URL");
        Operator::new(pool, None, vec![self.writer_url.clone()])
    }
}

type TestBody = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Full disposable lifecycle: provision → migrate → test → cleanup →
/// residue-check.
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
            include_str!("../../model-gateway/migrations/0002_daily_spend_ledger.sql"),
            include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
            include_str!("../../orchestration/migrations/0001_execution_state.sql"),
            include_str!("../../orchestration/migrations/0003_stage_transcripts.sql"),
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

/// Runs `test` through the disposable lifecycle and re-raises its
/// original failure (if any) after cleanup and the residue check pass.
async fn in_scratch_database(test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static) {
    if let Err(error) = try_in_scratch_database(test).await {
        match error.try_into_panic() {
            Ok(payload) => panic::resume_unwind(payload),
            Err(error) => panic!("test: mcp-operator test task failed: {error}"),
        }
    }
}

// ---------------------------------------------------------------------
// Fixture builders (runs_postgres.rs / dashboard_postgres.rs precedent).
// ---------------------------------------------------------------------

/// Fixed epoch base (2025-12-29T07:20:00Z) for deterministic activity
/// windows; per-record offsets are whole seconds.
const EPOCH_BASE: f64 = 1_766_992_800.0;

/// Fixed request ids — valid UUID text, distinct, ordering-friendly.
const RUN_TERMINAL: &str = "11111111-1111-7111-8111-111111111111";
const RUN_IN_FLIGHT: &str = "22222222-2222-7222-8222-222222222222";
const RUN_ESC_TOOLING: &str = "44444444-4444-7444-8444-444444444444";
const RUN_ESC_BUDGET: &str = "55555555-5555-7555-8555-555555555555";
const RUN_ESC_PATCH: &str = "66666666-6666-7666-8666-666666666666";
const RUN_ABSENT: &str = "99999999-9999-7999-8999-999999999999";

/// Stage ids are UUIDs in the envelope schema; attribution rows carry the
/// same text so stage spend attributes cleanly.
const STAGE_IMPLEMENT: &str = "019b0000-0000-7000-8000-0000000000d1";
const STAGE_OPEN: &str = "019b0000-0000-7000-8000-0000000000d2";
const STAGE_PATCH: &str = "019b0000-0000-7000-8000-0000000000d3";

fn versioned_envelope(
    schema_version: &str,
    request_id: &str,
    request_type: &str,
    status: &str,
    outcome_extra: Value,
    top_level_extra: Value,
) -> Vec<u8> {
    let mut outcome = json!({ "status": status });
    if status == "accepted" {
        outcome["acceptance_basis"] = json!(["human-verdict"]);
    }
    merge(&mut outcome, &outcome_extra);
    let mut envelope = json!({
        "schema_version": schema_version,
        "request_id": request_id,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T1", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": outcome,
    });
    // v0 predates `request_type`; the store validates per schema version.
    if schema_version != "evidence-envelope.v0" {
        envelope["request_type"] = json!(request_type);
    }
    merge(&mut envelope, &top_level_extra);
    serde_json::to_vec(&envelope).expect("serializable fixture")
}

fn merge(target: &mut Value, extra: &Value) {
    if let Some(object) = extra.as_object() {
        for (key, value) in object {
            target[key] = value.clone();
        }
    }
}

/// A valid stage object (shape per runs_postgres.rs).
fn stage_json(stage_id: &str, name: &str, verdict: &str, attempts: u64) -> Value {
    json!({
        "stage_id": stage_id,
        "name": name,
        "kind": "deterministic",
        "verdict_kind": "pass-fail",
        "verdict": verdict,
        "started_at": "2025-12-29T07:20:00Z",
        "ended_at": "2025-12-29T07:20:05Z",
        "attempts": attempts,
    })
}

/// An escalated execution-run envelope with the given gate and defects.
fn escalated_envelope(request_id: &str, gate: &str, defects: Value) -> Vec<u8> {
    versioned_envelope(
        "evidence-envelope.v2",
        request_id,
        "execute",
        "escalated",
        json!({ "escalation": { "gate": gate, "iterations": 2, "defects": defects } }),
        json!({}),
    )
}

/// Appends an envelope through the production store and pins its
/// `inserted_at` to `EPOCH_BASE + offset_seconds` (test-only write
/// through the table owner).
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

async fn seed_intake(db: &ScratchDb, request_id: &str, offset_seconds: f64) {
    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, \
         submitted_at, risk_tier, target_refs, policy_rule, policy_decision, disposition, \
         admitted_at) \
         VALUES ($1::uuid, $2, 'operator/mario', to_timestamp($3), 'T1', '[]'::jsonb, \
         'risk-tiers.v0', 'auto-proceed', 'admitted', to_timestamp($3))",
    )
    .bind(request_id)
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind(EPOCH_BASE + offset_seconds)
    .execute(&db.migrate)
    .await
    .expect("seed: intake record");
}

/// One model-gateway attribution row (`request_id`/`stage_id` are TEXT).
async fn seed_attribution(db: &ScratchDb, request_id: &str, stage_id: &str, cost_usd: f64) {
    sqlx::query(
        "INSERT INTO model_gateway_attribution (request_id, stage_id, provider, model, \
         input_tokens, cached_input_tokens, output_tokens, cost_usd, accounting_class, \
         routing_table_version) \
         VALUES ($1, $2, 'test-provider', 'test-model', 1000, NULL, 200, $3, \
         'gateway-metered', 'v0')",
    )
    .bind(request_id)
    .bind(stage_id)
    .bind(cost_usd)
    .execute(&db.migrate)
    .await
    .expect("seed: attribution row");
}

/// One artifact row (writer role holds INSERT on `artifacts`).
async fn seed_artifact(db: &ScratchDb, digest: &str, content: &[u8], media_type: &str) {
    sqlx::query(
        "INSERT INTO artifacts (digest, content, size_bytes, media_type, provenance) \
         VALUES ($1, $2, $3, $4, 'factory')",
    )
    .bind(digest)
    .bind(content)
    .bind(i64::try_from(content.len()).expect("fixture size"))
    .bind(media_type)
    .execute(&db.writer)
    .await
    .expect("seed: artifact row");
}

/// One completed execution operation with an output digest set.
async fn seed_completed_operation(
    db: &ScratchDb,
    request_id: &str,
    stage_name: &str,
    stage_id: &str,
    outputs: Value,
    offset_seconds: f64,
) {
    sqlx::query(
        "INSERT INTO execution_operations \
         (request_id, stage_name, attempt, stage_id, state, input_digest_set, \
          output_digest_set, stage_verdict, completion_disposition, created_at, completed_at) \
         VALUES ($1::uuid, $2, 1, $3::uuid, 'completed', '[]'::jsonb, $4, 'pass', \
         'completed', to_timestamp($5), to_timestamp($6))",
    )
    .bind(request_id)
    .bind(stage_name)
    .bind(stage_id)
    .bind(outputs)
    .bind(EPOCH_BASE + offset_seconds)
    .bind(EPOCH_BASE + offset_seconds + 10.0)
    .execute(&db.migrate)
    .await
    .expect("seed: completed operation row");
}

/// One open (dispatched, not completed) execution operation.
async fn seed_open_operation(db: &ScratchDb, request_id: &str, stage_name: &str, stage_id: &str) {
    sqlx::query(
        "INSERT INTO execution_operations \
         (request_id, stage_name, attempt, stage_id, input_digest_set, created_at) \
         VALUES ($1::uuid, $2, 1, $3::uuid, '[]'::jsonb, to_timestamp($4))",
    )
    .bind(request_id)
    .bind(stage_name)
    .bind(stage_id)
    .bind(EPOCH_BASE + 60.0)
    .execute(&db.migrate)
    .await
    .expect("seed: open operation row");
}

/// Transcript chunks through the writer role (the stage runner's path).
async fn seed_transcript_chunks(db: &ScratchDb, request_id: &str, stage_id: &str, chunks: &[&str]) {
    for (seq, content) in chunks.iter().enumerate() {
        sqlx::query(
            "INSERT INTO stage_transcripts (request_id, stage_id, seq, content) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(request_id)
        .bind(stage_id)
        .bind(i64::try_from(seq).expect("fixture seq"))
        .bind(content)
        .execute(&db.writer)
        .await
        .expect("seed: transcript chunk");
    }
}

/// The canonical fixture universe: one terminal planning run with a stage
/// and spend, one in-flight run (intake only), and the three escalated
/// execution runs the re-arm tree distinguishes.
async fn seed_universe(db: &ScratchDb) {
    seed_intake(db, RUN_TERMINAL, 0.0).await;
    seed_evidence(
        db,
        &versioned_envelope(
            "evidence-envelope.v0",
            RUN_TERMINAL,
            "plan",
            "abandoned",
            json!({}),
            json!({ "stages": [stage_json(STAGE_IMPLEMENT, "architect", "pass", 1)] }),
        ),
        10.0,
    )
    .await;
    seed_attribution(db, RUN_TERMINAL, STAGE_IMPLEMENT, 1.25).await;
    seed_intake(db, RUN_IN_FLIGHT, 20.0).await;
    seed_evidence(
        db,
        &escalated_envelope(
            RUN_ESC_TOOLING,
            "code",
            json!(["stage-failure (Tooling): sandbox image missing"]),
        ),
        30.0,
    )
    .await;
    seed_evidence(
        db,
        &escalated_envelope(
            RUN_ESC_BUDGET,
            "review",
            json!(["stage-failure (BudgetTurnCap): review exhausted its turn cap"]),
        ),
        40.0,
    )
    .await;
    seed_evidence(
        db,
        &escalated_envelope(
            RUN_ESC_PATCH,
            "review",
            json!(["stage-failure (ModelOutput): review found blocking defects"]),
        ),
        50.0,
    )
    .await;
    seed_completed_operation(
        db,
        RUN_ESC_PATCH,
        "code",
        STAGE_PATCH,
        json!([{ "name": "patch.v1", "digest": format!("sha256:{}", "e".repeat(64)) }]),
        45.0,
    )
    .await;
}

/// Calls one tool through the production dispatch.
async fn call(operator: &Operator, name: &str, args: Value) -> Result<Value, ToolFailure> {
    let arguments = args.as_object().cloned().unwrap_or_default();
    operator
        .dispatch(name, &arguments)
        .await
        .unwrap_or_else(|| panic!("{name} must be a routable tool"))
}

async fn call_ok(operator: &Operator, name: &str, args: Value) -> Value {
    call(operator, name, args)
        .await
        .unwrap_or_else(|failure| panic!("{name} must succeed, got {failure:?}"))
}

fn assert_not_found(outcome: Result<Value, ToolFailure>, expected_kind: &str, context: &str) {
    match outcome {
        Err(ToolFailure::NotFound { kind, detail }) => {
            assert_eq!(kind, expected_kind, "{context}: {detail}");
            assert!(!detail.is_empty(), "{context}: refusal must carry a reason");
        }
        other => panic!("{context}: expected a typed not-found, got {other:?}"),
    }
}

// ---------------------------------------------------------------------
// AC1 + AC6: every catalogued tool answers against real rows; unknown
// identifiers are typed not-found refusals, never empty successes.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn every_tool_answers_and_unknown_ids_are_typed_not_found() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let digest = format!("sha256:{}", "a".repeat(64));
            seed_artifact(&db, &digest, b"# Plan\nConverged.\n", "text/markdown").await;
            seed_open_operation(&db, RUN_ESC_TOOLING, "code", STAGE_OPEN).await;
            seed_transcript_chunks(&db, RUN_ESC_TOOLING, STAGE_OPEN, &["line one\n"]).await;
            let seq = seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v0",
                    RUN_TERMINAL,
                    "plan",
                    "abandoned",
                    json!({}),
                    json!({}),
                ),
                60.0,
            )
            .await;
            let operator = db.operator();

            // Every catalogued tool is routable. The read tools answer
            // with a bounded JSON object carrying an explicit truncation
            // marker; the MAMBO-5-09 write verbs — this operator carries
            // no write surface — refuse as unavailable, never silently.
            let args_for = |tool: &str| match tool {
                "get_run" | "get_evidence" | "get_transcript" => {
                    json!({ "request_id": RUN_ESC_TOOLING })
                }
                "get_escalation" => json!({ "request_id": RUN_ESC_BUDGET }),
                "get_evidence_record" => json!({ "seq": seq }),
                "get_artifact" => json!({ "digest": digest }),
                _ => json!({}),
            };
            for tool in catalog() {
                let name = tool.name.as_ref();
                let read_only = tool
                    .annotations
                    .as_ref()
                    .and_then(|annotations| annotations.read_only_hint)
                    .unwrap_or(false);
                if !read_only {
                    match call(&operator, name, args_for(name)).await {
                        Err(ToolFailure::Unavailable { detail }) => assert!(
                            detail.contains("no write surface"),
                            "{name}: the refusal must name the missing write surface, \
                             got {detail:?}"
                        ),
                        other => panic!(
                            "{name} without a write surface must refuse as \
                             unavailable, got {other:?}"
                        ),
                    }
                    continue;
                }
                let value = call_ok(&operator, name, args_for(name)).await;
                assert!(value.is_object(), "{name} must answer a JSON object");
                assert!(
                    value.get("truncated").is_some(),
                    "{name} must carry an explicit truncation marker"
                );
            }

            // Unknown tool names are unroutable (protocol-level), not
            // silently empty.
            assert!(
                operator
                    .dispatch("make_coffee", &serde_json::Map::new())
                    .await
                    .is_none(),
                "unknown tools must be unroutable"
            );

            // Unknown identifiers: typed not-found per entity kind.
            let absent = json!({ "request_id": RUN_ABSENT });
            assert_not_found(
                call(&operator, "get_run", absent.clone()).await,
                "run",
                "get_run",
            );
            assert_not_found(
                call(&operator, "get_escalation", absent.clone()).await,
                "run",
                "get_escalation",
            );
            assert_not_found(
                call(&operator, "get_evidence", absent.clone()).await,
                "run",
                "get_evidence",
            );
            assert_not_found(
                call(&operator, "get_transcript", absent.clone()).await,
                "run",
                "get_transcript",
            );
            assert_not_found(
                call(&operator, "get_costs", absent).await,
                "run",
                "get_costs",
            );
            assert_not_found(
                call(&operator, "get_evidence_record", json!({ "seq": 999_999 })).await,
                "evidence-record",
                "get_evidence_record",
            );
            assert_not_found(
                call(
                    &operator,
                    "get_artifact",
                    json!({ "digest": format!("sha256:{}", "f".repeat(64)) }),
                )
                .await,
                "artifact",
                "get_artifact",
            );
            // A run that exists but has no escalation: not-found of kind
            // `escalation`, not an empty success.
            assert_not_found(
                call(
                    &operator,
                    "get_escalation",
                    json!({ "request_id": RUN_IN_FLIGHT }),
                )
                .await,
                "escalation",
                "get_escalation on an unescalated run",
            );

            // The run detail carries the 5-04 progress model: this run's
            // activity is epochs old, so an in-flight run reads stalled
            // and queue membership gates the tier.
            let run = call_ok(&operator, "get_run", json!({ "request_id": RUN_TERMINAL })).await;
            assert_eq!(run["progress"]["liveness"], "not-in-flight");
            assert_eq!(run["spend"]["request"]["cost_usd"], 1.25);
            let escalated =
                call_ok(&operator, "get_run", json!({ "request_id": RUN_ESC_TOOLING })).await;
            assert_eq!(escalated["summary"]["queue"], "escalated");

            // list_runs reflects the whole universe with queue labels.
            let listing = call_ok(&operator, "list_runs", json!({})).await;
            assert_eq!(listing["total_runs"], 5);
            assert_eq!(listing["truncated"], false);
            let listing_escalated =
                call_ok(&operator, "list_runs", json!({ "queue": "escalated" })).await;
            assert_eq!(listing_escalated["runs"].as_array().expect("rows").len(), 3);

            // list_escalations surfaces the three open gates.
            let escalations = call_ok(&operator, "list_escalations", json!({})).await;
            assert_eq!(
                escalations["escalations"].as_array().expect("rows").len(),
                3
            );

            // get_costs: per-request totals plus the daily ledger position
            // (zero-row day reads 0.0 — the alerter's own semantics).
            let costs = call_ok(&operator, "get_costs", json!({})).await;
            assert_eq!(costs["factory"]["total"]["cost_usd"], 1.25);
            assert_eq!(costs["daily"]["spent_usd"], 0.0);
            assert!(costs["daily"]["ceiling_usd"].is_null());

            // The production pool is read-only at the session level: any
            // mutation through it is refused by PostgreSQL itself.
            let pool = read_only_pool(&db.writer_url).expect("pool");
            let refusal = sqlx::query("INSERT INTO artifacts (digest, content, size_bytes, media_type, provenance) VALUES ('x', ''::bytea, 0, 't', 'f')")
                .execute(&pool)
                .await;
            assert!(
                refusal
                    .expect_err("read-only session must refuse writes")
                    .to_string()
                    .contains("read-only"),
                "the refusal names the read-only transaction"
            );
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// AC2: the re-arm decision tree over durable facts — the three
// disposition paths, each with its one-line reason.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn rearm_eligibility_computes_the_three_disposition_paths() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let operator = db.operator();

            // Tooling-only defects → retry (gap #62).
            let tooling = call_ok(
                &operator,
                "get_escalation",
                json!({ "request_id": RUN_ESC_TOOLING }),
            )
            .await;
            assert_eq!(tooling["rearm_eligibility"]["action"], "retry");
            let reason = tooling["rearm_eligibility"]["reason"]
                .as_str()
                .expect("reason");
            assert!(reason.contains("gap #62"), "{reason}");
            assert!(reason.contains("Tooling"), "{reason}");

            // An exclusively budget-class set → retry after a verified
            // stage-budget raise (gap #93), even though the gate is
            // pre-test; the dispatch itself enforces the raise.
            let budget = call_ok(
                &operator,
                "get_escalation",
                json!({ "request_id": RUN_ESC_BUDGET }),
            )
            .await;
            assert_eq!(budget["rearm_eligibility"]["action"], "retry");
            let reason = budget["rearm_eligibility"]["reason"]
                .as_str()
                .expect("reason");
            assert!(reason.contains("gap #93"), "{reason}");
            assert!(reason.contains("raise"), "{reason}");
            assert_eq!(budget["completed_patch_exists"], false);

            // Pre-test gate + completed patch → accept-resume (SALSA-3-39);
            // the patch probe reads the durable operation row.
            let patch = call_ok(
                &operator,
                "get_escalation",
                json!({ "request_id": RUN_ESC_PATCH }),
            )
            .await;
            assert_eq!(patch["completed_patch_exists"], true);
            assert_eq!(patch["rearm_eligibility"]["action"], "accept-resume");
            let reason = patch["rearm_eligibility"]["reason"]
                .as_str()
                .expect("reason");
            assert!(reason.contains("SALSA-3-39"), "{reason}");
            assert!(reason.contains("test stage"), "{reason}");

            // The taxonomy annotation rides along with each defect.
            assert_eq!(tooling["defects"][0]["taxonomy"], "Tooling");
            assert_eq!(budget["defects"][0]["taxonomy"], "BudgetTurnCap");
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// AC3: get_transcript reads the SHARED dashboard transcript path —
// byte-for-byte the same text the dashboard's own tail produces.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn transcript_tool_matches_the_shared_dashboard_path_byte_for_byte() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            seed_open_operation(&db, RUN_ESC_TOOLING, "code", STAGE_OPEN).await;
            let chunks = [
                "Reading the ticket.\nFirst probe done.\n",
                "{\"type\":\"assistant\"}\n",
                "Newest assistant line.\n",
            ];
            seed_transcript_chunks(&db, RUN_ESC_TOOLING, STAGE_OPEN, &chunks).await;
            let operator = db.operator();

            // The shared function's own reading — the dashboard's exact
            // read path (pub for this crate per MAMBO-5-08).
            let shared_pool = read_only_pool(&db.writer_url).expect("pool");
            let shared =
                dashboard::transcript::transcript_tail(&shared_pool, RUN_ESC_TOOLING, STAGE_OPEN)
                    .await
                    .expect("shared read")
                    .expect("transcript exists");
            let shared_text: String = shared
                .chunks
                .iter()
                .map(|(_, content)| content.as_str())
                .collect();

            // Unbounded enough to keep everything: byte-for-byte equal.
            let full = call_ok(
                &operator,
                "get_transcript",
                json!({ "request_id": RUN_ESC_TOOLING, "tail_lines": 400 }),
            )
            .await;
            assert_eq!(
                full["text"].as_str().expect("text"),
                shared_text,
                "the tool must return the shared path's bytes verbatim"
            );
            assert_eq!(full["stage_id"], STAGE_OPEN);
            assert_eq!(full["stage_name"], shared.stage_name);
            assert_eq!(full["attempt"], shared.attempt);
            assert_eq!(full["open"], shared.open);
            assert_eq!(full["total_chunks"], shared.total_chunks);
            assert_eq!(full["truncated"], false);

            // A tail cut keeps an exact byte suffix of the shared text and
            // marks truncation.
            let tail = call_ok(
                &operator,
                "get_transcript",
                json!({ "request_id": RUN_ESC_TOOLING, "tail_lines": 1 }),
            )
            .await;
            let tail_text = tail["text"].as_str().expect("text");
            assert_eq!(tail_text, "Newest assistant line.\n");
            assert!(
                shared_text.ends_with(tail_text),
                "the tail must be a byte suffix of the shared reading"
            );
            assert_eq!(tail["truncated"], true);

            // A run with no transcript rows is a typed not-found.
            assert_not_found(
                call(
                    &operator,
                    "get_transcript",
                    json!({ "request_id": RUN_TERMINAL }),
                )
                .await,
                "transcript",
                "get_transcript without rows",
            );
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// AC4: hard ceilings, truncation markers, and the binary refusal.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn bounds_hold_and_binary_artifacts_are_refused() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let text_digest = format!("sha256:{}", "1".repeat(64));
            seed_artifact(
                &db,
                &text_digest,
                "héllo world, bounded".as_bytes(),
                "text/plain",
            )
            .await;
            let binary_digest = format!("sha256:{}", "2".repeat(64));
            seed_artifact(
                &db,
                &binary_digest,
                &[0xFF, 0xFE, 0x00, 0x41],
                "application/zip",
            )
            .await;
            let operator = db.operator();

            // Byte cap: bounded content, char-boundary safe, marked.
            let bounded = call_ok(
                &operator,
                "get_artifact",
                json!({ "digest": text_digest, "max_bytes": 7 }),
            )
            .await;
            assert_eq!(bounded["content"], "héllo "); // 7 bytes = 6 chars here
            assert_eq!(bounded["truncated"], true);
            assert_eq!(bounded["total_bytes"], 21);
            let full = call_ok(&operator, "get_artifact", json!({ "digest": text_digest })).await;
            assert_eq!(full["truncated"], false);

            // Binary refusal: a typed error naming the media type, not a
            // silent truncation or a lossy transcode.
            match call(
                &operator,
                "get_artifact",
                json!({ "digest": binary_digest }),
            )
            .await
            {
                Err(ToolFailure::NotText { kind, detail }) => {
                    assert_eq!(kind, "application/zip");
                    assert!(detail.contains("not valid UTF-8"), "{detail}");
                }
                other => panic!("binary artifacts must be refused, got {other:?}"),
            }

            // Row caps: list_runs and get_evidence clamp and mark.
            let listing = call_ok(&operator, "list_runs", json!({ "limit": 2 })).await;
            assert_eq!(listing["runs"].as_array().expect("rows").len(), 2);
            assert_eq!(listing["truncated"], true);
            seed_evidence(
                &db,
                &versioned_envelope(
                    "evidence-envelope.v0",
                    RUN_TERMINAL,
                    "plan",
                    "abandoned",
                    json!({}),
                    json!({}),
                ),
                70.0,
            )
            .await;
            let evidence = call_ok(
                &operator,
                "get_evidence",
                json!({ "request_id": RUN_TERMINAL, "limit": 1 }),
            )
            .await;
            assert_eq!(evidence["records"].as_array().expect("rows").len(), 1);
            assert_eq!(evidence["truncated"], true);
            assert_eq!(evidence["total_matching"], 2);

            // The full-record reader returns the parsed envelope within
            // the byte ceiling.
            let seq = evidence["records"][0]["seq"].as_i64().expect("seq");
            let record = call_ok(&operator, "get_evidence_record", json!({ "seq": seq })).await;
            assert_eq!(record["request_id"], RUN_TERMINAL);
            assert_eq!(record["truncated"], false);
            assert_eq!(record["envelope"]["request_id"], RUN_TERMINAL);

            // Out-of-shape arguments are invalid-params, not silence.
            match call(&operator, "get_run", json!({ "request_id": "not-a-uuid" })).await {
                Err(ToolFailure::InvalidParams { .. }) => {}
                other => panic!("malformed ids must be invalid-params, got {other:?}"),
            }
            match call(&operator, "get_costs", json!({ "utc_date": "yesterday" })).await {
                Err(ToolFailure::InvalidParams { .. }) => {}
                other => panic!("malformed dates must be invalid-params, got {other:?}"),
            }
        })
    })
    .await;
}
