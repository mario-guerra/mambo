//! Disposable-PostgreSQL conformance for the SALSA-3-19 dashboard: rendered
//! pages against real rows, parity with the `runs` library the pages
//! consume, the same-instant snapshot (header counts and filtered rows from
//! one `list`), link-correctness through the real router, and the
//! PostgreSQL-enforced read-only session.
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06,
//! `crates/runs/tests/runs_postgres.rs` precedent) every test provisions
//! its own scratch database from `SALSA_TEST_ADMIN_DATABASE_URL`, applies
//! the migrations via `SALSA_TEST_MIGRATE_DATABASE_URL`, exercises the
//! dashboard through its production `read_only_pool` over
//! `SALSA_TEST_WRITER_DATABASE_URL`, then drops the database and asserts
//! zero residue. No test here ever touches a database named `factory`.

use std::future::Future;
use std::panic;
use std::pin::Pin;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use dashboard::{DashboardState, read_only_pool, router};
use evidence::EvidenceStore;
use runs::{RunsFilter, RunsStore};
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use tower::ServiceExt;
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable scratch-database harness (SALSA_TEST_*_DATABASE_URL
// convention, copied from crates/runs/tests/runs_postgres.rs).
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
        "salsa_dashboard_{}_{}",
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
/// pool (seeding, DDL, timestamp control), the writer-role pool for
/// seeding through production stores, and the guarded writer-role URL the
/// dashboard's own `read_only_pool` is built from.
struct ScratchDb {
    migrate: PgPool,
    writer: PgPool,
    writer_url: String,
}

impl ScratchDb {
    /// The system under test: the full dashboard router over the
    /// production read-only pool (the exact pool `main` builds).
    fn dashboard_router(&self) -> Router {
        let pool = read_only_pool(&self.writer_url).expect("parseable scratch writer URL");
        router(DashboardState::new(pool))
    }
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
            include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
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
            Err(error) => panic!("test: dashboard test task failed: {error}"),
        }
    }
}

// ---------------------------------------------------------------------
// Fixture builders and seeding helpers (runs_postgres.rs precedent).
// ---------------------------------------------------------------------

/// Fixed epoch base (2025-12-29T07:20:00Z) for deterministic activity
/// windows; per-record offsets are whole seconds.
const EPOCH_BASE: f64 = 1_766_992_800.0;

/// Fixed request ids — valid UUID text (the evidence/intake columns are
/// `uuid`), distinct, and ordering-friendly.
const RUN_TERMINAL: &str = "11111111-1111-7111-8111-111111111111";
const RUN_IN_FLIGHT: &str = "22222222-2222-7222-8222-222222222222";
const RUN_AWAITING: &str = "33333333-3333-7333-8333-333333333333";

/// Stage ids are UUIDs in the envelope schema; the attribution rows carry
/// the same text so the stage spend attributes cleanly.
const STAGE_IMPLEMENT: &str = "019b0000-0000-7000-8000-0000000000d1";

fn v0_envelope(request_id: &str, status: &str, stages: serde_json::Value) -> Vec<u8> {
    let mut outcome = json!({ "status": status });
    if status == "accepted" {
        outcome["acceptance_basis"] = json!(["human-verdict"]);
    }
    serde_json::to_vec(&json!({
        "schema_version": "evidence-envelope.v0",
        "request_id": request_id,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": stages,
        "policy": { "risk_tier": "T1", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": outcome,
    }))
    .expect("serializable fixture")
}

/// A valid deterministic stage object (shape per runs_postgres.rs).
fn stage_json(stage_id: &str, verdict: &str) -> serde_json::Value {
    json!({
        "stage_id": stage_id,
        "name": "architect",
        "kind": "deterministic",
        "verdict_kind": "pass-fail",
        "verdict": verdict,
        "started_at": "2025-12-29T07:20:00Z",
        "ended_at": "2025-12-29T07:20:05Z",
        "attempts": 1,
    })
}

/// Appends an envelope through the production store and pins its
/// `inserted_at` to `EPOCH_BASE + offset_seconds` (test-only write through
/// the table owner).
async fn seed_evidence(db: &ScratchDb, envelope: &[u8], offset_seconds: f64) {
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

/// Inserts one model-gateway attribution row (`request_id`/`stage_id` are
/// TEXT by design).
async fn seed_attribution(
    db: &ScratchDb,
    request_id: &str,
    stage_id: &str,
    input_tokens: i64,
    output_tokens: i64,
    cost_usd: f64,
) {
    sqlx::query(
        "INSERT INTO model_gateway_attribution (request_id, stage_id, provider, model, \
         input_tokens, cached_input_tokens, output_tokens, cost_usd, accounting_class, \
         routing_table_version) \
         VALUES ($1, $2, 'test-provider', 'test-model', $3, NULL, $4, $5, 'gateway-metered', 'v0')",
    )
    .bind(request_id)
    .bind(stage_id)
    .bind(input_tokens)
    .bind(output_tokens)
    .bind(cost_usd)
    .execute(&db.migrate)
    .await
    .expect("seed: insert attribution row");
}

/// Seeds the canonical three-run universe: one terminal run with a stage
/// and attributed spend, one in-flight run (intake only), one
/// awaiting-ratification run (pending envelope) — and no escalated run,
/// so the escalated header count asserts the zero case.
async fn seed_universe(db: &ScratchDb) {
    seed_intake(db, RUN_TERMINAL, "T1", 0.0).await;
    seed_evidence(
        db,
        &v0_envelope(
            RUN_TERMINAL,
            "abandoned",
            json!([stage_json(STAGE_IMPLEMENT, "pass")]),
        ),
        10.0,
    )
    .await;
    seed_attribution(db, RUN_TERMINAL, STAGE_IMPLEMENT, 1000, 200, 1.25).await;
    seed_attribution(db, RUN_TERMINAL, STAGE_IMPLEMENT, 500, 100, 0.50).await;
    seed_intake(db, RUN_IN_FLIGHT, "T2", 20.0).await;
    seed_evidence(db, &v0_envelope(RUN_AWAITING, "pending", json!([])), 30.0).await;
}

async fn get(router: Router, uri: &str) -> (StatusCode, String) {
    let response = router
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("infallible router");
    let status = response.status();
    let body = to_bytes(response.into_body(), 1 << 22).await.expect("body");
    (
        status,
        String::from_utf8(body.to_vec()).expect("utf-8 page"),
    )
}

fn position(haystack: &str, needle: &str) -> usize {
    haystack
        .find(needle)
        .unwrap_or_else(|| panic!("{needle} not found in page"))
}

/// Local thousands-grouping for parity assertions (SALSA-3-22 renders
/// token counts grouped); the crate's presentation helpers are private.
fn grouped(value: i64) -> String {
    let digits = value.abs().to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    if value < 0 { format!("-{out}") } else { out }
}

// ---------------------------------------------------------------------
// Rendered-page parity with the library the dashboard consumes.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn index_serves_counts_and_rows_from_the_same_snapshot() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, page) = get(db.dashboard_router(), "/").await;
            assert_eq!(status, StatusCode::OK);

            // Header counts match the library's unfiltered list (including
            // the zero case), on the same page as the rows.
            let listing = RunsStore::new(db.writer.clone())
                .list(&RunsFilter::default())
                .await
                .expect("library list");
            assert_eq!(listing.len(), 3);
            assert!(page.contains("in-flight: 1"), "{page}");
            assert!(page.contains("awaiting-ratification: 1"), "{page}");
            assert!(page.contains("escalated: 0"), "{page}");
            assert!(page.contains("terminal: 1"), "{page}");

            // Rows render in the library's order: most recent first.
            let awaiting = position(&page, RUN_AWAITING);
            let in_flight = position(&page, RUN_IN_FLIGHT);
            let terminal = position(&page, RUN_TERMINAL);
            assert!(
                awaiting < in_flight && in_flight < terminal,
                "rows must render most-recent-first"
            );

            // Library parity for a rendered row's fields.
            let terminal_row = listing
                .iter()
                .find(|summary| summary.request_id == RUN_TERMINAL)
                .expect("terminal run listed");
            assert!(page.contains(terminal_row.sub_status.label()));
            assert!(page.contains(terminal_row.queue.as_str()));
            assert!(page.contains(&terminal_row.ticket_path));
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn filtered_view_keeps_full_header_counts_from_one_list() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, page) = get(db.dashboard_router(), "/?queue=terminal").await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains(RUN_TERMINAL));
            assert!(!page.contains(RUN_IN_FLIGHT), "filtered out");
            assert!(!page.contains(RUN_AWAITING), "filtered out");
            // The header still counts every queue — same single snapshot.
            assert!(page.contains("in-flight: 1"), "{page}");
            assert!(page.contains("awaiting-ratification: 1"), "{page}");
            assert!(page.contains("escalated: 0"), "{page}");
            assert!(page.contains("terminal: 1"), "{page}");

            // An empty filtered view renders the empty state, counts intact.
            let (status, page) = get(db.dashboard_router(), "/?queue=escalated").await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains("No runs in this view."));
            assert!(page.contains("terminal: 1"), "{page}");
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn detail_page_matches_the_library_show() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, page) = get(db.dashboard_router(), &format!("/runs/{RUN_TERMINAL}")).await;
            assert_eq!(status, StatusCode::OK);

            let detail = RunsStore::new(db.writer.clone())
                .show(RUN_TERMINAL)
                .await
                .expect("library show")
                .expect("terminal run exists");
            assert!(page.contains(RUN_TERMINAL));
            assert!(page.contains(detail.summary.sub_status.label()));
            assert!(page.contains(detail.summary.queue.as_str()));
            // The stage event renders with its library-provided fields
            // (SALSA-3-22: timeline entry marker instead of the old
            // "stage — <at>" header; presentation-only change).
            assert!(page.contains("event event-stage"), "stage event: {page}");
            assert!(page.contains(STAGE_IMPLEMENT), "{page}");
            assert!(page.contains("pass"), "{page}");
            // Request spend total is the library aggregate (two
            // attribution rows: 1.25 + 0.50); SALSA-3-22 renders the
            // two-decimal cost with a `$` prefix and groups token counts.
            assert!(
                page.contains(&format!("{:.2}", detail.spend.cost_usd)),
                "{page}"
            );
            assert!(page.contains(&grouped(detail.spend.input_tokens)));
            // All four queue-depth counts are on the detail page too.
            assert!(page.contains("in-flight: 1"), "{page}");
            assert!(page.contains("awaiting-ratification: 1"), "{page}");
            assert!(page.contains("escalated: 0"), "{page}");
            assert!(page.contains("terminal: 1"), "{page}");
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn unknown_but_well_formed_run_id_is_404() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let absent = Uuid::now_v7();
            let (status, page) = get(db.dashboard_router(), &format!("/runs/{absent}")).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert!(page.contains("run not found"));
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn index_links_resolve_to_the_matching_detail_page() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, index) = get(db.dashboard_router(), "/").await;
            assert_eq!(status, StatusCode::OK);

            // Every fixture row renders the detail URL for its exact id.
            for id in [RUN_TERMINAL, RUN_IN_FLIGHT, RUN_AWAITING] {
                let needle = format!("href=\"/runs/{id}\"");
                assert!(index.contains(&needle), "row link for {id}: {index}");
            }
            let start = position(&index, "href=\"/runs/") + "href=\"".len();
            let end = index[start..].find('"').expect("closing quote") + start;
            let first_href = &index[start..end];

            // Follow it through the same router: the page it serves is the
            // detail of that run.
            let (status, detail) = get(db.dashboard_router(), first_href).await;
            assert_eq!(status, StatusCode::OK);
            let linked_id = first_href.strip_prefix("/runs/").expect("run link");
            assert!(detail.contains(linked_id), "{detail}");
            assert!(detail.contains("Timeline"), "{detail}");
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn spend_page_matches_the_library_report() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, page) = get(db.dashboard_router(), "/spend").await;
            assert_eq!(status, StatusCode::OK);

            let report = RunsStore::new(db.writer.clone())
                .spend()
                .await
                .expect("library spend");
            assert_eq!(report.groups.len(), 1, "one ticket group (unknown)");
            let group = &report.groups[0];
            assert!(page.contains(&group.ticket_path));
            assert!(page.contains(&format!("{:.2}", group.totals.cost_usd)));
            assert!(page.contains(&format!("{:.2}", report.total.cost_usd)));
            // SALSA-3-22 groups token counts with thousands separators.
            assert!(page.contains(&grouped(group.totals.input_tokens)));
            assert!(page.contains(RUN_TERMINAL), "per-request subtotal row");
            // All four queue-depth counts are on the spend page too.
            assert!(page.contains("in-flight: 1"), "{page}");
            assert!(page.contains("awaiting-ratification: 1"), "{page}");
            assert!(page.contains("escalated: 0"), "{page}");
            assert!(page.contains("terminal: 1"), "{page}");
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// Read-only enforcement: PostgreSQL itself rejects writes on the
// dashboard's pool while the plain writer pool accepts the same statement.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn dashboard_pool_cannot_write_while_the_writer_pool_can() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let insert = "INSERT INTO model_gateway_attribution (request_id, stage_id, \
                          provider, model, input_tokens, cached_input_tokens, output_tokens, \
                          cost_usd, accounting_class, routing_table_version) \
                          VALUES ('probe', 'probe', 'p', 'm', 1, NULL, 1, 0.01, \
                          'gateway-metered', 'v0')";

            let read_only = read_only_pool(&db.writer_url).expect("parseable URL");
            let error = sqlx::raw_sql(insert)
                .execute(&read_only)
                .await
                .expect_err("the dashboard pool must reject writes");
            assert!(
                error.to_string().contains("read-only transaction"),
                "PostgreSQL rejects the write at the session level: {error}"
            );

            // Same credential, plain pool: the statement succeeds — the
            // enforcement is the session option, not the role.
            sqlx::raw_sql(insert)
                .execute(&db.writer)
                .await
                .expect("the plain writer pool accepts the same statement");
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// Artifact serving: stored bytes by digest through the real router.
// ---------------------------------------------------------------------

/// Inserts one artifact row (test-only write through the writer role,
/// which holds INSERT on `artifacts`).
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
    .expect("seed: insert artifact row");
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn artifact_route_serves_stored_bytes_with_inline_text_content_type() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let digest = format!("sha256:{}", "a".repeat(64));
            let content = b"# Plan\n\nConverged after 2 iterations.\n";
            seed_artifact(&db, &digest, content, "text/markdown").await;

            let response = db
                .dashboard_router()
                .oneshot(
                    Request::get(format!("/artifacts/{digest}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .expect("infallible router");
            assert_eq!(response.status(), StatusCode::OK);
            // Markdown is normalized to inline-displayable plain text.
            assert_eq!(
                response
                    .headers()
                    .get("content-type")
                    .expect("content-type header"),
                "text/plain; charset=utf-8"
            );
            assert_eq!(
                response
                    .headers()
                    .get("x-content-type-options")
                    .expect("nosniff header"),
                "nosniff"
            );
            let body = to_bytes(response.into_body(), 1 << 22).await.expect("body");
            assert_eq!(&body[..], content);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn artifact_route_answers_404_for_missing_and_malformed_digests() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // Well-formed but absent digest: 404 with the plain message.
            let absent = format!("sha256:{}", "b".repeat(64));
            let (status, body) = get(db.dashboard_router(), &format!("/artifacts/{absent}")).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert!(body.contains("artifact not found"));

            // Malformed parameter: 404 before any store access.
            let (status, body) = get(db.dashboard_router(), "/artifacts/not-a-digest").await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            assert!(body.contains("not an artifact digest"));
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// SALSA-3-41: live stage heartbeat and operation timeline against real
// attribution and execution-operation rows.
// ---------------------------------------------------------------------

/// A second in-flight run so the heartbeat read is exercised as one
/// batched query across multiple open runs on a single page render.
const RUN_IN_FLIGHT2: &str = "44444444-4444-7444-8444-444444444444";
const STAGE_OPEN: &str = "019b0000-0000-7000-8000-0000000000d2";

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn heartbeat_renders_from_attribution_rows_for_open_runs_only() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            // Second open run with two attributed calls (recorded now).
            seed_intake(&db, RUN_IN_FLIGHT2, "T2", 40.0).await;
            seed_attribution(&db, RUN_IN_FLIGHT2, STAGE_OPEN, 1000, 200, 1.25).await;
            seed_attribution(&db, RUN_IN_FLIGHT2, STAGE_OPEN, 500, 100, 0.50).await;

            let (status, page) = get(db.dashboard_router(), "/").await;
            assert_eq!(status, StatusCode::OK);
            // The run with attribution: call count, spend, active badge.
            assert!(page.contains("2 calls · $1.75"), "{page}");
            assert!(page.contains(">active just now</span>"), "{page}");
            // The open run with zero attribution rows is `starting`.
            assert!(page.contains(">starting</span>"), "{page}");
            // Exactly the two in-flight rows grew a heartbeat: the
            // terminal run keeps its final rendering even though it has
            // attribution rows, and the awaiting run renders none.
            assert_eq!(page.matches("class=\"heartbeat\"").count(), 2, "{page}");

            // Detail page: the open stage's heartbeat line with model,
            // calls, spend, and tokens.
            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT2}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                detail.contains("model test-model · 2 calls · $1.75 · 1,500 in / 300 out tokens"),
                "{detail}"
            );
            assert!(detail.contains(">active just now</span>"), "{detail}");

            // Terminal detail page renders no heartbeat line at all.
            let (status, terminal) =
                get(db.dashboard_router(), &format!("/runs/{RUN_TERMINAL}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(!terminal.contains("class=\"heartbeat\""), "{terminal}");
        })
    })
    .await;
}

/// AC5: a new attribution row for a rendered in-flight run is a material
/// change — the `/progress.json` fingerprint for that run differs before
/// and after the insert, while an untouched run's fingerprint does not.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn progress_fingerprint_changes_when_an_attribution_row_lands() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;

            let fingerprints = |body: String| -> std::collections::HashMap<String, String> {
                let json: serde_json::Value =
                    serde_json::from_str(&body).expect("progress.json parses");
                json["runs"]
                    .as_array()
                    .expect("runs array")
                    .iter()
                    .map(|run| {
                        (
                            run["request_id"].as_str().expect("id").to_owned(),
                            run["fingerprint"].as_str().expect("fingerprint").to_owned(),
                        )
                    })
                    .collect()
            };

            let (status, body) = get(db.dashboard_router(), "/progress.json").await;
            assert_eq!(status, StatusCode::OK);
            let before = fingerprints(body);

            seed_attribution(&db, RUN_IN_FLIGHT, STAGE_OPEN, 10, 5, 0.01).await;

            let (status, body) = get(db.dashboard_router(), "/progress.json").await;
            assert_eq!(status, StatusCode::OK);
            let after = fingerprints(body);

            assert_ne!(
                before[RUN_IN_FLIGHT], after[RUN_IN_FLIGHT],
                "the first attributed call must change the run's fingerprint"
            );
            assert_eq!(
                before[RUN_TERMINAL], after[RUN_TERMINAL],
                "an untouched terminal run's fingerprint is stable"
            );
        })
    })
    .await;
}

/// MAMBO-5-10 AC4: durable `execution_operations` rows render as the
/// stage attempt history on the detail page — name, attempt, outcome,
/// attributed cost, and relative ages, in dispatch order — with an open
/// attempt honestly `in progress` and each row linking to the per-stage
/// inspection view; a run without operation rows keeps the existing
/// layout.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn detail_renders_the_stage_attempt_history_from_execution_operations() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            // The scratch schema gains the orchestration table the same
            // way crates/runs/tests/runs_postgres.rs does.
            sqlx::raw_sql(include_str!(
                "../../orchestration/migrations/0001_execution_state.sql"
            ))
            .execute(&db.migrate)
            .await
            .expect("apply the execution-state migration");
            sqlx::query(
                "INSERT INTO execution_operations \
                 (request_id, stage_name, attempt, stage_id, state, input_digest_set, \
                  stage_verdict, completion_disposition, created_at, completed_at) \
                 VALUES ($1::uuid, 'architect', 1, $2::uuid, 'completed', '[]'::jsonb, \
                         'pass', 'completed', to_timestamp($3), to_timestamp($4))",
            )
            .bind(RUN_IN_FLIGHT)
            .bind(STAGE_IMPLEMENT)
            .bind(EPOCH_BASE + 40.0)
            .bind(EPOCH_BASE + 50.0)
            .execute(&db.migrate)
            .await
            .expect("seed: completed operation row");
            sqlx::query(
                "INSERT INTO execution_operations \
                 (request_id, stage_name, attempt, stage_id, input_digest_set, created_at) \
                 VALUES ($1::uuid, 'builder', 1, $2::uuid, '[]'::jsonb, to_timestamp($3))",
            )
            .bind(RUN_IN_FLIGHT)
            .bind(STAGE_OPEN)
            .bind(EPOCH_BASE + 60.0)
            .execute(&db.migrate)
            .await
            .expect("seed: dispatched operation row");
            // Attributed spend for the completed attempt's stage id —
            // the history's per-attempt cost column (AC4).
            seed_attribution(&db, RUN_IN_FLIGHT, STAGE_IMPLEMENT, 800, 150, 1.25).await;

            let (status, page) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains("<h2>Stage attempts</h2>"), "{page}");
            // The hrefs are unique to the history rows (the banner above
            // also names the active stage, so bare names won't do).
            let architect = position(
                &page,
                &format!("/runs/{RUN_IN_FLIGHT}/stages/architect/attempts/1"),
            );
            let builder = position(
                &page,
                &format!("/runs/{RUN_IN_FLIGHT}/stages/builder/attempts/1"),
            );
            assert!(architect < builder, "dispatch order, earliest first");
            assert!(page.contains("attempt 1"), "{page}");
            assert!(page.contains("verdict-pass\">pass"), "{page}");
            assert!(page.contains("verdict-neutral\">in progress"), "{page}");
            assert!(page.contains("dispatched <span"), "{page}");
            assert!(page.contains("completed <span"), "{page}");
            assert!(page.contains("cost $1.25"), "attributed cost: {page}");
            assert!(page.contains("cost -"), "open attempt has no cost: {page}");
            assert!(
                page.contains(&format!(
                    "/runs/{RUN_IN_FLIGHT}/stages/architect/attempts/1"
                )),
                "each row links to the per-stage view: {page}"
            );

            // A run with no operation rows renders no attempt history.
            let (status, bare) = get(db.dashboard_router(), &format!("/runs/{RUN_TERMINAL}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(!bare.contains("<h2>Stage attempts</h2>"), "{bare}");
        })
    })
    .await;
}

/// MAMBO-5-10 AC1/AC2/AC3: the per-stage inspection route renders the
/// attempt's metadata, the transcript window, and the review artifacts
/// inline — prose as markdown, findings as the table — against real
/// orchestration, attribution, transcript, and artifact rows; unknown
/// attempts are 404.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn stage_view_renders_metadata_transcript_and_inline_review_artifacts() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            for sql in [
                include_str!("../../orchestration/migrations/0001_execution_state.sql"),
                include_str!("../../orchestration/migrations/0003_stage_transcripts.sql"),
            ] {
                sqlx::raw_sql(sql)
                    .execute(&db.migrate)
                    .await
                    .expect("apply the orchestration migrations");
            }
            // The review attempt: completed on hold, with both review
            // artifacts in its output digest set.
            let review_digest = format!("sha256:{}", "d".repeat(64));
            let findings_digest = format!("sha256:{}", "e".repeat(64));
            seed_artifact(
                &db,
                &review_digest,
                b"# Review\n\nOne boundary is unchecked:\n\n- `src/lib.rs` trusts the digest\n",
                "text/markdown",
            )
            .await;
            seed_artifact(
                &db,
                &findings_digest,
                br#"{"verdict":"HOLD","findings":[{"severity":"major","file":"src/lib.rs","message":"digest unchecked at the boundary"}]}"#,
                "application/json",
            )
            .await;
            sqlx::query(
                "INSERT INTO execution_operations \
                 (request_id, stage_name, attempt, stage_id, state, input_digest_set, \
                  output_digest_set, stage_verdict, completion_disposition, created_at, \
                  completed_at) \
                 VALUES ($1::uuid, 'review', 1, $2::uuid, 'completed', '[]'::jsonb, \
                         $3::jsonb, 'hold', 'completed', to_timestamp($4), to_timestamp($5))",
            )
            .bind(RUN_IN_FLIGHT)
            .bind(STAGE_IMPLEMENT)
            .bind(format!(
                r#"[{{"name":"review.v1","digest":"{review_digest}"}},{{"name":"review-findings.v1","digest":"{findings_digest}"}}]"#
            ))
            .bind(EPOCH_BASE + 40.0)
            .bind(EPOCH_BASE + 70.0)
            .execute(&db.migrate)
            .await
            .expect("seed: completed review operation row");
            seed_attribution(&db, RUN_IN_FLIGHT, STAGE_IMPLEMENT, 900, 120, 2.50).await;
            sqlx::query(
                "INSERT INTO stage_transcripts (request_id, stage_id, seq, content) \
                 VALUES ($1, $2, 0, $3)",
            )
            .bind(RUN_IN_FLIGHT)
            .bind(STAGE_IMPLEMENT)
            .bind(r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Reviewing the diff."}]}}"#)
            .execute(&db.writer)
            .await
            .expect("seed: transcript chunk");

            // The run detail's pipeline chip links here (AC1).
            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT}")).await;
            assert_eq!(status, StatusCode::OK);
            let href = format!("/runs/{RUN_IN_FLIGHT}/stages/review/attempts/1");
            assert!(detail.contains(&href), "chip/history link: {detail}");

            let (status, page) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::OK);
            // AC2: metadata from the operation row.
            assert!(page.contains("<th>kind</th><td>probabilistic</td>"), "{page}");
            assert!(page.contains("<th>harness</th><td>codex</td>"), "{page}");
            assert!(page.contains("attempt 1"), "{page}");
            assert!(page.contains("verdict-hold\">hold"), "{page}");
            assert!(page.contains("$2.50"), "attributed cost: {page}");
            assert!(page.contains(STAGE_IMPLEMENT), "stage id shown: {page}");
            // AC3: the transcript window.
            assert!(page.contains("Reviewing the diff."), "{page}");
            // AC1: review prose inline as markdown, findings as a table.
            assert!(page.contains("<h3>Review</h3>"), "markdown: {page}");
            assert!(
                page.contains("<code>src/lib.rs</code> trusts the digest"),
                "inline code spans render: {page}"
            );
            assert!(page.contains("verdict-hold\">HOLD"), "{page}");
            assert!(
                page.contains("<td>digest unchecked at the boundary</td>"),
                "findings table: {page}"
            );
            assert!(
                page.contains(&format!("/artifacts/{review_digest}")),
                "artifacts keep their digest links: {page}"
            );

            // Unknown attempt and unknown stage are honest 404s.
            for bad in [
                format!("/runs/{RUN_IN_FLIGHT}/stages/review/attempts/2"),
                format!("/runs/{RUN_IN_FLIGHT}/stages/code/attempts/1"),
            ] {
                let (status, _) = get(db.dashboard_router(), &bad).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{bad} must be 404");
            }
        })
    })
    .await;
}

/// SALSA-3-42 AC5: the transcript route renders tail-first bounded
/// output for a fixture transcript — assistant text as text, tool use
/// summarized one per line, raw JSON behind `<details>`, unparseable
/// lines raw — auto-refreshes only while the stage is open, and is
/// reachable from the run detail page.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn transcript_page_renders_the_tail_and_is_linked_from_the_detail_page() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            // The scratch schema gains the orchestration tables the same
            // way the operation-timeline test does.
            for sql in [
                include_str!("../../orchestration/migrations/0001_execution_state.sql"),
                include_str!("../../orchestration/migrations/0003_stage_transcripts.sql"),
            ] {
                sqlx::raw_sql(sql)
                    .execute(&db.migrate)
                    .await
                    .expect("apply the orchestration migrations");
            }
            sqlx::query(
                "INSERT INTO execution_operations \
                 (request_id, stage_name, attempt, stage_id, input_digest_set, created_at) \
                 VALUES ($1::uuid, 'code', 1, $2::uuid, '[]'::jsonb, to_timestamp($3))",
            )
            .bind(RUN_IN_FLIGHT)
            .bind(STAGE_OPEN)
            .bind(EPOCH_BASE + 60.0)
            .execute(&db.migrate)
            .await
            .expect("seed: open operation row");
            // The fixture tail: every line class from §2.5 — assistant
            // text, a tool_use line, a Codex event, and an unparseable
            // raw line — written through the writer role's INSERT grant
            // (the stage runner's own path).
            let chunks = [
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Reading the ticket."}]}}"#,
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"cargo test\ncargo fmt"}}]}}"#,
                "plain unparseable progress line",
                r#"{"id":"9","msg":{"type":"agent_message","message":"Newest assistant line."}}"#,
            ];
            for (seq, content) in chunks.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO stage_transcripts (request_id, stage_id, seq, content) \
                     VALUES ($1, $2, $3, $4)",
                )
                .bind(RUN_IN_FLIGHT)
                .bind(STAGE_OPEN)
                .bind(i64::try_from(seq).unwrap())
                .bind(content)
                .execute(&db.writer)
                .await
                .expect("seed: transcript chunk");
            }

            // Reachable from the run detail page, marked live while open.
            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(detail.contains("<h2>Agent transcripts</h2>"), "{detail}");
            let href = format!("/runs/{RUN_IN_FLIGHT}/stages/{STAGE_OPEN}/transcript");
            assert!(detail.contains(&href), "{detail}");
            assert!(detail.contains("4 chunk(s)"), "{detail}");

            // The tail page: newest line first, every class rendered.
            let (status, page) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                page.contains(r#"<meta http-equiv="refresh""#),
                "auto-refresh while the stage is open: {page}"
            );
            assert!(page.contains("Newest assistant line."), "{page}");
            // One line per tool use: the summary stops at the first input
            // line (the full raw JSON stays behind <details>).
            assert!(
                page.contains("Bash: cargo test</p>"),
                "tool summary: {page}"
            );
            assert!(
                page.contains("plain unparseable progress line"),
                "unparseable lines render raw: {page}"
            );
            assert!(page.contains("Reading the ticket."), "{page}");
            assert!(page.contains("<details"), "raw JSON behind details: {page}");
            let newest = position(&page, "Newest assistant line.");
            let raw = position(&page, "plain unparseable progress line");
            let oldest = position(&page, "Reading the ticket.");
            assert!(newest < raw && raw < oldest, "tail-first ordering");

            // Closing the stage stops the auto-refresh.
            sqlx::query(
                "UPDATE execution_operations SET state = 'completed', \
                 completed_at = to_timestamp($1), stage_verdict = 'pass', \
                 completion_disposition = 'completed' \
                 WHERE request_id = $2::uuid AND stage_id = $3::uuid",
            )
            .bind(EPOCH_BASE + 90.0)
            .bind(RUN_IN_FLIGHT)
            .bind(STAGE_OPEN)
            .execute(&db.migrate)
            .await
            .expect("seed: close the stage");
            let (status, closed) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                !closed.contains(r#"<meta http-equiv="refresh""#),
                "no auto-refresh once the stage closed: {closed}"
            );
            assert!(closed.contains("closed"), "{closed}");

            // Unknown pairs and malformed ids are 404s.
            let (status, _) = get(
                db.dashboard_router(),
                &format!("/runs/{RUN_IN_FLIGHT}/stages/{STAGE_IMPLEMENT}/transcript"),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
            let (status, _) = get(
                db.dashboard_router(),
                &format!("/runs/{RUN_IN_FLIGHT}/stages/not-a-uuid/transcript"),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND);

            // A run without transcript rows keeps the existing layout.
            let (status, bare) = get(db.dashboard_router(), &format!("/runs/{RUN_TERMINAL}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(!bare.contains("Agent transcripts"), "{bare}");
        })
    })
    .await;
}

/// SALSA-3-42: a schema without the transcript tables (every other test
/// in this file) renders the detail page unchanged and 404s the
/// transcript route — the capability probe takes the empty path instead
/// of erroring.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn transcript_surface_degrades_cleanly_without_the_tables() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(!detail.contains("Agent transcripts"), "{detail}");
            let (status, _) = get(
                db.dashboard_router(),
                &format!("/runs/{RUN_IN_FLIGHT}/stages/{STAGE_OPEN}/transcript"),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        })
    })
    .await;
}
