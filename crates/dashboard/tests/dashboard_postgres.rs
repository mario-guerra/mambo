//! Disposable-PostgreSQL conformance for the SALSA-3-19 dashboard: rendered
//! pages against real rows, parity with the `runs` library the pages
//! consume, the same-instant snapshot (header counts and filtered rows from
//! one `list`), link-correctness through the real router, and the
//! PostgreSQL-enforced read-only session.
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06,
//! `crates/runs/tests/runs_postgres.rs` precedent) every test provisions
//! its own scratch database from `MAMBO_TEST_ADMIN_DATABASE_URL`, applies
//! the migrations via `MAMBO_TEST_MIGRATE_DATABASE_URL`, exercises the
//! dashboard through its production `read_only_pool` over
//! `MAMBO_TEST_WRITER_DATABASE_URL`, then drops the database and asserts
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
// Disposable scratch-database harness (MAMBO_TEST_*_DATABASE_URL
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
        "mambo_dashboard_{}_{}",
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

/// MAMBO-8-01: the floor's segmented control is where the snapshot's
/// per-state tallies live (the mockup's nav carries no queue pills).
/// `label` is the control's own word; the count is the rendered figure.
fn segment_count(page: &str, label: &str) -> usize {
    let needle = format!(">{label}<span class=\"n\">");
    let figure = page
        .split(&needle)
        .nth(1)
        .unwrap_or_else(|| panic!("the floor renders no `{label}` filter: {page}"))
        .split('<')
        .next()
        .unwrap_or_default()
        .to_owned();
    figure
        .parse()
        .unwrap_or_else(|_| panic!("`{label}` counts `{figure}`, which is not a number"))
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn index_serves_counts_and_rows_from_the_same_snapshot() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, page) = get(db.dashboard_router(), "/runs").await;
            assert_eq!(status, StatusCode::OK);

            // Header counts match the library's unfiltered list (including
            // the zero case), on the same page as the rows.
            let listing = RunsStore::new(db.writer.clone())
                .list(&RunsFilter::default())
                .await
                .expect("library list");
            assert_eq!(listing.len(), 3);
            // The filter tallies come from that one snapshot, and they
            // add up to it (D9: reconciled states, same source as the
            // rows they count).
            assert_eq!(segment_count(&page, "All"), listing.len());
            assert_eq!(
                segment_count(&page, "In flight")
                    + segment_count(&page, "Your move")
                    + segment_count(&page, "Merged")
                    + segment_count(&page, "Terminal"),
                listing.len(),
                "{page}"
            );
            assert_eq!(segment_count(&page, "Terminal"), 1, "{page}");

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

/// MAMBO-8-01 (D9): the filter control counts exactly the rows it
/// renders — a tally may never contradict the listing beside it — while
/// the owed-action figure keeps reading the whole snapshot, so the
/// operator can still see what is owed from inside any filter.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn filtered_view_counts_exactly_the_rows_it_renders() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, page) = get(db.dashboard_router(), "/runs?queue=terminal").await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains(RUN_TERMINAL));
            assert!(!page.contains(RUN_IN_FLIGHT), "filtered out");
            assert!(!page.contains(RUN_AWAITING), "filtered out");
            assert_eq!(segment_count(&page, "All"), 1, "{page}");
            assert_eq!(segment_count(&page, "Terminal"), 1, "{page}");
            // The owed-action figure is the snapshot's, not this view's.
            assert!(page.contains("1 pipelines owe you a move"), "{page}");

            // An empty filtered view renders the empty state and says so
            // in its counts rather than borrowing another view's.
            let (status, page) = get(db.dashboard_router(), "/runs?queue=escalated").await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains("No runs in this view."));
            assert_eq!(segment_count(&page, "All"), 0, "{page}");
            assert_eq!(segment_count(&page, "Terminal"), 0, "{page}");
            assert!(page.contains("1 pipelines owe you a move"), "{page}");
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
            assert!(page.contains("data-kind=\"stage\""), "stage event: {page}");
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
            // MAMBO-8-01 (B4): the run page wears the mockup's
            // instrument nav — the factory spend readout, the chain
            // pill, the theme control — in place of the queue-depth
            // pills, which stay on the routes that always carried them.
            assert!(page.contains("class=\"spend\""), "{page}");
            assert!(page.contains("class=\"chain-pill"), "{page}");
            assert!(!page.contains("awaiting-ratification: 1"), "{page}");
            let (status, spend) = get(db.dashboard_router(), "/spend").await;
            assert_eq!(status, StatusCode::OK);
            assert!(spend.contains("in-flight: 1"), "{spend}");
            assert!(spend.contains("awaiting-ratification: 1"), "{spend}");
            assert!(spend.contains("escalated: 0"), "{spend}");
            assert!(spend.contains("terminal: 1"), "{spend}");
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn index_links_resolve_to_the_matching_detail_page() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, index) = get(db.dashboard_router(), "/runs").await;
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn heartbeat_renders_from_attribution_rows_for_open_runs_only() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            // Second open run with two attributed calls (recorded now).
            seed_intake(&db, RUN_IN_FLIGHT2, "T2", 40.0).await;
            seed_attribution(&db, RUN_IN_FLIGHT2, STAGE_OPEN, 1000, 200, 1.25).await;
            seed_attribution(&db, RUN_IN_FLIGHT2, STAGE_OPEN, 500, 100, 0.50).await;

            let (status, page) = get(db.dashboard_router(), "/runs").await;
            assert_eq!(status, StatusCode::OK);
            // The run with attribution: call count, spend, active badge.
            // MAMBO-8-01 (D1/B5): the floor row carries one state word;
            // its liveness reads from the pill's own title, so the row
            // never shows two badges telling different stories.
            assert!(page.contains("2 calls · $1.75"), "{page}");
            assert!(page.contains("· active just now"), "{page}");
            // The open run with zero attribution rows is `starting`.
            assert!(page.contains("· starting"), "{page}");
            // Exactly the two in-flight rows grew a heartbeat: the
            // terminal run keeps its final rendering even though it has
            // attribution rows, and the awaiting run renders none.
            assert_eq!(
                page.matches("· active just now").count() + page.matches("· starting").count(),
                2,
                "{page}"
            );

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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
            assert!(
                page.contains("<span class=\"micro\">Stage attempts</span>"),
                "{page}"
            );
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
            assert!(page.contains("pill pass\">PASS"), "{page}");
            assert!(page.contains(">IN PROGRESS</span>"), "{page}");
            assert!(
                page.contains("<span class=\"fact\">dispatched <b"),
                "{page}"
            );
            assert!(page.contains("completed <b"), "{page}");
            assert!(page.contains("cost <b>$1.25"), "attributed cost: {page}");
            assert!(
                page.contains("cost <b>-"),
                "open attempt has no cost: {page}"
            );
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
            assert!(page.contains("pill hold\">hold"), "{page}");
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
            assert!(page.contains("pill hold\">HOLD"), "{page}");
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
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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
            let href = format!("/runs/{RUN_IN_FLIGHT}/stages/{STAGE_OPEN}/transcript");
            assert!(detail.contains(&href), "{detail}");
            // MAMBO-8-01 D4: the transcript is reachable through a real
            // link affordance — its own row when no attempt claims it,
            // otherwise the attempt's own button. Never static text.
            assert!(
                detail.contains("class=\"trow\"") || detail.contains(">Show transcript</a>"),
                "the transcript link reads as a link: {detail}"
            );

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

/// MAMBO-6-01: planning-plane transcript rows — written by the gateway
/// tee with no `execution_operations` row at all — surface through the
/// existing transcript UI: the unified run page lists the link and the
/// per-stage transcript drill-down renders the labeled request/response
/// rows, open (still refreshing) since no operation row can close them.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn planning_stage_transcripts_render_without_an_operation_row() {
    const STAGE_PLANNING: &str = "019b0000-0000-7000-8000-0000000000d9";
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
            // The planning tee's row shape: labeled request/response
            // blocks in monotonic seq order, keyed by the planning
            // stage's UUID — deliberately no execution_operations row.
            let chunks = [
                "[architect gateway request 1]\nDraft the plan for src/lib.rs",
                "[architect gateway response 1]\nHere is the plan outline.",
            ];
            for (seq, content) in chunks.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO stage_transcripts (request_id, stage_id, seq, content) \
                     VALUES ($1, $2, $3, $4)",
                )
                .bind(RUN_IN_FLIGHT)
                .bind(STAGE_PLANNING)
                .bind(i64::try_from(seq).unwrap())
                .bind(*content)
                .execute(&db.writer)
                .await
                .expect("seed: planning transcript chunk");
            }

            // The unified run page lists the planning transcript link.
            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                detail.contains("<span class=\"micro\">Agent transcripts</span>"),
                "{detail}"
            );
            let href = format!("/runs/{RUN_IN_FLIGHT}/stages/{STAGE_PLANNING}/transcript");
            assert!(detail.contains(&href), "{detail}");
            assert!(detail.contains("2 chunk(s)"), "{detail}");

            // The drill-down renders both rows, labeled per direction,
            // and keeps refreshing (no operation row can close it).
            let (status, page) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                page.contains("[architect gateway request 1]"),
                "the request row renders labeled: {page}"
            );
            assert!(
                page.contains("Draft the plan for src/lib.rs"),
                "the request body renders: {page}"
            );
            assert!(
                page.contains("[architect gateway response 1]"),
                "the response row renders labeled: {page}"
            );
            assert!(
                page.contains("Here is the plan outline."),
                "the response body renders: {page}"
            );
            assert!(
                page.contains(r#"<meta http-equiv="refresh""#),
                "a planning transcript keeps the live window open: {page}"
            );
        })
    })
    .await;
}

/// SALSA-3-42: a schema without the transcript tables (every other test
/// in this file) renders the detail page unchanged and 404s the
/// transcript route — the capability probe takes the empty path instead
/// of erroring.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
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

/// MAMBO-8163-02-F3: the transcript JSON route pages incrementally by
/// `?after_seq=` — 250 seeded chunks page as 200 + 50, the cursor is the
/// page's highest `seq`, the tail page echoes the cursor, and
/// `stage_closed` follows the stage's terminal marker rather than the
/// page's fullness. Every pre-existing response key is preserved
/// alongside the runtime, container identity, and pre-classified lines.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn transcript_json_route_pages_250_chunks_by_cursor() {
    const RUN: &str = "d1000000-0000-7000-8000-000000000001";
    const STAGE: &str = "019b0000-0000-7000-8000-0000000000f1";
    in_scratch_database(|db| {
        Box::pin(async move {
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
            .bind(RUN)
            .bind(STAGE)
            .bind(EPOCH_BASE)
            .execute(&db.migrate)
            .await
            .expect("seed: open operation row");

            // 250 chunks, each a one-line assistant narration the display
            // classifier turns into a `text` line.
            sqlx::query(
                "INSERT INTO stage_transcripts (request_id, stage_id, seq, content) \
                 SELECT $1, $2, g, format('{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"chunk %s\"}]}}', g) \
                 FROM generate_series(0, 249) AS g",
            )
            .bind(RUN)
            .bind(STAGE)
            .execute(&db.writer)
            .await
            .expect("seed: 250 transcript chunks");

            let href = format!("/api/runs/{RUN}/transcript/{STAGE}.json");
            let container = format!("mambo-plane-a-{RUN}-{STAGE}");
            let proxy = format!("mambo-plane-a-proxy-{RUN}-{STAGE}");

            // Page 1: the first 200 chunks, oldest first.
            let (status, body) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let page: serde_json::Value = serde_json::from_str(&body).expect("transcript json");
            let chunks = page["chunks"].as_array().expect("chunks");
            assert_eq!(chunks.len(), 200, "page 1 is the bounded 200-chunk page");
            assert_eq!(chunks[0]["seq"], 0, "oldest first: {body}");
            assert_eq!(chunks[199]["seq"], 199);
            assert!(
                chunks[0]["content"]
                    .as_str()
                    .expect("chunk content")
                    .contains("chunk 0")
            );
            assert_eq!(page["next_seq"], 199, "row 200's seq is the cursor: {body}");
            assert_eq!(page["total_chunks"], 250);
            assert_eq!(page["stage_closed"], false);
            assert_eq!(page["open"], true);
            assert_eq!(page["runtime"], "sandbox");
            assert_eq!(page["container_name"], container.as_str());
            assert_eq!(page["proxy_container_name"], proxy.as_str());
            // Every pre-existing response key is preserved.
            assert_eq!(page["request_id"], RUN);
            assert_eq!(page["stage_id"], STAGE);
            assert_eq!(page["stage_name"], "code");
            assert_eq!(page["attempt"], 1);
            assert_eq!(
                page["full_url"],
                format!("/runs/{RUN}/stages/{STAGE}/transcript")
            );
            // The pre-classified display lines carry their chunk's seq.
            let lines = page["lines"].as_array().expect("lines");
            assert_eq!(lines.len(), 200);
            assert_eq!(lines[0]["seq"], 0);
            assert_eq!(lines[0]["kind"], "text");
            assert_eq!(lines[0]["text"], "chunk 0");
            assert_eq!(lines[199]["seq"], 199);
            assert_eq!(lines[199]["text"], "chunk 199");

            // The client's existing suffix-less URL addresses the same stage.
            let (status, bare_body) = get(
                db.dashboard_router(),
                &format!("/api/runs/{RUN}/transcript/{STAGE}"),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{bare_body}");
            let bare: serde_json::Value = serde_json::from_str(&bare_body).expect("transcript json");
            assert_eq!(bare, page, "both URL forms serve the same page");

            // Page 2: the remaining 50, cursor carried forward.
            let (status, body) = get(db.dashboard_router(), &format!("{href}?after_seq=199")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let page: serde_json::Value = serde_json::from_str(&body).expect("transcript json");
            let chunks = page["chunks"].as_array().expect("chunks");
            assert_eq!(chunks.len(), 50, "250 - 200 remaining: {body}");
            assert_eq!(chunks[0]["seq"], 200);
            assert_eq!(chunks[49]["seq"], 249);
            assert_eq!(page["next_seq"], 249);
            assert_eq!(
                page["total_chunks"], 250,
                "the stage total does not shrink with the cursor: {body}"
            );
            assert_eq!(page["stage_closed"], false);

            // The tail page echoes the cursor it was given.
            let (status, body) = get(db.dashboard_router(), &format!("{href}?after_seq=249")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let page: serde_json::Value = serde_json::from_str(&body).expect("transcript json");
            assert!(page["chunks"].as_array().expect("chunks").is_empty());
            assert!(page["lines"].as_array().expect("lines").is_empty());
            assert_eq!(
                page["next_seq"], 249,
                "the tail page echoes the cursor: {body}"
            );

            // Closing the stage flips the terminal marker, not the page.
            sqlx::query(
                "UPDATE execution_operations SET state = 'completed', \
                 completed_at = to_timestamp($1), stage_verdict = 'pass', \
                 completion_disposition = 'completed' \
                 WHERE request_id = $2::uuid AND stage_id = $3::uuid",
            )
            .bind(EPOCH_BASE + 90.0)
            .bind(RUN)
            .bind(STAGE)
            .execute(&db.migrate)
            .await
            .expect("seed: close the stage");
            let (status, body) = get(db.dashboard_router(), &format!("{href}?after_seq=249")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let page: serde_json::Value = serde_json::from_str(&body).expect("transcript json");
            assert_eq!(
                page["stage_closed"], true,
                "a completed stage is closed: {body}"
            );
            assert_eq!(page["open"], false);
            let (status, body) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let page: serde_json::Value = serde_json::from_str(&body).expect("transcript json");
            assert_eq!(page["chunks"].as_array().expect("chunks").len(), 200);
            assert_eq!(page["stage_closed"], true);
        })
    })
    .await;
}

/// MAMBO-8163-02-F3: a planning-plane transcript (no
/// `execution_operations` row) reports the engine runtime, the model
/// gateway container and no proxy — and still pages to a cursor-echoing
/// tail page rather than 404ing once the window is past the last chunk.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn transcript_json_route_reports_the_engine_runtime_for_planning_stages() {
    const RUN: &str = "d1000000-0000-7000-8000-000000000002";
    const STAGE: &str = "019b0000-0000-7000-8000-0000000000f2";
    in_scratch_database(|db| {
        Box::pin(async move {
            for sql in [
                include_str!("../../orchestration/migrations/0001_execution_state.sql"),
                include_str!("../../orchestration/migrations/0003_stage_transcripts.sql"),
            ] {
                sqlx::raw_sql(sql)
                    .execute(&db.migrate)
                    .await
                    .expect("apply the orchestration migrations");
            }
            let chunks = [
                "[architect gateway request 1]\nDraft the plan for src/lib.rs",
                "[architect gateway response 1]\nHere is the plan outline.",
            ];
            for (seq, content) in chunks.iter().enumerate() {
                sqlx::query(
                    "INSERT INTO stage_transcripts (request_id, stage_id, seq, content) \
                     VALUES ($1, $2, $3, $4)",
                )
                .bind(RUN)
                .bind(STAGE)
                .bind(i64::try_from(seq).unwrap())
                .bind(*content)
                .execute(&db.writer)
                .await
                .expect("seed: planning transcript chunk");
            }

            let href = format!("/api/runs/{RUN}/transcript/{STAGE}.json");
            let (status, body) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let page: serde_json::Value = serde_json::from_str(&body).expect("transcript json");
            assert_eq!(page["runtime"], "engine");
            assert_eq!(page["container_name"], "mambo-engine (model-gateway)");
            assert!(
                page["proxy_container_name"].is_null(),
                "the engine has no proxy twin: {body}"
            );
            assert_eq!(page["stage_name"], "stage");
            assert_eq!(page["attempt"], 0);
            assert_eq!(page["stage_closed"], false);
            assert_eq!(page["open"], true);
            assert_eq!(page["total_chunks"], 2);
            assert_eq!(page["next_seq"], 1);
            let lines = page["lines"].as_array().expect("lines");
            assert_eq!(lines.len(), 4, "two source lines per chunk: {body}");
            assert_eq!(lines[0]["seq"], 0);
            assert_eq!(lines[0]["text"], "[architect gateway request 1]");
            assert_eq!(lines[1]["seq"], 0);
            assert_eq!(lines[1]["text"], "Draft the plan for src/lib.rs");
            assert_eq!(lines[2]["seq"], 1);
            assert_eq!(lines[3]["seq"], 1);
            assert_eq!(lines[0]["kind"], "raw");

            // Paging past the last chunk still answers, echoing the cursor.
            let (status, body) = get(db.dashboard_router(), &format!("{href}?after_seq=1")).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            let page: serde_json::Value = serde_json::from_str(&body).expect("transcript json");
            assert!(page["chunks"].as_array().expect("chunks").is_empty());
            assert_eq!(page["next_seq"], 1);
        })
    })
    .await;
}

/// MAMBO-8163-02-F3: a present-but-malformed `after_seq` is a 400, never
/// an absent cursor — rejected before any database access, so the answer
/// does not depend on the run, the stage, or the schema.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn transcript_json_route_rejects_a_malformed_cursor_before_any_read() {
    const RUN: &str = "d1000000-0000-7000-8000-000000000003";
    const STAGE: &str = "019b0000-0000-7000-8000-0000000000f3";
    in_scratch_database(|db| {
        Box::pin(async move {
            // No migrations: the 400 must fire before any SQL, so the
            // schema state cannot matter.
            let href = format!("/api/runs/{RUN}/transcript/{STAGE}.json");
            for bad in ["abc", "", "1.5", "5x", "+"] {
                let (status, body) =
                    get(db.dashboard_router(), &format!("{href}?after_seq={bad}")).await;
                assert_eq!(
                    status,
                    StatusCode::BAD_REQUEST,
                    "after_seq={bad:?} must be a 400: {body}"
                );
                let error: serde_json::Value = serde_json::from_str(&body).expect("error json");
                assert!(
                    error["error"]
                        .as_str()
                        .expect("error message")
                        .contains("after_seq"),
                    "the error names the parameter: {body}"
                );
            }
            // The same malformed cursor against an unknown run is still a
            // 400 — the parse precedes every database read.
            let (status, _) = get(
                db.dashboard_router(),
                &format!(
                    "/api/runs/00000000-0000-7000-8000-000000000000/transcript/{STAGE}.json?after_seq=abc"
                ),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);

            // Without a cursor the route reads the schema and 404s when
            // the transcript surface is absent.
            let (status, _) = get(db.dashboard_router(), &href).await;
            assert_eq!(status, StatusCode::NOT_FOUND);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-5-12: the unified pipeline run view.
// ---------------------------------------------------------------------

/// The MAMBO-5-12 pipeline fixture ids: a plan run, its execution
/// generations, and an orphan execution whose plan never entered the
/// universe.
const PIPE_PLAN: &str = "44444444-4444-7444-8444-444444444444";
const PIPE_EXEC: &str = "55555555-5555-7555-8555-555555555555";
const PIPE_EXEC2: &str = "66666666-6666-7666-8666-666666666666";
const ORPHAN_EXEC: &str = "77777777-7777-7777-8777-777777777777";

/// Stage ids for the execution generation's operation rows.
const STAGE_INTAKE: &str = "019b0000-0000-7000-8000-0000000000bf";
const STAGE_CODE: &str = "019b0000-0000-7000-8000-0000000000c0";
const STAGE_TEST_1: &str = "019b0000-0000-7000-8000-0000000000c1";
const STAGE_FIX: &str = "019b0000-0000-7000-8000-0000000000c2";
const STAGE_TEST_2: &str = "019b0000-0000-7000-8000-0000000000c3";

/// A v1 envelope: the v0 shape plus `request_type` (runs_postgres.rs
/// precedent) — `plan` runs classify to the planning plane, `execute`
/// runs to the execution plane.
fn v1_envelope(
    request_id: &str,
    request_type: &str,
    status: &str,
    stages: serde_json::Value,
) -> Vec<u8> {
    let mut envelope: serde_json::Value =
        serde_json::from_slice(&v0_envelope(request_id, status, stages))
            .expect("v0 fixture parses");
    envelope["schema_version"] = json!("evidence-envelope.v1");
    envelope["request_type"] = json!(request_type);
    serde_json::to_vec(&envelope).expect("serializable fixture")
}

/// A stage object with a chosen name (the planning plane spans nine
/// stages; `stage_json` hardcodes `architect`).
fn named_stage_json(stage_id: &str, name: &str, verdict: &str) -> serde_json::Value {
    let mut stage = stage_json(stage_id, verdict);
    stage["name"] = json!(name);
    stage
}

/// Applies the orchestration metadata migrations (execution operations
/// and dispatches) to the scratch schema, the same way
/// `crates/runs/tests/runs_postgres.rs` does.
async fn apply_orchestration_migrations(db: &ScratchDb) {
    for ddl in [
        include_str!("../../orchestration/migrations/0001_execution_state.sql"),
        include_str!("../../orchestration/migrations/0002_execution_dispatches.sql"),
    ] {
        sqlx::raw_sql(ddl)
            .execute(&db.migrate)
            .await
            .expect("apply orchestration migration");
    }
}

/// One durable dispatch row: the pipeline linkage MAMBO-5-12 renders.
async fn seed_dispatch(db: &ScratchDb, request_id: &str, planning_id: &str, offset_seconds: f64) {
    sqlx::query(
        "INSERT INTO execution_dispatches \
         (request_id, planning_request_id, ticket_path, risk_tier, dispatched_at) \
         VALUES ($1::uuid, $2::uuid, 'docs/tickets/phase-5/MAMBO-5-12.md', 'T2', \
                 to_timestamp($3))",
    )
    .bind(request_id)
    .bind(planning_id)
    .bind(EPOCH_BASE + offset_seconds)
    .execute(&db.migrate)
    .await
    .expect("seed: dispatch row");
}

/// One completed execution_operations row with a verdict; `window` is the
/// `(dispatched, completed)` offset pair from `EPOCH_BASE`.
async fn seed_completed_operation(
    db: &ScratchDb,
    request_id: &str,
    stage: &str,
    attempt: i64,
    stage_id: &str,
    verdict: &str,
    window: (f64, f64),
) {
    let (dispatched, completed) = window;
    sqlx::query(
        "INSERT INTO execution_operations \
         (request_id, stage_name, attempt, stage_id, state, input_digest_set, \
          stage_verdict, completion_disposition, created_at, completed_at) \
         VALUES ($1::uuid, $2, $3, $4::uuid, 'completed', '[]'::jsonb, $5, 'completed', \
                 to_timestamp($6), to_timestamp($7))",
    )
    .bind(request_id)
    .bind(stage)
    .bind(attempt)
    .bind(stage_id)
    .bind(verdict)
    .bind(EPOCH_BASE + dispatched)
    .bind(EPOCH_BASE + completed)
    .execute(&db.migrate)
    .await
    .expect("seed: completed operation row");
}

/// GETs a URI without following redirects, returning the status and the
/// `location` header (empty when none).
async fn get_location(router: Router, uri: &str) -> (StatusCode, String) {
    let response = router
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .expect("infallible router");
    let status = response.status();
    let location = response
        .headers()
        .get("location")
        .map(|value| value.to_str().expect("ascii location").to_owned())
        .unwrap_or_default();
    (status, location)
}

/// Seeds the canonical MAMBO-5-12 pipeline: a ratified plan run (with
/// intake-classify and architect facts and attributed spend) whose one
/// dispatched execution generation ran two test→fix debug-loop cycles
/// (code pass, test fail, fix pass, test pass), finished accepted, and
/// carries its own attributed spend.
async fn seed_pipeline(db: &ScratchDb) {
    seed_intake(db, PIPE_PLAN, "T2", 0.0).await;
    seed_evidence(
        db,
        &v1_envelope(
            PIPE_PLAN,
            "plan",
            "accepted",
            json!([
                named_stage_json(STAGE_INTAKE, "intake-classify", "pass"),
                named_stage_json(STAGE_IMPLEMENT, "architect", "pass"),
            ]),
        ),
        10.0,
    )
    .await;
    seed_attribution(db, PIPE_PLAN, STAGE_IMPLEMENT, 1000, 200, 1.25).await;
    seed_dispatch(db, PIPE_EXEC, PIPE_PLAN, 20.0).await;
    seed_completed_operation(db, PIPE_EXEC, "code", 1, STAGE_CODE, "pass", (30.0, 40.0)).await;
    seed_completed_operation(db, PIPE_EXEC, "test", 1, STAGE_TEST_1, "fail", (50.0, 55.0)).await;
    seed_completed_operation(db, PIPE_EXEC, "fix", 1, STAGE_FIX, "pass", (60.0, 70.0)).await;
    seed_completed_operation(db, PIPE_EXEC, "test", 2, STAGE_TEST_2, "pass", (80.0, 85.0)).await;
    seed_evidence(
        db,
        &v1_envelope(
            PIPE_EXEC,
            "execute",
            "accepted",
            json!([named_stage_json(STAGE_CODE, "code", "pass")]),
        ),
        90.0,
    )
    .await;
    seed_attribution(db, PIPE_EXEC, STAGE_CODE, 500, 100, 0.50).await;
    seed_attribution(db, PIPE_EXEC, STAGE_FIX, 300, 60, 0.25).await;
}

/// MAMBO-5-12 AC1/AC2/AC3/AC4/AC6: the plan run's page is the ONE
/// pipeline page — both planes in one strip (deterministic test stage
/// first-class, debug loop legible), the merged plane-labeled timeline
/// dropping no evidence entry, pipeline spend split by plane — and the
/// child execution URL redirects to it while per-stage drill-down routes
/// keep serving their own content.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn unified_pipeline_page_spans_both_planes() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            seed_pipeline(&db).await;

            // AC6: the child URL converges on the unified page, anchored
            // at the child's own section.
            let (status, location) =
                get_location(db.dashboard_router(), &format!("/runs/{PIPE_EXEC}")).await;
            assert_eq!(status, StatusCode::SEE_OTHER);
            assert_eq!(location, format!("/runs/{PIPE_PLAN}#execution-{PIPE_EXEC}"));

            // AC6: the per-stage drill-down and transcript routes never
            // redirect — they keep serving the execution run's content.
            let (status, stage_page) = get(
                db.dashboard_router(),
                &format!("/runs/{PIPE_EXEC}/stages/code/attempts/1"),
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            assert!(stage_page.contains("code"), "{stage_page}");

            // AC1: the plan run's page renders both planes in one strip.
            let (status, page) = get(db.dashboard_router(), &format!("/runs/{PIPE_PLAN}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains("Planning plane"), "{page}");
            assert!(page.contains("Execution plane"), "{page}");
            // The plan plane spans every planning stage the run recorded,
            // including the extras outside the canonical six.
            assert!(page.contains("intake-classify"), "{page}");
            assert!(page.contains("architect"), "{page}");
            // The execution chips keep their per-stage links; the test
            // chip links the latest recorded attempt (AC2: first-class).
            assert!(
                page.contains(&format!("/runs/{PIPE_EXEC}/stages/test/attempts/2")),
                "{page}"
            );
            assert!(
                page.contains(&format!("id=\"execution-{PIPE_EXEC}\"")),
                "the execution generation is an anchored section: {page}"
            );
            assert!(page.contains("GEN 1 · "), "{page}");

            // AC2: the deterministic test stage is first-class and the
            // two test→fix loop reads as a loop — the fix names the test
            // verdict that provoked it.
            assert!(page.contains("no agent, no transcript"), "{page}");
            assert!(
                page.contains("debug loop — fixing test attempt 1 (fail)"),
                "{page}"
            );

            // AC3: the merged timeline renders every evidence entry of
            // both runs — library truth, none dropped — with plane labels.
            let store = RunsStore::new(db.writer.clone());
            let plan_detail = store
                .show(PIPE_PLAN)
                .await
                .expect("library show")
                .expect("plan run exists");
            let exec_detail = store
                .show(PIPE_EXEC)
                .await
                .expect("library show")
                .expect("execution run exists");
            // MAMBO-8-01 (A4): the rail timeline is one `ev` row per
            // recorded event; the stage attempts are their own rows and
            // are no longer counted among them.
            let rendered_events = page.matches("<div class=\"ev\"").count();
            assert_eq!(
                rendered_events,
                plan_detail.events.len() + exec_detail.events.len(),
                "every timeline event of both planes renders exactly once: {page}"
            );
            // MAMBO-8-01 (A4): the mockup's timeline tags each entry
            // with the plane it came from, in its own chip.
            assert!(
                page.contains("class=\"plane-tag\">PLAN<")
                    && page.contains("class=\"plane-tag\">EXEC<"),
                "timeline entries carry plane labels: {page}"
            );

            // AC4: pipeline spend — per-plane split plus the total,
            // each plane the library's own aggregate. MAMBO-8-01 (C3):
            // the mockup's SPEND card carries the total as its figure
            // and the planes as its split.
            assert!(page.contains("class=\"spend-big\""), "{page}");
            assert!(
                page.contains("<span>planning</span>") && page.contains("<span>execution</span>"),
                "{page}"
            );
            let plan_cost = format!("${:.2}", plan_detail.spend.cost_usd);
            let exec_cost = format!("${:.2}", exec_detail.spend.cost_usd);
            let total_cost = format!(
                "${:.2}",
                plan_detail.spend.cost_usd + exec_detail.spend.cost_usd
            );
            assert!(page.contains(&plan_cost), "plan plane spend: {page}");
            assert!(page.contains(&exec_cost), "execution plane spend: {page}");
            assert!(page.contains(&total_cost), "pipeline total spend: {page}");
        })
    })
    .await;
}

/// MAMBO-5-12 AC5: the runs index collapses the pipeline into one row
/// carrying the furthest plane's status, renders orphan executions as
/// their own flagged rows (parent as plain text, never a dead link), and
/// keeps header tallies consistent with the collapsed rows across
/// filters.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn index_collapses_pipelines_and_flags_orphans() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            seed_universe(&db).await;
            // The pipeline: a ratified plan whose execution generation is
            // dispatched but has produced no evidence yet (in-flight).
            seed_intake(&db, PIPE_PLAN, "T2", 40.0).await;
            seed_evidence(
                &db,
                &v1_envelope(PIPE_PLAN, "plan", "accepted", json!([])),
                50.0,
            )
            .await;
            seed_dispatch(&db, PIPE_EXEC, PIPE_PLAN, 60.0).await;
            // The orphan: a dispatch whose plan never entered the universe.
            let missing_plan = Uuid::now_v7().to_string();
            seed_dispatch(&db, ORPHAN_EXEC, &missing_plan, 70.0).await;

            let (status, page) = get(db.dashboard_router(), "/runs").await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                page.contains(&format!("data-request-id=\"{PIPE_PLAN}\"")),
                "the pipeline renders as its plan row: {page}"
            );
            assert!(
                !page.contains(&format!("data-request-id=\"{PIPE_EXEC}\"")),
                "the execution run is folded into its plan row: {page}"
            );
            // MAMBO-8-01 (B5): the mockup's row is two lines and one
            // link — to the pipeline. The folded generation is reachable
            // from there, anchored, never a dead end.
            assert!(
                page.contains(&format!("href=\"/runs/{PIPE_PLAN}\"")),
                "the collapsed row links its pipeline: {page}"
            );
            let (status, pipeline) =
                get(db.dashboard_router(), &format!("/runs/{PIPE_PLAN}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                pipeline.contains(&format!("id=\"execution-{PIPE_EXEC}\"")),
                "the pipeline page anchors the folded generation: {pipeline}"
            );
            // The row carries the furthest plane's status: the dispatched
            // execution's, not the ratified plan's.
            assert!(page.contains("dispatched-awaiting-evidence"), "{page}");
            // The orphan renders as its own row, flagged, with its
            // unresolvable plan named as plain text — never a dead link.
            assert!(
                page.contains(&format!("data-request-id=\"{ORPHAN_EXEC}\"")),
                "{page}"
            );
            assert!(page.contains("orphan execution"), "{page}");
            assert!(
                !page.contains(&format!("href=\"/runs/{missing_plan}\"")),
                "no dead link to the missing plan: {page}"
            );
            // Tallies count pipelines: the universe's three runs plus
            // the pipeline (in-flight via its execution) plus the
            // orphan — five rows, never six (MAMBO-8-01 B6/D9: the
            // segmented control is the floor's only tally).
            assert_eq!(segment_count(&page, "All"), 5, "{page}");
            assert_eq!(segment_count(&page, "In flight"), 3, "{page}");
            assert_eq!(segment_count(&page, "Your move"), 1, "{page}");
            assert_eq!(segment_count(&page, "Terminal"), 1, "{page}");

            // The queue filter reads the pipeline's effective status.
            let (_, in_flight) = get(db.dashboard_router(), "/runs?queue=in-flight").await;
            assert!(
                in_flight.contains(&format!("data-request-id=\"{PIPE_PLAN}\"")),
                "the pipeline is in-flight because its execution is: {in_flight}"
            );
            assert!(!in_flight.contains(&format!("data-request-id=\"{RUN_TERMINAL}\"")));
            let (_, terminal) = get(db.dashboard_router(), "/runs?queue=terminal").await;
            assert!(
                !terminal.contains(&format!("data-request-id=\"{PIPE_PLAN}\"")),
                "a pipeline whose execution is moving is not terminal: {terminal}"
            );
            assert!(terminal.contains(&format!("data-request-id=\"{RUN_TERMINAL}\"")));
        })
    })
    .await;
}

/// MAMBO-5-12 AC7: a re-armed pipeline groups every execution generation
/// on the one page, newest first, each generation an anchored section
/// with its ordinal — and every generation's URL redirects to the same
/// unified page.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn re_armed_pipeline_groups_every_generation() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            seed_intake(&db, PIPE_PLAN, "T2", 0.0).await;
            seed_evidence(
                &db,
                &v1_envelope(PIPE_PLAN, "plan", "accepted", json!([])),
                10.0,
            )
            .await;
            seed_dispatch(&db, PIPE_EXEC, PIPE_PLAN, 20.0).await;
            seed_completed_operation(&db, PIPE_EXEC, "code", 1, STAGE_CODE, "fail", (30.0, 40.0))
                .await;
            seed_dispatch(&db, PIPE_EXEC2, PIPE_PLAN, 50.0).await;
            seed_completed_operation(
                &db,
                PIPE_EXEC2,
                "code",
                1,
                STAGE_TEST_1,
                "pass",
                (60.0, 70.0),
            )
            .await;

            let (status, page) = get(db.dashboard_router(), &format!("/runs/{PIPE_PLAN}")).await;
            assert_eq!(status, StatusCode::OK);
            let newest = position(&page, "GEN 2 · ");
            let oldest = position(&page, "GEN 1 · ");
            assert!(newest < oldest, "the newest generation leads the page");
            assert!(
                page.contains(&format!("id=\"execution-{PIPE_EXEC}\"")),
                "{page}"
            );
            assert!(
                page.contains(&format!("id=\"execution-{PIPE_EXEC2}\"")),
                "{page}"
            );
            // Both generations' attempt rows are on the one page.
            assert!(
                page.contains(&format!("/runs/{PIPE_EXEC}/stages/code/attempts/1")),
                "{page}"
            );
            assert!(
                page.contains(&format!("/runs/{PIPE_EXEC2}/stages/code/attempts/1")),
                "{page}"
            );
            // Every generation's URL converges on the unified page.
            for child in [PIPE_EXEC, PIPE_EXEC2] {
                let (status, location) =
                    get_location(db.dashboard_router(), &format!("/runs/{child}")).await;
                assert_eq!(status, StatusCode::SEE_OTHER);
                assert_eq!(location, format!("/runs/{PIPE_PLAN}#execution-{child}"));
            }
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-6-02 (gap #94): operator action banners over the queue
// classification — one plain-language banner per run page, the literal
// request id in every owed command, and the runs-index owed-action
// marker and tally.
// ---------------------------------------------------------------------

/// MAMBO-6-02 fixture ids beyond the canonical universe.
const RUN_ESCALATED: &str = "88888888-8888-7888-8888-888888888888";
const RUN_PUBLISHED: &str = "99999999-9999-7999-8999-999999999999";
const RUN_REJECTED: &str = "aaaaaaaa-aaaa-7aaa-8aaa-aaaaaaaaaaaa";

/// Patches an envelope fixture's outcome with an escalation diagnosis
/// (the `outcome.escalation.gate` shape the classifier reads).
fn with_escalation(envelope: Vec<u8>, gate: &str) -> Vec<u8> {
    let mut value: serde_json::Value =
        serde_json::from_slice(&envelope).expect("envelope fixture parses");
    value["outcome"]["escalation"] =
        json!({ "gate": gate, "iterations": 1, "defects": ["boundary violation"] });
    serde_json::to_vec(&value).expect("serializable fixture")
}

/// MAMBO-8-01 (D1): how many times a run page tells the operator what
/// the run asks of them — the your-move card when something is owed,
/// the plain "system working"/"ended" sentence when nothing is. Exactly
/// one of them renders, never both, so the page cannot ask twice. (The
/// stopped-generation banner is a statement of record, not a request,
/// and is asserted where it belongs.)
fn situation_count(page: &str) -> usize {
    page.matches("id=\"yourmove-run\"").count() + page.matches("class=\"run-action\"").count()
}

/// MAMBO-6-02 AC1: a fixture per queue state — in-flight,
/// awaiting-ratification, escalated with and without a dispatched
/// execution, terminal published/rejected/killed — renders exactly one
/// banner per run, and every waiting-on-operator banner embeds the
/// literal request id in its copyable command.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn run_pages_render_exactly_one_banner_per_queue_state() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            // in-flight (intake only), awaiting-ratification (pending
            // envelope), terminal-killed (abandoned envelope).
            seed_universe(&db).await;
            // escalated without an execution: a plan run whose latest
            // envelope is escalated at a named gate.
            seed_evidence(
                &db,
                &with_escalation(
                    v0_envelope(RUN_ESCALATED, "escalated", json!([])),
                    "critique",
                ),
                100.0,
            )
            .await;
            // terminal published: an accepted execute record.
            seed_evidence(
                &db,
                &v1_envelope(RUN_PUBLISHED, "execute", "accepted", json!([])),
                110.0,
            )
            .await;
            // terminal rejected.
            seed_evidence(
                &db,
                &v0_envelope(RUN_REJECTED, "rejected", json!([])),
                120.0,
            )
            .await;
            // escalated WITH an execution: a plan whose dispatched
            // generation escalated at the review gate.
            seed_intake(&db, PIPE_PLAN, "T2", 130.0).await;
            seed_evidence(
                &db,
                &v1_envelope(PIPE_PLAN, "plan", "accepted", json!([])),
                140.0,
            )
            .await;
            seed_dispatch(&db, PIPE_EXEC, PIPE_PLAN, 150.0).await;
            seed_evidence(
                &db,
                &with_escalation(
                    v1_envelope(PIPE_EXEC, "execute", "escalated", json!([])),
                    "review",
                ),
                160.0,
            )
            .await;

            // (a) system working — in-flight, no action needed.
            let (status, page) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT}")).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(situation_count(&page), 1, "exactly one banner: {page}");
            assert!(page.contains("action-banner action-working"), "{page}");
            assert!(page.contains("no action needed"), "{page}");

            // (b) waiting on operator — ratification, with the literal
            // request id in the copyable execute command.
            let (status, page) = get(db.dashboard_router(), &format!("/runs/{RUN_AWAITING}")).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(situation_count(&page), 1, "exactly one banner: {page}");
            assert!(page.contains("id=\"yourmove-run\""), "{page}");
            assert!(
                page.contains(&format!("mambo execute {RUN_AWAITING}")),
                "the literal request id in the command: {page}"
            );

            // (b) waiting on operator — escalated without an execution,
            // with the literal id in the resolve command and the link to
            // the on-page escalation detail.
            let (status, page) =
                get(db.dashboard_router(), &format!("/runs/{RUN_ESCALATED}")).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(situation_count(&page), 1, "exactly one banner: {page}");
            assert!(page.contains("id=\"yourmove-run\""), "{page}");
            // MAMBO-8-01 D2: the gate is named in the escalation card,
            // with the recorded defect count beside it, and the stop is
            // stated exactly once (D1).
            assert!(page.contains("Stopped at gate critique"), "{page}");
            assert_eq!(
                page.matches("class=\"stop-banner\"").count(),
                1,
                "the stop is stated once: {page}"
            );
            assert!(
                page.contains(&format!(
                    "mambo escalation resolve {RUN_ESCALATED} --decision accept|reject ..."
                )),
                "the literal request id in the resolve command: {page}"
            );
            // D2: the link lands on the escalation card itself, not on
            // the timeline the operator would then have to read.
            assert!(
                page.contains("href=\"#escalation\"") && page.contains("id=\"escalation\""),
                "the escalated banner links the on-page escalation detail: {page}"
            );

            // (b) escalated WITH an execution: the unified pipeline
            // page never asks twice (D1 — the plan's own queue row still
            // reads as working, so the stopped generation speaks for the
            // pipeline), and the command it owes names the child id,
            // stated once, in the escalation card that explains it.
            let (status, page) = get(db.dashboard_router(), &format!("/runs/{PIPE_PLAN}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                situation_count(&page) <= 1,
                "one situation at most on the unified page: {page}"
            );
            assert_eq!(
                page.matches("class=\"stop-banner\"").count(),
                1,
                "the stopped generation is stated once: {page}"
            );
            assert!(
                page.contains(&format!(
                    "mambo escalation resolve {PIPE_EXEC} --decision accept|reject ..."
                )),
                "the escalated generation's command names the child id: {page}"
            );
            assert_eq!(
                page.matches("<div class=\"cmd\">").count(),
                1,
                "the pipeline offers exactly one command block: {page}"
            );

            // (c) ended — published, rejected, killed.
            for (id, outcome) in [
                (RUN_PUBLISHED, "ended — completed"),
                (RUN_REJECTED, "ended — rejected"),
                (RUN_TERMINAL, "ended — abandoned"),
            ] {
                let (status, page) = get(db.dashboard_router(), &format!("/runs/{id}")).await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(
                    situation_count(&page),
                    1,
                    "exactly one banner for {id}: {page}"
                );
                assert!(page.contains("action-banner action-ended"), "{page}");
                assert!(page.contains(outcome), "{outcome} for {id}: {page}");
            }
        })
    })
    .await;
}

/// MAMBO-6-02 AC3: the runs index marks waiting-on-operator rows with
/// the compact owed-action chip and the header tally counts exactly
/// those rows.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn index_marks_waiting_rows_and_tallies_owed_actions() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // One waiting ratification + one waiting escalation; the
            // in-flight and terminal runs owe nothing.
            seed_universe(&db).await;
            seed_evidence(
                &db,
                &with_escalation(
                    v0_envelope(RUN_ESCALATED, "escalated", json!([])),
                    "critique",
                ),
                100.0,
            )
            .await;

            let (status, page) = get(db.dashboard_router(), "/runs").await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                segment_count(&page, "Your move"),
                2,
                "the tally counts the waiting rows: {page}"
            );
            // MAMBO-8-01 (B5/D9): the row's own reconciled state is the
            // marker — the mockup's rows carry one state word, not a
            // separate chip.
            for (id, owed) in [
                (RUN_AWAITING, true),
                (RUN_ESCALATED, true),
                (RUN_IN_FLIGHT, false),
                (RUN_TERMINAL, false),
            ] {
                let start = position(&page, &format!("data-request-id=\"{id}\""));
                let end = page[start..].find('>').expect("the row anchor closes") + start;
                assert_eq!(
                    page[start..end].contains("data-state=\"yourmove\""),
                    owed,
                    "owed-action state for {id}: {page}"
                );
            }

            // The owed-action figure reads the unfiltered snapshot from
            // any filter — the operator can scan for owed actions from
            // every view — while the filter tallies count the rows on
            // screen (D9) and so fall to zero with them.
            let (status, filtered) = get(db.dashboard_router(), "/runs?queue=terminal").await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                filtered.contains("2 pipelines owe you a move"),
                "{filtered}"
            );
            assert_eq!(segment_count(&filtered, "Your move"), 0, "{filtered}");
            assert_eq!(
                filtered.matches("data-state=\"yourmove\"").count(),
                0,
                "no waiting rows in the terminal view: {filtered}"
            );
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-6-05 — the standing first-pass-yield KPI (gap #97 remedy 5).
// ---------------------------------------------------------------------

/// First-pass-yield fixture runs: a known first-verdict history across
/// three reviewed execution runs plus one never-reviewed run.
const FPY_GO_FIRST: &str = "88888888-8888-7888-8888-888888888888";
const FPY_HOLD_THEN_GO: &str = "99999999-9999-7999-8999-999999999999";
const FPY_HOLD_ONLY: &str = "aaaaaaaa-aaaa-7aaa-8aaa-aaaaaaaaaaaa";
const FPY_NO_REVIEW: &str = "bbbbbbbb-bbbb-7bbb-8bbb-bbbbbbbbbbbb";
const STAGE_FPY: &str = "019b0000-0000-7000-8000-0000000000e0";

/// MAMBO-6-05 AC4: the runs index renders the standing first-pass-yield
/// KPI — the share of execution runs whose FIRST review verdict was
/// `go`, over all `execution_operations` history — correctly on a
/// fixture with known first-verdict history: one run went `go` first
/// (a later hold does not demote it), one held first and recovered (the
/// recovery does not count), one only held, and a never-reviewed run is
/// out of the population. The KPI also absents itself cleanly when the
/// schema predates the execution plane, and is honest about an empty
/// population.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn index_renders_first_pass_yield_from_first_review_verdicts() {
    in_scratch_database(|db| {
        Box::pin(async move {
            // Schema without the execution plane: the index renders and
            // the KPI is absent (capability probe, not an error page).
            let (status, page) = get(db.dashboard_router(), "/runs").await;
            assert_eq!(status, StatusCode::OK);
            // MAMBO-8-01 (B3): the mockup's card always holds its place;
            // without an execution plane it says so instead of vanishing.
            assert!(page.contains("First-pass yield"), "{page}");
            assert!(page.contains("no execution plane in this schema"), "{page}");

            apply_orchestration_migrations(&db).await;

            // Execution plane present, zero reviews: an honest empty
            // population, never a fabricated percentage.
            let (status, page) = get(db.dashboard_router(), "/runs").await;
            assert_eq!(status, StatusCode::OK);
            assert!(
                page.contains("0 of 0 first reviews, all history"),
                "an honest empty population, never a fabricated percentage: {page}"
            );

            // First review go, later hold: counts as a first-pass go.
            seed_completed_operation(
                &db,
                FPY_GO_FIRST,
                "review",
                1,
                STAGE_FPY,
                "go",
                (10.0, 15.0),
            )
            .await;
            seed_completed_operation(
                &db,
                FPY_GO_FIRST,
                "review",
                2,
                STAGE_FPY,
                "hold",
                (20.0, 25.0),
            )
            .await;
            // First review hold, later go: the recovery must NOT count.
            seed_completed_operation(
                &db,
                FPY_HOLD_THEN_GO,
                "review",
                1,
                STAGE_FPY,
                "hold",
                (10.0, 15.0),
            )
            .await;
            seed_completed_operation(
                &db,
                FPY_HOLD_THEN_GO,
                "review",
                2,
                STAGE_FPY,
                "go",
                (20.0, 25.0),
            )
            .await;
            // Only ever held.
            seed_completed_operation(
                &db,
                FPY_HOLD_ONLY,
                "review",
                1,
                STAGE_FPY,
                "hold",
                (10.0, 15.0),
            )
            .await;
            // A run that never reached review is out of the population.
            seed_completed_operation(
                &db,
                FPY_NO_REVIEW,
                "code",
                1,
                STAGE_FPY,
                "pass",
                (10.0, 15.0),
            )
            .await;

            // 1 go of 3 first reviews = 33%, over all history (none of
            // these runs is in the evidence/intake run universe).
            let (status, page) = get(db.dashboard_router(), "/runs").await;
            assert_eq!(status, StatusCode::OK);
            assert!(page.contains("1 of 3 first reviews, all history"), "{page}");
            assert!(
                page.contains("<div class=\"value\">33<span class=\"unit\">%</span>"),
                "{page}"
            );
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-6-07: the run detail page renders the advisory ticket-shape
// classification submission recorded as request measures — read-only,
// capability-gated, absent when nothing was recorded.
// ---------------------------------------------------------------------

/// Applies the factory-owned `request_measures` table (migration
/// `mambo-cli/0002_request_measures.sql`) to the scratch schema.
async fn apply_request_measures_migration(db: &ScratchDb) {
    sqlx::raw_sql(include_str!(
        "../../mambo-cli/migrations/0002_request_measures.sql"
    ))
    .execute(&db.migrate)
    .await
    .expect("apply the request_measures migration");
}

/// Inserts one recorded measure for a run, exactly as submission does.
async fn seed_measure(db: &ScratchDb, request_id: &str, measure: &str) {
    sqlx::query(
        "INSERT INTO request_measures (request_id, measure, recorded_by) \
         VALUES ($1::uuid, $2, $3)",
    )
    .bind(request_id)
    .bind(measure)
    .bind("operator/overseer")
    .execute(&db.writer)
    .await
    .expect("seed a request measure");
}

/// With recorded shape measures, the detail page renders the advisory
/// recommendation and its fired signals read-only; a run in the same
/// schema without measures renders no advisory section.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn detail_renders_the_recorded_ticket_shape_advisory() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            apply_request_measures_migration(&db).await;
            seed_measure(
                &db,
                RUN_TERMINAL,
                "intake.ticket_shape.recommendation=program-fleet",
            )
            .await;
            seed_measure(
                &db,
                RUN_TERMINAL,
                "intake.ticket_shape.signals=acceptance-criteria-count:10,greenfield-product:products/widget",
            )
            .await;

            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_TERMINAL}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(detail.contains("class=\"ticket-shape\""), "{detail}");
            assert!(detail.contains("program-fleet"), "{detail}");
            assert!(detail.contains("acceptance-criteria-count:10"), "{detail}");
            assert!(
                detail.contains("greenfield-product:products/widget"),
                "{detail}"
            );
            assert!(
                detail.contains("Advisory only — it did not affect admission."),
                "the advisory renders as advice, not a decision: {detail}"
            );

            // A run without recorded measures renders no advisory even
            // with the table present.
            let (status, other) =
                get(db.dashboard_router(), &format!("/runs/{RUN_IN_FLIGHT}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(!other.contains("class=\"ticket-shape\""), "{other}");
        })
    })
    .await;
}

/// The `signals=none` sentinel of an unremarkable single-pipeline run
/// renders the recommendation with no signal rows.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn detail_renders_a_single_pipeline_advisory_without_signal_rows() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            apply_request_measures_migration(&db).await;
            seed_measure(
                &db,
                RUN_TERMINAL,
                "intake.ticket_shape.recommendation=single-pipeline",
            )
            .await;
            seed_measure(&db, RUN_TERMINAL, "intake.ticket_shape.signals=none").await;

            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_TERMINAL}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(detail.contains("class=\"ticket-shape\""), "{detail}");
            assert!(detail.contains("single-pipeline"), "{detail}");
            assert!(!detail.contains("shape-signals"), "{detail}");
        })
    })
    .await;
}

/// A schema without the `request_measures` table (every other test in
/// this file) renders the detail page unchanged — the capability probe
/// takes the empty path instead of erroring.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn ticket_shape_surface_degrades_cleanly_without_the_table() {
    in_scratch_database(|db| {
        Box::pin(async move {
            seed_universe(&db).await;
            let (status, detail) =
                get(db.dashboard_router(), &format!("/runs/{RUN_TERMINAL}")).await;
            assert_eq!(status, StatusCode::OK);
            assert!(!detail.contains("Ticket shape"), "{detail}");
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-8163-02-OVERVIEW: overview truth — liveness/orphan
// classification, terminal-only supersession, dedup, and 1:1 counters.
// ---------------------------------------------------------------------

/// Seconds-ago instant as a `to_timestamp` bind (whole seconds suffice).
fn now_ago(seconds: i64) -> f64 {
    (chrono::Utc::now() - chrono::Duration::seconds(seconds)).timestamp() as f64
}

/// Applies the `declared_ticket_path` migration so plan runs carry an
/// exact `ticket_path` (the overview groups attempts by it).
async fn apply_declared_ticket_path_migration(db: &ScratchDb) {
    sqlx::raw_sql(include_str!(
        "../../intake/migrations/0002_declared_ticket_path.sql"
    ))
    .execute(&db.migrate)
    .await
    .expect("apply declared_ticket_path migration");
}

/// Admits one plan run at an explicit instant with the declared ticket
/// path and a policy rule that classifies it as a `plan` run.
async fn seed_plan_intake_at(
    db: &ScratchDb,
    request_id: &str,
    risk_tier: &str,
    declared_ticket_path: &str,
    timestamp: f64,
) {
    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, submitted_at, \
         risk_tier, target_refs, policy_rule, policy_decision, disposition, admitted_at, \
         declared_ticket_path) \
         VALUES ($1::uuid, $2, 'operator/mario', to_timestamp($3), $4, '[]'::jsonb, \
         'intake.plan.v1', 'auto-proceed', 'admitted', to_timestamp($3), $5)",
    )
    .bind(request_id)
    .bind(format!("sha256:{}", "d".repeat(64)))
    .bind(timestamp)
    .bind(risk_tier)
    .bind(declared_ticket_path)
    .execute(&db.migrate)
    .await
    .expect("seed: insert plan intake record");
}

/// Appends an envelope and pins `inserted_at` to an explicit instant.
async fn seed_evidence_at(db: &ScratchDb, envelope: &[u8], timestamp: f64) {
    let (seq, _hash) = EvidenceStore::new(db.writer.clone())
        .append(envelope)
        .await
        .expect("seed: append evidence envelope");
    sqlx::query("UPDATE evidence_records SET inserted_at = to_timestamp($1) WHERE seq = $2")
        .bind(timestamp)
        .bind(seq)
        .execute(&db.migrate)
        .await
        .expect("seed: pin inserted_at");
}

/// One execution dispatch row with an explicit instant and ticket path.
async fn seed_dispatch_at(
    db: &ScratchDb,
    request_id: &str,
    planning_id: &str,
    ticket_path: &str,
    timestamp: f64,
) {
    sqlx::query(
        "INSERT INTO execution_dispatches \
         (request_id, planning_request_id, ticket_path, risk_tier, dispatched_at) \
         VALUES ($1::uuid, $2::uuid, $3, 'T2', to_timestamp($4))",
    )
    .bind(request_id)
    .bind(planning_id)
    .bind(ticket_path)
    .bind(timestamp)
    .execute(&db.migrate)
    .await
    .expect("seed: dispatch row");
}

/// One open execution operation dispatched at an explicit instant.
async fn seed_open_operation_at(
    db: &ScratchDb,
    request_id: &str,
    stage_name: &str,
    stage_id: &str,
    timestamp: f64,
) {
    sqlx::query(
        "INSERT INTO execution_operations \
         (request_id, stage_name, attempt, stage_id, state, input_digest_set, created_at) \
         VALUES ($1::uuid, $2, 1, $3::uuid, 'dispatched', '[]'::jsonb, to_timestamp($4))",
    )
    .bind(request_id)
    .bind(stage_name)
    .bind(stage_id)
    .bind(timestamp)
    .execute(&db.migrate)
    .await
    .expect("seed: open operation row");
}

/// A v2 plan envelope narrating an execution dispatch (pending outcome
/// plus one non-empty `consumptions` array).
fn v2_plan_dispatched_envelope(request_id: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema_version": "evidence-envelope.v2",
        "request_id": request_id,
        "request_type": "plan",
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "consumptions": [{
            "approval_id": "01900000-0000-7000-8000-00000000000a",
            "gate": "plan-approval",
            "approved_digest": format!("sha256:{}", "a".repeat(64)),
            "consumer_key": "builder",
            "consumed_at": "2026-12-30T00:00:00Z",
        }],
        "outcome": { "status": "pending" },
    }))
    .expect("serializable fixture")
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_liveness_keeps_starting_and_75m_live_and_orphans_older_stages() {
    const STARTING: &str = "b1000000-0000-7000-8000-000000000001";
    const SEVENTY_FIVE: &str = "b2000000-0000-7000-8000-000000000002";
    const ORPHAN: &str = "b3000000-0000-7000-8000-000000000003";
    const STAGE_ONE: &str = "019b0000-0000-7000-8000-000000000101";
    const STAGE_TWO: &str = "019b0000-0000-7000-8000-000000000102";
    const STAGE_THREE: &str = "019b0000-0000-7000-8000-000000000103";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            seed_plan_intake_at(
                &db,
                STARTING,
                "T2",
                "docs/tickets/phase-5/MAMBO-9001.md",
                now_ago(3600),
            )
            .await;
            seed_plan_intake_at(
                &db,
                SEVENTY_FIVE,
                "T2",
                "docs/tickets/phase-5/MAMBO-9002.md",
                now_ago(3600),
            )
            .await;
            seed_plan_intake_at(
                &db,
                ORPHAN,
                "T2",
                "docs/tickets/phase-5/MAMBO-9003.md",
                now_ago(3600),
            )
            .await;

            // Zero-call Starting stage, a valid 75m stage, and a stage
            // one second past the 5400s orphan threshold.
            seed_open_operation_at(&db, STARTING, "code", STAGE_ONE, now_ago(10)).await;
            seed_open_operation_at(&db, SEVENTY_FIVE, "code", STAGE_TWO, now_ago(75 * 60)).await;
            seed_open_operation_at(&db, ORPHAN, "code", STAGE_THREE, now_ago(5401)).await;

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let running = json["running_now"].as_array().expect("running_now array");
            let running_ids: Vec<&str> = running
                .iter()
                .map(|item| item["request_id"].as_str().expect("running request id"))
                .collect();
            assert!(running_ids.contains(&STARTING), "{body}");
            assert!(running_ids.contains(&SEVENTY_FIVE), "{body}");
            assert!(!running_ids.contains(&ORPHAN), "{body}");
            let starting = running
                .iter()
                .find(|item| item["request_id"] == STARTING)
                .expect("starting stage is live");
            assert_eq!(starting["heartbeat_state"], "starting");

            let standalone = json["standalone"].as_array().expect("standalone array");
            let orphan_entry = standalone
                .iter()
                .find(|entry| entry["request_id"] == ORPHAN)
                .expect("orphan remains visible as history");
            assert_eq!(orphan_entry["status"], "failed");
            assert!(
                orphan_entry["status_label"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Orphaned"),
                "{orphan_entry}"
            );
            assert!(orphan_entry["live"].is_null());

            let counts = &json["counts"];
            assert_eq!(counts["running_now"], running.len());
            assert_eq!(counts["active_lanes"], 2);
            assert_eq!(counts["active"], 2);
            assert_eq!(counts["failed"], 1);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_supersession_dedup_and_counts_match_the_serialized_arrays() {
    const OLD_ABANDONED: &str = "b4000000-0000-7000-8000-000000000004";
    const OLD_ESCALATED: &str = "b5000000-0000-7000-8000-000000000005";
    const COMPLETED: &str = "b6000000-0000-7000-8000-000000000006";
    const CHILD: &str = "b7000000-0000-7000-8000-000000000007";
    const TICKET_PATH: &str = "docs/tickets/phase-5/MAMBO-9004.md";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            for id in [OLD_ABANDONED, OLD_ESCALATED, COMPLETED] {
                seed_plan_intake_at(&db, id, "T2", TICKET_PATH, now_ago(2400)).await;
            }
            seed_evidence_at(
                &db,
                &v1_envelope(OLD_ABANDONED, "plan", "abandoned", json!([])),
                now_ago(1900),
            )
            .await;
            seed_evidence_at(
                &db,
                &with_escalation(
                    v1_envelope(OLD_ESCALATED, "plan", "escalated", json!([])),
                    "review",
                ),
                now_ago(1500),
            )
            .await;

            // Latest attempt: dispatched plan whose child execution is
            // terminal-success (an accepted execute record).
            seed_evidence_at(&db, &v2_plan_dispatched_envelope(COMPLETED), now_ago(1200)).await;
            seed_dispatch_at(&db, CHILD, COMPLETED, TICKET_PATH, now_ago(1100)).await;
            seed_evidence_at(
                &db,
                &v1_envelope(CHILD, "execute", "accepted", json!([])),
                now_ago(600),
            )
            .await;

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let standalone = json["standalone"].as_array().expect("standalone array");
            assert_eq!(standalone.len(), 1, "{body}");
            let kept = &standalone[0];
            assert_eq!(kept["request_id"], COMPLETED);
            assert_eq!(kept["status"], "completed");
            assert_eq!(kept["prior_attempts"], 2);
            assert_eq!(kept["superseded"], false);

            let needs_move = json["needs_move"].as_array().expect("needs_move array");
            let paused_items = json["paused_items"].as_array().expect("paused array");
            assert!(
                needs_move
                    .iter()
                    .all(|item| item["request_id"] != OLD_ESCALATED),
                "superseded escalated run is excluded from needs_move: {body}"
            );
            assert!(paused_items.is_empty(), "{body}");

            let counts = &json["counts"];
            assert_eq!(counts["running_now"], 0);
            assert_eq!(counts["needs_move"], needs_move.len());
            assert_eq!(counts["paused"], paused_items.len());
            assert_eq!(counts["total_entry_points"], 1);
            assert_eq!(counts["completed"], 1);
            assert_eq!(counts["failed"], 0);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_never_supersedes_while_a_retry_is_in_flight() {
    const OLD_ESCALATED: &str = "b8000000-0000-7000-8000-000000000008";
    const RETRY_IN_FLIGHT: &str = "b9000000-0000-7000-8000-000000000009";
    const TICKET_PATH: &str = "docs/tickets/phase-5/MAMBO-9005.md";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            seed_plan_intake_at(&db, OLD_ESCALATED, "T2", TICKET_PATH, now_ago(2000)).await;
            seed_evidence_at(
                &db,
                &with_escalation(
                    v1_envelope(OLD_ESCALATED, "plan", "escalated", json!([])),
                    "review",
                ),
                now_ago(1000),
            )
            .await;
            // Newer retry is in flight (admitted plan, no evidence yet).
            seed_plan_intake_at(&db, RETRY_IN_FLIGHT, "T2", TICKET_PATH, now_ago(500)).await;

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let standalone = json["standalone"].as_array().expect("standalone array");
            assert_eq!(standalone.len(), 1, "{body}");
            assert_eq!(standalone[0]["request_id"], RETRY_IN_FLIGHT);
            assert_eq!(standalone[0]["prior_attempts"], 1);
            assert_eq!(standalone[0]["superseded"], false);

            let needs_move = json["needs_move"].as_array().expect("needs_move array");
            assert!(
                needs_move
                    .iter()
                    .any(|item| item["request_id"] == OLD_ESCALATED),
                "an in-flight retry never supersedes the prior escalation: {body}"
            );
            assert_eq!(json["counts"]["needs_move"], needs_move.len());
            assert_eq!(json["counts"]["paused"], 0);
            assert_eq!(json["counts"]["running_now"], 0);

            // scope=all exposes both attempts, and the non-terminal retry
            // never marks the older escalation superseded.
            let (status, body) = get(db.dashboard_router(), "/api/overview?scope=all").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let runs = json["runs"].as_array().expect("runs array");
            let old = runs
                .iter()
                .find(|row| row["request_id"] == OLD_ESCALATED)
                .expect("older escalated attempt visible in scope=all");
            assert_eq!(old["superseded"], false);
            let retry = runs
                .iter()
                .find(|row| row["request_id"] == RETRY_IN_FLIGHT)
                .expect("in-flight retry visible");
            assert_eq!(retry["superseded"], false);
            assert_eq!(retry["prior_attempts"], 1);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-8163-02-F2: overview assembly — pagination, dedupe, supersession,
// spend wiring, ticket summaries, RunningNowDto fields, durations.
// ---------------------------------------------------------------------

/// Patches an envelope's outcome with explicit outcome measures.
fn with_measures(envelope: Vec<u8>, measures: &[String]) -> Vec<u8> {
    let mut value: serde_json::Value =
        serde_json::from_slice(&envelope).expect("envelope fixture parses");
    value["outcome"]["measures"] = json!(measures);
    serde_json::to_vec(&value).expect("serializable fixture")
}

/// One plan evidence record whose stage list carries explicit start/end
/// instants, so `stage_duration` is exercised through the real overview.
fn stage_with_window(name: &str, stage_id: &str, started: &str, ended: &str) -> serde_json::Value {
    json!({
        "stage_id": stage_id,
        "name": name,
        "kind": "deterministic",
        "verdict_kind": "pass-fail",
        "verdict": "pass",
        "started_at": started,
        "ended_at": ended,
        "attempts": 1,
    })
}

/// Applies the daily-spend ledger migration (absent by default in the
/// disposable harness) so capability-gated spend can be exercised.
async fn apply_daily_spend_migration(db: &ScratchDb) {
    sqlx::raw_sql(include_str!(
        "../../model-gateway/migrations/0002_daily_spend_ledger.sql"
    ))
    .execute(&db.migrate)
    .await
    .expect("apply daily spend ledger migration");
}

/// Inserts one daily-spend ledger row relative to today's UTC date.
async fn seed_daily_spend(db: &ScratchDb, day_offset: i32, assigned: f64, reserved: f64) {
    sqlx::query(
        "INSERT INTO model_gateway_daily_spend (day, reserved_usd, attributed_usd) \
         VALUES ((NOW() AT TIME ZONE 'UTC')::date + $1::int, $2, $3)",
    )
    .bind(day_offset)
    .bind(reserved)
    .bind(assigned)
    .execute(&db.migrate)
    .await
    .expect("seed daily spend row");
}

/// One attribution heartbeat row pinned to an explicit instant, so the
/// Running-now stage id and `last_signal` are deterministic in tests.
async fn seed_heartbeat_at(db: &ScratchDb, request_id: &str, stage_id: &str, recorded_at: f64) {
    sqlx::query(
        "INSERT INTO model_gateway_attribution (request_id, stage_id, provider, model, \
         input_tokens, cached_input_tokens, output_tokens, cost_usd, accounting_class, \
         routing_table_version, recorded_at) \
         VALUES ($1, $2, 'test-provider', 'test-model', 10, NULL, 5, 0.01, \
                 'gateway-metered', 'v0', to_timestamp($3))",
    )
    .bind(request_id)
    .bind(stage_id)
    .bind(recorded_at)
    .execute(&db.migrate)
    .await
    .expect("seed: heartbeat attribution row");
}

fn rfc3339_secs(epoch_seconds: f64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp(epoch_seconds as i64, 0)
        .expect("fixture timestamp in range")
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// F2: `?scope=recent|all`, default limit 50 (clamped 1..=200), offset,
/// `total_matching`, `has_more`, and the total order
/// `(created_at DESC, request_id DESC)`.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_pagination_scope_window_and_order() {
    const RECENT_A: &str = "c1000000-0000-7000-8000-000000000001";
    const RECENT_B: &str = "c1000000-0000-7000-8000-000000000002";
    const OLD: &str = "c1000000-0000-7000-8000-000000000003";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            seed_plan_intake_at(
                &db,
                RECENT_A,
                "T2",
                "docs/tickets/phase-5/MAMBO-9101.md",
                now_ago(60),
            )
            .await;
            seed_plan_intake_at(
                &db,
                RECENT_B,
                "T2",
                "docs/tickets/phase-5/MAMBO-9102.md",
                now_ago(120),
            )
            .await;
            seed_plan_intake_at(
                &db,
                OLD,
                "T2",
                "docs/tickets/phase-5/MAMBO-9103.md",
                now_ago(25 * 3600),
            )
            .await;

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            // Existing keys preserved, new keys additive.
            for key in [
                "generated_at",
                "counts",
                "total_spend_usd",
                "spend",
                "running_now",
                "needs_move",
                "paused_items",
                "paused",
                "runs",
                "total_matching",
                "has_more",
                "programs",
                "standalone",
            ] {
                assert!(json.get(key).is_some(), "missing payload key {key}: {body}");
            }
            let runs = json["runs"].as_array().expect("runs array");
            let ids: Vec<&str> = runs
                .iter()
                .map(|row| row["request_id"].as_str().expect("request id"))
                .collect();
            assert_eq!(ids, vec![RECENT_A, RECENT_B], "recent window newest first");
            assert_eq!(json["total_matching"], 2);
            assert_eq!(json["has_more"], false);
            assert_eq!(
                json["counts"]["paused"],
                json["paused"].as_array().unwrap().len()
            );
            assert_eq!(
                json["counts"]["needs_move"],
                json["needs_move"].as_array().unwrap().len()
            );
            assert_eq!(
                json["counts"]["running_now"],
                json["running_now"].as_array().unwrap().len()
            );

            let (status, body) = get(db.dashboard_router(), "/api/overview?scope=all").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let all_ids: Vec<&str> = json["runs"]
                .as_array()
                .expect("runs")
                .iter()
                .map(|row| row["request_id"].as_str().expect("id"))
                .collect();
            assert_eq!(all_ids, vec![RECENT_A, RECENT_B, OLD]);
            assert_eq!(json["total_matching"], 3);

            let (status, body) = get(
                db.dashboard_router(),
                "/api/overview?scope=recent&limit=1&offset=0",
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(json["runs"].as_array().unwrap().len(), 1);
            assert_eq!(json["runs"][0]["request_id"], RECENT_A);
            assert_eq!(json["total_matching"], 2);
            assert_eq!(json["has_more"], true);

            let (status, body) = get(
                db.dashboard_router(),
                "/api/overview?scope=recent&limit=1&offset=1",
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(json["runs"][0]["request_id"], RECENT_B);
            assert_eq!(json["total_matching"], 2);
            assert_eq!(json["has_more"], false);

            let (status, body) = get(
                db.dashboard_router(),
                "/api/overview?scope=all&limit=50&offset=99",
            )
            .await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(json["runs"].as_array().unwrap().len(), 0);
            assert_eq!(json["total_matching"], 3);
            assert_eq!(json["has_more"], false);

            // Malformed/unknown query values fail closed before any DB work.
            for uri in [
                "/api/overview?scope=bogus",
                "/api/overview?limit=many",
                "/api/overview?offset=later",
            ] {
                let (status, _) = get(db.dashboard_router(), uri).await;
                assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}");
            }
        })
    })
    .await;
}

/// F2: default limit 50, `limit=999` clamps to 200, `limit=0` clamps to 1
/// (Step-1 D-5 convention).
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_limit_clamps_default_and_bounds() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;
            for index in 0..201 {
                let id = Uuid::now_v7().to_string();
                seed_plan_intake_at(
                    &db,
                    &id,
                    "T2",
                    &format!("docs/tickets/phase-5/MAMBO-92{index:02}.md"),
                    now_ago(120 + index),
                )
                .await;
            }

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(
                json["runs"].as_array().unwrap().len(),
                50,
                "default limit 50"
            );
            assert_eq!(json["total_matching"], 201);
            assert_eq!(json["has_more"], true);

            let (status, body) = get(db.dashboard_router(), "/api/overview?limit=999").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(
                json["runs"].as_array().unwrap().len(),
                200,
                "limit clamps to 200"
            );
            assert_eq!(json["total_matching"], 201);

            let (status, body) = get(db.dashboard_router(), "/api/overview?limit=0").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(
                json["runs"].as_array().unwrap().len(),
                1,
                "limit=0 clamps to 1"
            );
        })
    })
    .await;
}

/// F2: `scope=recent` dedupes to the latest attempt per ticket; `scope=all`
/// shows both attempts with the older marked superseded; prior_attempts is
/// `total_attempts - 1`.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_scope_all_shows_superseded_attempts_while_recent_dedupes() {
    const OLD_ESCALATED: &str = "c2000000-0000-7000-8000-000000000001";
    const NEW_COMPLETED: &str = "c2000000-0000-7000-8000-000000000002";
    const CHILD: &str = "c2000000-0000-7000-8000-000000000003";
    const TICKET_PATH: &str = "docs/tickets/phase-5/MAMBO-9201.md";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            seed_plan_intake_at(&db, OLD_ESCALATED, "T2", TICKET_PATH, now_ago(2000)).await;
            seed_evidence_at(
                &db,
                &with_escalation(
                    v1_envelope(OLD_ESCALATED, "plan", "escalated", json!([])),
                    "review",
                ),
                now_ago(1500),
            )
            .await;

            seed_plan_intake_at(&db, NEW_COMPLETED, "T2", TICKET_PATH, now_ago(1200)).await;
            seed_evidence_at(
                &db,
                &v2_plan_dispatched_envelope(NEW_COMPLETED),
                now_ago(1100),
            )
            .await;
            seed_dispatch_at(&db, CHILD, NEW_COMPLETED, TICKET_PATH, now_ago(1000)).await;
            seed_evidence_at(
                &db,
                &v1_envelope(CHILD, "execute", "accepted", json!([])),
                now_ago(600),
            )
            .await;

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let runs = json["runs"].as_array().expect("runs");
            let recent_ids: Vec<&str> = runs
                .iter()
                .map(|row| row["request_id"].as_str().expect("id"))
                .collect();
            assert!(
                recent_ids.contains(&NEW_COMPLETED),
                "recent keeps the latest attempt: {body}"
            );
            assert!(
                !recent_ids.contains(&OLD_ESCALATED),
                "recent dedupes the superseded attempt: {body}"
            );
            assert_eq!(recent_ids.len(), 2, "plan attempt + its child run: {body}");
            let kept = runs
                .iter()
                .find(|row| row["request_id"] == NEW_COMPLETED)
                .expect("latest attempt kept");
            assert_eq!(kept["prior_attempts"], 1);
            assert_eq!(kept["superseded"], false);

            let (status, body) = get(db.dashboard_router(), "/api/overview?scope=all").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let runs = json["runs"].as_array().expect("runs");
            assert_eq!(runs.len(), 3, "scope=all shows every attempt: {body}");
            let older = runs
                .iter()
                .find(|row| row["request_id"] == OLD_ESCALATED)
                .expect("older attempt present in scope=all");
            assert_eq!(older["superseded"], true);
            assert_eq!(older["prior_attempts"], 0);
            let newer = runs
                .iter()
                .find(|row| row["request_id"] == NEW_COMPLETED)
                .expect("newer attempt present");
            assert_eq!(newer["superseded"], false);
            assert_eq!(newer["prior_attempts"], 1);
            let child = runs
                .iter()
                .find(|row| row["request_id"] == CHILD)
                .expect("child execution is a run row");
            assert_eq!(child["superseded"], false);
            assert_eq!(json["total_matching"], 3);
        })
    })
    .await;
}

/// F2: `RunningNowDto` carries `stage_id`, `runtime`, `container_name`,
/// `proxy_container_name`, and `latest_activity == last_signal`; engine and
/// sandbox runtime identities are deterministic.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_running_now_carries_stage_identity_and_latest_activity() {
    const PLAN_RUN: &str = "c3000000-0000-7000-8000-000000000001";
    const PLAN_STAGE: &str = "019b0000-0000-7000-8000-000000000301";
    const EXEC_RUN: &str = "c3000000-0000-7000-8000-000000000002";
    const EXEC_STAGE: &str = "019b0000-0000-7000-8000-000000000302";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            // Planning run: an open architect stage in the engine runtime.
            seed_plan_intake_at(
                &db,
                PLAN_RUN,
                "T2",
                "docs/tickets/phase-5/MAMBO-9301.md",
                now_ago(3600),
            )
            .await;
            let plan_dispatched = now_ago(30);
            seed_open_operation_at(&db, PLAN_RUN, "architect", PLAN_STAGE, plan_dispatched).await;
            let plan_beat = now_ago(10);
            seed_heartbeat_at(&db, PLAN_RUN, PLAN_STAGE, plan_beat).await;

            // Execution run: a dispatched child with an open code stage in
            // the sandbox runtime.
            seed_plan_intake_at(
                &db,
                "c3000000-0000-7000-8000-000000000009",
                "T2",
                "docs/tickets/phase-5/MAMBO-9302.md",
                now_ago(3600),
            )
            .await;
            seed_dispatch_at(
                &db,
                EXEC_RUN,
                "c3000000-0000-7000-8000-000000000009",
                "docs/tickets/phase-5/MAMBO-9303.md",
                now_ago(600),
            )
            .await;
            seed_open_operation_at(&db, EXEC_RUN, "code", EXEC_STAGE, now_ago(20)).await;
            let exec_beat = now_ago(5);
            seed_heartbeat_at(&db, EXEC_RUN, EXEC_STAGE, exec_beat).await;

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let running = json["running_now"].as_array().expect("running_now");

            let plan = running
                .iter()
                .find(|item| item["request_id"] == PLAN_RUN)
                .expect("planning run is running");
            assert_eq!(plan["stage_id"], PLAN_STAGE);
            assert_eq!(plan["runtime"], "engine");
            assert_eq!(plan["container_name"], "mambo-engine (model-gateway)");
            assert!(plan["proxy_container_name"].is_null());
            assert_eq!(plan["latest_activity"], rfc3339_secs(plan_beat));

            let exec = running
                .iter()
                .find(|item| item["request_id"] == EXEC_RUN)
                .expect("execution run is running");
            assert_eq!(exec["stage_id"], EXEC_STAGE);
            assert_eq!(exec["runtime"], "sandbox");
            assert_eq!(
                exec["container_name"],
                format!("mambo-plane-a-{EXEC_RUN}-{EXEC_STAGE}")
            );
            assert_eq!(
                exec["proxy_container_name"],
                format!("mambo-plane-a-proxy-{EXEC_RUN}-{EXEC_STAGE}")
            );
            assert_eq!(exec["latest_activity"], rfc3339_secs(exec_beat));

            // The one batched attribution read wires each run's own spend
            // and the legacy all-time total from the same heartbeat rows.
            let runs = json["runs"].as_array().expect("runs");
            let plan_row = runs
                .iter()
                .find(|row| row["request_id"] == PLAN_RUN)
                .expect("plan run row");
            assert_eq!(plan_row["spent_usd"], 0.01, "{body}");
            let exec_row = runs
                .iter()
                .find(|row| row["request_id"] == EXEC_RUN)
                .expect("exec run row");
            assert_eq!(exec_row["spent_usd"], 0.01, "{body}");
            assert_eq!(json["total_spend_usd"], 0.02, "{body}");
        })
    })
    .await;
}

/// F2: `ticket_summary` priority across CAS documents: `**Summary:**` →
/// H1 suffix → first non-boilerplate `## 1. Why` sentence; the CAS read is
/// bounded at 256 KiB.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_ticket_summary_priority_and_bounded_cas_read() {
    const SUMMARY_RUN: &str = "c4000000-0000-7000-8000-000000000001";
    const H1_RUN: &str = "c4000000-0000-7000-8000-000000000002";
    const WHY_RUN: &str = "c4000000-0000-7000-8000-000000000003";
    const OVERSIZED_RUN: &str = "c4000000-0000-7000-8000-000000000004";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            let docs: [(&str, String, Option<&str>); 4] = [
                (
                    SUMMARY_RUN,
                    "# MAMBO-9401 — Heading title\n\n**Summary:** From the summary line.\n\n## 1. Why\n\nWhy text.\n".to_owned(),
                    Some("From the summary line."),
                ),
                (
                    H1_RUN,
                    "# MAMBO-9402 — Heading title\n\n## 1. Why\n\nWhy text.\n".to_owned(),
                    Some("Heading title"),
                ),
                (
                    WHY_RUN,
                    "## 1. Why\n\nBecause operators need truth. Second sentence.\n".to_owned(),
                    Some("Because operators need truth."),
                ),
                (
                    OVERSIZED_RUN,
                    format!("{}\n**Summary:** hidden past the bound\n", "x".repeat(300 * 1024)),
                    None,
                ),
            ];

            for (index, (request_id, document, _expected)) in docs.iter().enumerate() {
                seed_plan_intake_at(
                    &db,
                    request_id,
                    "T2",
                    &format!("docs/tickets/phase-5/MAMBO-94{index:02}.md"),
                    now_ago(300 + index as i64),
                )
                .await;
                let digest = artifact_store::digest(document.as_bytes());
                seed_artifact(&db, &digest, document.as_bytes(), "text/markdown").await;
                seed_evidence_at(
                    &db,
                    &with_measures(
                        v1_envelope(request_id, "plan", "accepted", json!([])),
                        &[format!("admission.ticket_digest={digest}")],
                    ),
                    now_ago(200 + index as i64),
                )
                .await;
            }

            let (status, body) = get(db.dashboard_router(), "/api/overview?scope=all").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let runs = json["runs"].as_array().expect("runs");
            for (request_id, _document, expected) in docs {
                let row = runs
                    .iter()
                    .find(|row| row["request_id"] == request_id)
                    .unwrap_or_else(|| panic!("run {request_id} present: {body}"));
                assert_eq!(
                    row["ticket_summary"].as_str(),
                    expected,
                    "ticket_summary for {request_id}: {body}"
                );
            }
        })
    })
    .await;
}

/// F2: spend capability gating — absent ledger ⇒ three nulls and 200;
/// present with zero rows ⇒ 0.0; UTC-day-only today sums while all-time
/// sums every day.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_spend_absent_zero_and_utc_day_rollup() {
    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            // Ledger table absent: three nulls, still 200.
            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert!(json["spend"]["today_attributed_usd"].is_null(), "{body}");
            assert!(json["spend"]["today_reserved_usd"].is_null(), "{body}");
            assert!(json["spend"]["all_time_usd"].is_null(), "{body}");
            assert!(json["spend"].get("daily_ceiling_usd").is_some());

            apply_daily_spend_migration(&db).await;

            // Present but empty: zero, not null.
            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(json["spend"]["today_attributed_usd"], 0.0, "{body}");
            assert_eq!(json["spend"]["today_reserved_usd"], 0.0, "{body}");
            assert_eq!(json["spend"]["all_time_usd"], 0.0, "{body}");

            seed_daily_spend(&db, 0, 2.5, 1.0).await;
            seed_daily_spend(&db, -1, 10.0, 0.5).await;
            seed_daily_spend(&db, 1, 100.0, 0.0).await;

            let (status, body) = get(db.dashboard_router(), "/api/overview").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            assert_eq!(json["spend"]["today_attributed_usd"], 2.5, "{body}");
            assert_eq!(json["spend"]["today_reserved_usd"], 1.0, "{body}");
            assert_eq!(json["spend"]["all_time_usd"], 112.5, "{body}");
        })
    })
    .await;
}

/// F2: run-row duration uses F1's `stage_duration`; equal timestamps are
/// null unless a strictly positive inter-stage delta exists.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn overview_run_duration_uses_stage_duration_fallback() {
    const DELTA_RUN: &str = "c5000000-0000-7000-8000-000000000001";
    const EQUAL_RUN: &str = "c5000000-0000-7000-8000-000000000002";

    in_scratch_database(|db| {
        Box::pin(async move {
            apply_orchestration_migrations(&db).await;
            apply_declared_ticket_path_migration(&db).await;

            seed_plan_intake_at(
                &db,
                DELTA_RUN,
                "T2",
                "docs/tickets/phase-5/MAMBO-9501.md",
                now_ago(400),
            )
            .await;
            let delta_envelope = v1_envelope(
                DELTA_RUN,
                "plan",
                "accepted",
                json!([
                    stage_with_window(
                        "architect",
                        "019b0000-0000-7000-8000-000000000501",
                        "2025-12-29T07:20:00Z",
                        "2025-12-29T07:20:00Z",
                    ),
                    stage_with_window(
                        "tickets",
                        "019b0000-0000-7000-8000-000000000502",
                        "2025-12-29T07:20:30Z",
                        "2025-12-29T07:20:50Z",
                    ),
                ]),
            );
            seed_evidence_at(&db, &delta_envelope, now_ago(300)).await;

            seed_plan_intake_at(
                &db,
                EQUAL_RUN,
                "T2",
                "docs/tickets/phase-5/MAMBO-9502.md",
                now_ago(400),
            )
            .await;
            let equal_envelope = v1_envelope(
                EQUAL_RUN,
                "plan",
                "accepted",
                json!([stage_with_window(
                    "architect",
                    "019b0000-0000-7000-8000-000000000503",
                    "2025-12-29T07:20:00Z",
                    "2025-12-29T07:20:00Z",
                )]),
            );
            seed_evidence_at(&db, &equal_envelope, now_ago(300)).await;

            let (status, body) = get(db.dashboard_router(), "/api/overview?scope=all").await;
            assert_eq!(status, StatusCode::OK);
            let json: serde_json::Value = serde_json::from_str(&body).expect("overview json");
            let runs = json["runs"].as_array().expect("runs");
            let delta = runs
                .iter()
                .find(|row| row["request_id"] == DELTA_RUN)
                .expect("delta run present");
            assert_eq!(
                delta["duration"], 50,
                "30s inter-stage delta + 20s direct stage = 50s: {body}"
            );
            let equal = runs
                .iter()
                .find(|row| row["request_id"] == EQUAL_RUN)
                .expect("equal run present");
            assert!(
                equal["duration"].is_null(),
                "equal timestamps ⇒ null: {body}"
            );
        })
    })
    .await;
}
