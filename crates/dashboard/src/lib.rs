//! SALSA-3-19: read-only operator dashboard.
//!
//! A server-rendered HTML view over the typed `runs` read model — the same
//! library surface `mambo runs` consumes (SALSA-3-18 handoff: library DTOs
//! only, never CLI text). Three pages (runs index, per-run timeline, spend
//! roll-up) plus a DB-independent `/health`; GET-only, loopback-only by
//! default, and strictly read-only at the PostgreSQL session level
//! (`default_transaction_read_only = on`, the ratified SALSA-3-20
//! precedent — no reader role exists).
//!
//! Snapshot consistency (discovery §3, "snapshot-by-construction"): every
//! data page issues exactly one unfiltered [`RunsStore::list`] call and
//! derives both the four queue-depth header counts and any filtered rows
//! from that single result vector, so the header and the body can never
//! disagree. Pages that pair a second read (`show`, `spend`) are
//! all-or-nothing: either read failing yields a generic 500, never a
//! partial page.

mod heartbeat;
mod kpi;
mod present;
mod progress;
mod shape;
mod stage;
/// SALSA-3-42 transcript read path. Public (MAMBO-5-08): the operator MCP
/// server serves transcript tails through these exact functions — one
/// brain, byte-for-byte the dashboard's own read — instead of forking the
/// SQL. Only the read path is exported; presentation stays private.
pub mod transcript;

use std::collections::{HashMap, HashSet};
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::get;
use chrono::{DateTime, SecondsFormat, Utc};
use runs::{
    EscalationDisposition, ModelSpend, Queue, RunDetail, RunSpend, RunSummary, RunsError,
    RunsFilter, RunsStore, SpendReport, StageFact, StageOperation, StageSpend, SubStatus,
    TicketStatus, TicketStatusOutcome, TimelineEvent,
};
use serde::Deserialize;

use heartbeat::{HeartbeatView, StageHeartbeat};
use progress::{
    ActionBanner, ProgressView, SegmentView, action_banner, plan_plane_segments, run_progress,
};
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use stage::{AttemptRollup, FindingsView};
use transcript::{TranscriptBlock, TranscriptLink};
use uuid::Uuid;

/// Default bind address — loopback only (ticket §6: never exposed beyond
/// the operator's machine). Overridden by `MAMBO_DASHBOARD_BIND_ADDR`.
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1";

/// Default port (free in the compose port table). Overridden by
/// `MAMBO_DASHBOARD_PORT`.
pub const DEFAULT_PORT: u16 = 8088;

// ---------------------------------------------------------------------------
// Read-only pool (alerter precedent, crates/alerter/src/lib.rs — the
// approved SALSA-3-20 mechanism: `factory_writer` credential, but every
// transaction the pool opens is rejected for writes by PostgreSQL itself).
// ---------------------------------------------------------------------------

/// Builds the lazy, session-read-only connection pool
/// (`default_transaction_read_only = on`). Lazy connection keeps boot
/// DB-independent (SALSA-3-16 offline-boot precedent): `/health` answers
/// before — and regardless of — the first database connection.
///
/// # Errors
///
/// Returns the (redaction-safe, URL-free) parse error when `database_url`
/// is not a valid PostgreSQL URL.
pub fn read_only_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    let options = PgConnectOptions::from_str(database_url)?
        .options([("default_transaction_read_only", "on")]);
    Ok(PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(10))
        .connect_lazy_with(options))
}

// ---------------------------------------------------------------------------
// State and router.
// ---------------------------------------------------------------------------

/// Shared handler state: the typed read model plus the same read-only
/// pool for the SALSA-3-41 attribution-heartbeat read (one pool, one
/// `default_transaction_read_only = on` session posture — the store and
/// the heartbeat read share it by construction).
#[derive(Clone)]
pub struct DashboardState {
    store: Arc<RunsStore>,
    pool: PgPool,
}

impl DashboardState {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self {
            store: Arc::new(RunsStore::new(pool.clone())),
            pool,
        }
    }
}

/// The complete route table (discovery §4). Every route is registered with
/// [`get`] only, so axum's `MethodRouter` default fallback answers 405 to
/// POST/PUT/PATCH/DELETE and the GET handlers serve HEAD with an empty
/// body — no mutation surface exists.
pub fn router(state: DashboardState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/", get(index))
        .route("/runs/{request_id}", get(run_detail))
        .route(
            "/runs/{request_id}/stages/{stage_id}/transcript",
            get(stage_transcript),
        )
        .route(
            "/runs/{request_id}/stages/{stage_name}/attempts/{attempt}",
            get(stage_view),
        )
        .route("/artifacts/{digest}", get(artifact))
        .route("/spend", get(spend))
        .route("/ticket", get(ticket_status_page))
        .route("/progress.json", get(progress_json))
        .route("/assets/live.js", get(live_js))
        .with_state(state)
}

/// Serves the dashboard until the listener fails (operator stops the
/// process / compose stops the container).
///
/// # Errors
///
/// Propagates listener bind/accept failures.
pub async fn serve(state: DashboardState, address: std::net::SocketAddr) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(address).await?;
    axum::serve(listener, router(state)).await
}

// ---------------------------------------------------------------------------
// Handlers.
// ---------------------------------------------------------------------------

/// DB-independent liveness: a static 200 that never touches state
/// (SALSA-3-16 boot-regression pattern — health answers while the
/// database is down).
async fn health() -> &'static str {
    "ok"
}

#[derive(Deserialize)]
struct IndexParams {
    queue: Option<String>,
}

/// Runs index. The optional `?queue=` filter is parsed *before* any
/// database access: an unknown value is a 400 that provably never touched
/// the store. One unfiltered `list` serves both the header counts and the
/// filtered rows (same-instant invariant).
async fn index(State(state): State<DashboardState>, Query(params): Query<IndexParams>) -> Response {
    let filter = match params.queue.as_deref() {
        None => None,
        Some(value) => match parse_queue(value) {
            Some(queue) => Some(queue),
            None => return bad_request_page(),
        },
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let inputs = match stage_inputs(&state.store, &summaries).await {
        Ok(inputs) => inputs,
        Err(error) => return database_error_page(&error),
    };
    // Render-time `now`, captured once per request after every store read
    // (SALSA-3-22 discovery §5.4). The heartbeat read below is live data
    // keyed by the rows' own ids, not a row source.
    let now = Utc::now();
    let progress_of = progress_map(&summaries, &inputs, now);
    let depths = QueueDepths::tally(&summaries);
    let mut rows = lineage_rows(&summaries, filter, now, &progress_of);
    // SALSA-3-41: one batched heartbeat read over exactly the rendered
    // rows' live run ids (MAMBO-5-12: a collapsed pipeline row's liveness
    // is its furthest-plane run), same read-only pool (AC2).
    let heartbeats = match heartbeat::stage_heartbeats(&state.pool, &row_heartbeat_ids(&rows)).await
    {
        Ok(heartbeats) => heartbeats,
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    attach_heartbeats(&mut rows, &heartbeats, now);
    // MAMBO-6-05 (gap #97): the standing first-pass-yield KPI — all
    // history, SELECT-only, absent when the schema lacks the execution
    // plane (capability probe inside).
    let first_pass_yield = match kpi::first_pass_yield(&state.pool).await {
        Ok(value) => value.map(|figure| figure.line()),
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    render(&IndexTemplate {
        depths,
        filter_label: filter.map_or("all", Queue::as_str),
        owed: owed_action_count(&summaries, &progress_of),
        first_pass_yield,
        rows,
    })
}

/// Stage facts (newest stored envelope) and durable operation rows for a
/// set of runs — the live-progress inputs, both SELECT-only batched reads.
struct StageInputs {
    facts: HashMap<String, Vec<StageFact>>,
    ops: HashMap<String, Vec<StageOperation>>,
}

async fn stage_inputs(
    store: &RunsStore,
    summaries: &[RunSummary],
) -> Result<StageInputs, RunsError> {
    let ids: Vec<String> = summaries
        .iter()
        .map(|summary| summary.request_id.clone())
        .collect();
    Ok(StageInputs {
        facts: store.stage_facts(&ids).await?,
        ops: store.stage_operations(&ids).await?,
    })
}

/// Derives the per-run progress views (pure, clock-free given `now`).
fn progress_map(
    summaries: &[RunSummary],
    inputs: &StageInputs,
    now: DateTime<Utc>,
) -> HashMap<String, ProgressView> {
    let empty_facts: Vec<StageFact> = Vec::new();
    let empty_ops: Vec<StageOperation> = Vec::new();
    summaries
        .iter()
        .filter_map(|summary| {
            let facts = inputs
                .facts
                .get(&summary.request_id)
                .unwrap_or(&empty_facts);
            let ops = inputs.ops.get(&summary.request_id).unwrap_or(&empty_ops);
            run_progress(summary, facts, ops, now).map(|view| (summary.request_id.clone(), view))
        })
        .collect()
}

/// Read-only JSON poll target for the live client: the fingerprints of
/// exactly the rows the index renders (same optional `?queue=` filter,
/// same lineage order), so the client can detect material change without
/// re-reading pages. SELECT-only, `no-store`.
async fn progress_json(
    State(state): State<DashboardState>,
    Query(params): Query<IndexParams>,
) -> Response {
    let filter = match params.queue.as_deref() {
        None => None,
        Some(value) => match parse_queue(value) {
            Some(queue) => Some(queue),
            None => {
                return (StatusCode::BAD_REQUEST, "unknown queue filter\n").into_response();
            }
        },
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let inputs = match stage_inputs(&state.store, &summaries).await {
        Ok(inputs) => inputs,
        Err(error) => return database_error_page(&error),
    };
    let now = Utc::now();
    let progress_of = progress_map(&summaries, &inputs, now);
    let mut rows = lineage_rows(&summaries, filter, now, &progress_of);
    // SALSA-3-41: the poll target folds the same heartbeat signal into
    // the same fingerprints the pages render, so a new attribution row
    // is a material change the live client repaints on (AC5).
    let heartbeats = match heartbeat::stage_heartbeats(&state.pool, &row_heartbeat_ids(&rows)).await
    {
        Ok(heartbeats) => heartbeats,
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    attach_heartbeats(&mut rows, &heartbeats, now);
    let body = serde_json::json!({
        "generated_at": ts(&now),
        "runs": rows
            .iter()
            .map(|row| {
                serde_json::json!({
                    "request_id": row.request_id,
                    "fingerprint": row.fingerprint,
                    "banner": row.banner,
                })
            })
            .collect::<Vec<_>>(),
    });
    match serde_json::to_string(&body) {
        Ok(json) => (
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            json,
        )
            .into_response(),
        Err(error) => {
            eprintln!("dashboard: progress serialization failed: {error}");
            internal_error_page()
        }
    }
}

/// The hand-written polling client, embedded at build time and served by
/// the dashboard itself — no package registry, no CDN, no external URL.
async fn live_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/live.js"),
    )
        .into_response()
}

/// Per-run timeline. Sequential paired reads, `list` first (header counts),
/// then `show`; either failing is an all-or-nothing 500. `show`'s contract
/// treats the id as canonical UUID text and asks adapters to pre-validate
/// (a malformed id would raise a cast error): a non-UUID path segment is
/// by definition outside the run universe, hence 404.
async fn run_detail(
    State(state): State<DashboardState>,
    Path(request_id): Path<String>,
) -> Response {
    if Uuid::parse_str(&request_id).is_err() {
        return not_found_page();
    }
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let detail = match state.store.show(&request_id).await {
        Ok(Some(detail)) => detail,
        Ok(None) => return not_found_page(),
        Err(error) => return database_error_page(&error),
    };
    // MAMBO-5-12 (AC6): a child execution run's URL converges on the one
    // unified pipeline page — its plan run's detail view — anchored at
    // the child's own section. Only when the parent actually resolves in
    // the run universe; an orphan execution run keeps its own page,
    // flagged below. The per-stage and transcript routes never redirect.
    if let Some(parent) = detail.summary.parent_request_id.as_deref()
        && summaries.iter().any(|summary| summary.request_id == parent)
    {
        let target = format!("/runs/{parent}#execution-{}", detail.summary.request_id);
        return Redirect::to(&target).into_response();
    }
    let orphan = detail.summary.parent_request_id.is_some();
    // Lineage: a plan submission spawns execution under new request ids;
    // the plan page inlines every dispatched execution run (durable
    // `execution_dispatches` rows) so the full pipeline path is one page.
    let child_ids = match state.store.dispatched_executions(&request_id).await {
        Ok(ids) => ids,
        Err(error) => return database_error_page(&error),
    };
    let mut children = Vec::new();
    for child_id in child_ids {
        match state.store.show(&child_id).await {
            // A dispatch row whose run is not in the universe yet renders
            // nothing rather than failing the plan page.
            Ok(Some(child)) => children.push(child),
            Ok(None) => {}
            Err(error) => return database_error_page(&error),
        }
    }
    // Live-progress inputs for this run and its inlined children only.
    let mut page_summaries: Vec<RunSummary> = vec![detail.summary.clone()];
    page_summaries.extend(children.iter().map(|child| child.summary.clone()));
    let inputs = match stage_inputs(&state.store, &page_summaries).await {
        Ok(inputs) => inputs,
        Err(error) => return database_error_page(&error),
    };
    // SALSA-3-41: one batched heartbeat read over this page's
    // non-terminal run ids (the run and its inlined children), same
    // read-only pool (AC2).
    let heartbeats =
        match heartbeat::stage_heartbeats(&state.pool, &heartbeat_ids(&page_summaries)).await {
            Ok(heartbeats) => heartbeats,
            Err(error) => return database_error_page(&RunsError::Database(error)),
        };
    // SALSA-3-42: one batched, capability-gated transcript-links read
    // over the same page run ids — each probabilistic stage with
    // persisted transcript chunks links to its tail view (AC5).
    let page_ids: Vec<String> = page_summaries
        .iter()
        .map(|summary| summary.request_id.clone())
        .collect();
    let transcripts = match transcript::transcript_links(&state.pool, &page_ids).await {
        Ok(links) => links,
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    // MAMBO-6-07: one capability-gated read of the advisory ticket-shape
    // measures submission recorded for this run — rendered read-only; a
    // schema without the table or a run without measures renders nothing.
    let shape = match shape::ticket_shape(&state.pool, &request_id).await {
        Ok(shape) => shape,
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    // MAMBO-5-10: one batched, capability-gated attempt-rollup read over
    // the same page run ids — the dispatch-ordered stage attempt history
    // with per-attempt cost (AC4) and the banner's next-step note (AC5).
    let attempts = match stage::attempt_rollups(&state.pool, &page_ids).await {
        Ok(attempts) => attempts,
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    // Render-time `now`, captured once per request after all store
    // reads succeed (SALSA-3-22 discovery §5.4).
    let now = Utc::now();
    let progress_of = progress_map(&page_summaries, &inputs, now);
    let empty_facts: Vec<StageFact> = Vec::new();
    let facts = inputs
        .facts
        .get(&detail.summary.request_id)
        .unwrap_or(&empty_facts);
    let mut run = DetailView::from_detail(&detail, &children, &progress_of, facts, now)
        .with_live(&heartbeats, now)
        .with_attempts(&attempts, now)
        .with_transcripts(&transcripts)
        .with_shape(shape);
    run.summary.orphan = orphan;
    render(&DetailTemplate {
        depths: QueueDepths::tally(&summaries),
        run,
    })
}

/// SALSA-3-42: the live transcript tail of one probabilistic stage —
/// the most recent chunks (newest line first), tool use summarized one
/// per line, raw JSON behind `<details>`, auto-refreshing only while
/// the stage is open. Both path parameters are validated as UUIDs
/// before any database access; an unknown pair (or a schema without the
/// transcript surface) is a 404.
async fn stage_transcript(
    State(state): State<DashboardState>,
    Path((request_id, stage_id)): Path<(String, String)>,
) -> Response {
    if Uuid::parse_str(&request_id).is_err() || Uuid::parse_str(&stage_id).is_err() {
        return not_found_page();
    }
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let tail = match transcript::transcript_tail(&state.pool, &request_id, &stage_id).await {
        Ok(Some(tail)) => tail,
        Ok(None) => return not_found_page(),
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    // MAMBO-5-10: the pipeline strip's chips link to each stage's latest
    // recorded attempt (AC1) — one batched rollup read for this run.
    let attempts =
        match stage::attempt_rollups(&state.pool, std::slice::from_ref(&request_id)).await {
            Ok(attempts) => attempts,
            Err(error) => return database_error_page(&RunsError::Database(error)),
        };
    let rollups = attempts.get(&request_id).map_or(&[] as &[_], Vec::as_slice);
    let blocks = transcript::tail_blocks(&tail.chunks);
    render(&TranscriptTemplate {
        depths: QueueDepths::tally(&summaries),
        view: {
            let (role_label, role_class) = present::stage_role(&tail.stage_name);
            TranscriptPageView {
                request_id_short: present::short_request_id(&request_id),
                pipeline: pipeline_strip(&tail.stage_name, rollups),
                request_id,
                stage_id,
                role_label,
                role_class,
                stage_name: tail.stage_name,
                attempt: tail.attempt,
                open: tail.open,
                shown_chunks: i64::try_from(tail.chunks.len()).unwrap_or(i64::MAX),
                total_chunks: tail.total_chunks,
                blocks,
            }
        },
    })
}

/// MAMBO-5-10: the per-stage inspection view — one stage attempt
/// addressed by request id + stage name + attempt number. Metadata from
/// its `execution_operations` row, the transcript window from
/// `stage_transcripts` (the existing classified-line view; live tails
/// keep refreshing), and output artifacts inline: `review.v1` as
/// markdown prose, `review-findings.v1` as the drift-tolerant findings
/// table, everything else listed by name/digest/size only. The request
/// id is validated as a UUID and the attempt as a positive integer
/// before any database access; an unknown triple is a 404.
async fn stage_view(
    State(state): State<DashboardState>,
    Path((request_id, stage_name, attempt)): Path<(String, String, String)>,
) -> Response {
    if Uuid::parse_str(&request_id).is_err() {
        return not_found_page();
    }
    let Ok(attempt) = attempt.parse::<i64>() else {
        return not_found_page();
    };
    if attempt < 1 {
        return not_found_page();
    }
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let Some(summary) = summaries
        .iter()
        .find(|summary| summary.request_id == request_id)
        .cloned()
    else {
        return not_found_page();
    };
    let attempts =
        match stage::attempt_rollups(&state.pool, std::slice::from_ref(&request_id)).await {
            Ok(attempts) => attempts,
            Err(error) => return database_error_page(&RunsError::Database(error)),
        };
    let rollups = attempts.get(&request_id).map_or(&[] as &[_], Vec::as_slice);
    let Some(rollup) = rollups
        .iter()
        .find(|rollup| rollup.stage_name == stage_name && rollup.attempt == attempt)
        .cloned()
    else {
        return not_found_page();
    };
    // The run banner travels with the drill-down (ticket §2.5): the same
    // progress inputs the run detail uses, scoped to this one run.
    let page_summaries = vec![summary.clone()];
    let inputs = match stage_inputs(&state.store, &page_summaries).await {
        Ok(inputs) => inputs,
        Err(error) => return database_error_page(&error),
    };
    // The transcript window (AC3): the existing classified-line view for
    // probabilistic stages; deterministic stages run no agent at all.
    let deterministic = stage::is_deterministic(&stage_name);
    let transcript = if deterministic {
        None
    } else {
        match transcript::transcript_tail(&state.pool, &request_id, &rollup.stage_id).await {
            Ok(tail) => tail,
            Err(error) => return database_error_page(&RunsError::Database(error)),
        }
    };
    // Output artifacts: metadata (size) for every output, content only
    // for the two review artifacts — bundle bytes are never rendered.
    let digests: Vec<String> = rollup
        .outputs
        .iter()
        .map(|output| output.digest.clone())
        .collect();
    let metas = match stage::artifact_metas(&state.pool, &digests).await {
        Ok(metas) => metas,
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    let mut artifacts = Vec::with_capacity(rollup.outputs.len());
    for output in &rollup.outputs {
        let inline = matches!(output.name.as_str(), "review.v1" | "review-findings.v1")
            && present::is_valid_digest(&output.digest);
        let content = if inline {
            match state.store.artifact(&output.digest).await {
                Ok(blob) => blob.map(|blob| blob.content),
                Err(error) => return database_error_page(&error),
            }
        } else {
            None
        };
        artifacts.push(StageArtifactView::from_output(
            output,
            metas.get(&output.digest),
            content.as_deref(),
        ));
    }
    let now = Utc::now();
    let progress_of = progress_map(&page_summaries, &inputs, now);
    let progress = progress_of.get(&request_id);
    let mut banner = action_banner(&summary, progress);
    attach_next_step(&mut banner, progress, rollups);
    render(&StageTemplate {
        depths: QueueDepths::tally(&summaries),
        view: StagePageView::new(
            &request_id,
            &rollup,
            banner,
            pipeline_strip(&stage_name, rollups),
            transcript.as_ref(),
            artifacts,
            now,
        ),
    })
}

/// Artifact content by digest. The path parameter is validated against
/// the digest shape (`sha256:` + exactly 64 lowercase hex) *before* any
/// database access: a malformed value is a 404 that provably never
/// touched the store. The bytes are served with the stored media type,
/// except that markdown and plain text are both normalized to
/// `text/plain; charset=utf-8` so browsers display them inline instead
/// of downloading.
async fn artifact(State(state): State<DashboardState>, Path(digest): Path<String>) -> Response {
    if !present::is_valid_digest(&digest) {
        return artifact_not_found("not an artifact digest\n");
    }
    let blob = match state.store.artifact(&digest).await {
        Ok(Some(blob)) => blob,
        Ok(None) => return artifact_not_found("artifact not found\n"),
        Err(error) => return database_error_page(&error),
    };
    let content_type = match blob.media_type.as_str() {
        "text/markdown" | "text/plain" => "text/plain; charset=utf-8".to_owned(),
        other => other.to_owned(),
    };
    (
        [
            (header::CONTENT_TYPE, content_type),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_owned()),
        ],
        blob.content,
    )
        .into_response()
}

/// Spend roll-up. Same sequential pairing as the detail page: `list` for
/// the header counts, then `spend`; all-or-nothing 500.
async fn spend(State(state): State<DashboardState>) -> Response {
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let report = match state.store.spend().await {
        Ok(report) => report,
        Err(error) => return database_error_page(&error),
    };
    render(&SpendTemplate {
        depths: QueueDepths::tally(&summaries),
        report: SpendReportView::from_report(&report),
    })
}

#[derive(Deserialize)]
struct TicketParams {
    ticket: Option<String>,
}

/// Ticket-centric rollup (SALSA-3-33). One unfiltered `list` serves both
/// the header counts and — through [`RunsStore::ticket_status_in`], the
/// exact query logic `mambo status` uses — the rollup, so both views of
/// the same instant agree. A missing/empty `?ticket=` is a 400 before any
/// database access; no-runs and ambiguous selectors render as pages, never
/// errors.
async fn ticket_status_page(
    State(state): State<DashboardState>,
    Query(params): Query<TicketParams>,
) -> Response {
    let Some(selector) = params.ticket.filter(|ticket| !ticket.is_empty()) else {
        return ticket_bad_request_page();
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let outcome = match state.store.ticket_status_in(&selector, &summaries).await {
        Ok(outcome) => outcome,
        Err(error) => return database_error_page(&error),
    };
    let now = Utc::now();
    render(&TicketTemplate {
        depths: QueueDepths::tally(&summaries),
        view: TicketStatusView::from_outcome(&outcome, now),
    })
}

// ---------------------------------------------------------------------------
// SALSA-3-41 heartbeat wiring: the read set and the row attachment.
// ---------------------------------------------------------------------------

/// The detail page's heartbeat read set (AC2): exactly the run ids the
/// page renders (the run and its inlined children) minus terminal runs,
/// whose spend is already final in their durable rows.
fn heartbeat_ids(summaries: &[RunSummary]) -> Vec<String> {
    summaries
        .iter()
        .filter(|summary| summary.queue != Queue::Terminal)
        .map(|summary| summary.request_id.clone())
        .collect()
}

/// The index/poll heartbeat read set (MAMBO-5-12): exactly the rendered
/// rows' live run ids — a collapsed pipeline row's liveness belongs to
/// its furthest-plane run — minus terminal rows.
fn row_heartbeat_ids(rows: &[RunRowView]) -> Vec<String> {
    rows.iter()
        .filter(|row| row.queue != Queue::Terminal.as_str())
        .map(|row| row.live_id.clone())
        .collect()
}

/// Attaches the heartbeat view to every in-flight row (the only queue
/// with an open stage, AC3) and folds its signature into the row
/// fingerprint (AC5). An in-flight row with zero attribution rollups
/// renders the honest `starting` state. Non-in-flight rows are left
/// untouched — terminal runs render nothing new. The lookup key is the
/// row's live run id: for a collapsed pipeline row (MAMBO-5-12) that is
/// the furthest-plane execution run, not the plan id the row links.
fn attach_heartbeats(
    rows: &mut [RunRowView],
    heartbeats: &HashMap<String, Vec<StageHeartbeat>>,
    now: DateTime<Utc>,
) {
    for row in rows.iter_mut() {
        if row.queue != Queue::InFlight.as_str() {
            continue;
        }
        let groups = heartbeats
            .get(&row.live_id)
            .map_or(&[] as &[StageHeartbeat], Vec::as_slice);
        let view = heartbeat::heartbeat_view(groups, now);
        row.fingerprint = format!("{}|{}", row.fingerprint, view.signature);
        row.heartbeat = Some(view);
    }
}

// ---------------------------------------------------------------------------
// Queue parsing and depths.
// ---------------------------------------------------------------------------

const ALL_QUEUES: [Queue; 4] = [
    Queue::InFlight,
    Queue::AwaitingRatification,
    Queue::Escalated,
    Queue::Terminal,
];

/// Inverse of [`Queue::as_str`] — the only accepted `?queue=` spellings
/// are the four frozen wire values.
fn parse_queue(value: &str) -> Option<Queue> {
    ALL_QUEUES.into_iter().find(|queue| queue.as_str() == value)
}

/// The four queue-depth header counts, tallied from one `list` result.
/// MAMBO-5-12 (AC5): the tally counts *pipelines*, consistent with the
/// rows the index renders — a child execution run folds into its plan's
/// entry, and the entry counts under its furthest plane's queue. Runs
/// without lineage (including orphan executions) count as before.
struct QueueDepths {
    in_flight: usize,
    awaiting_ratification: usize,
    escalated: usize,
    terminal: usize,
}

impl QueueDepths {
    fn tally(summaries: &[RunSummary]) -> Self {
        let mut depths = Self {
            in_flight: 0,
            awaiting_ratification: 0,
            escalated: 0,
            terminal: 0,
        };
        for entry in pipeline_entries(summaries) {
            match entry.status.queue {
                Queue::InFlight => depths.in_flight += 1,
                Queue::AwaitingRatification => depths.awaiting_ratification += 1,
                Queue::Escalated => depths.escalated += 1,
                Queue::Terminal => depths.terminal += 1,
            }
        }
        depths
    }

    /// Whether any non-terminal run exists — the index auto-refreshes
    /// only while something can still change.
    fn active(&self) -> bool {
        self.in_flight + self.awaiting_ratification > 0
    }
}

/// MAMBO-6-02 (gap #94): how many pipelines are waiting on an operator
/// action — the same banner mapping the rows render (including the
/// resumed-escalation refinement from the progress views), counted over
/// the unfiltered listing like the queue depths, so the operator can scan
/// for owed actions from any filter.
fn owed_action_count(
    summaries: &[RunSummary],
    progress_of: &HashMap<String, ProgressView>,
) -> usize {
    pipeline_entries(summaries)
        .iter()
        .filter(|entry| {
            action_banner(entry.status, progress_of.get(&entry.status.request_id)).family
                == "waiting"
        })
        .count()
}

// ---------------------------------------------------------------------------
// View models — pre-formatted strings only; askama auto-escapes every
// interpolation (`.html` templates) and `|urlencode_strict` percent-encodes
// the one value that becomes a path segment.
// ---------------------------------------------------------------------------

fn ts(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn opt_ts(at: Option<&DateTime<Utc>>) -> String {
    at.map_or_else(|| "-".to_owned(), ts)
}

fn opt_text(value: Option<&str>) -> String {
    value.map_or_else(|| "-".to_owned(), str::to_owned)
}

fn cost(cost_usd: f64) -> String {
    format!("{cost_usd:.2}")
}

/// One index row (also the detail header). Full values (`request_id`,
/// `ticket_path`, ISO timestamps) feed `href`/`title` attributes;
/// shortened/relative forms are display text only (discovery §5.3/§5.4).
struct RunRowView {
    request_id: String,
    request_id_short: String,
    /// Lineage: the planning run that dispatched this execution run
    /// (durable `execution_dispatches` row). MAMBO-5-12: rendered only
    /// for orphan rows — as flagged plain text, never a dead link.
    parent: Option<LineageLink>,
    /// MAMBO-5-12 (AC5): an execution run whose plan is not in the run
    /// universe — it keeps its own row, honestly flagged.
    orphan: bool,
    /// MAMBO-5-12 (AC5): the pipeline's execution runs, newest first,
    /// folded into this plan row (each links to the unified page anchor).
    pipeline_children: Vec<LineageLink>,
    /// MAMBO-5-12: the run whose liveness this row reports — the
    /// furthest-plane run of a collapsed pipeline, the run itself
    /// otherwise. Heartbeats key off this id.
    live_id: String,
    workflow_type: String,
    ticket_path: String,
    ticket_stem: String,
    risk_tier: String,
    queue: &'static str,
    queue_class: &'static str,
    sub_status: String,
    first_activity_at: String,
    first_activity_age: String,
    last_activity_at: String,
    last_activity_age: String,
    evidence_record_count: i64,
    /// Live stage-pipeline progress; `None` for workflows without a known
    /// pipeline (the strip simply does not render).
    progress: Option<ProgressView>,
    /// SALSA-3-41 attribution heartbeat; `Some` for in-flight runs only
    /// (the only queue with an open stage), attached after construction
    /// by [`attach_heartbeats`].
    heartbeat: Option<HeartbeatView>,
    /// 2026-12-06 amendment (gap #94): exactly one plain-language action
    /// banner per run — working / waiting on operator / ended — derived
    /// from the frozen queue/sub-status classification, presentation only.
    banner: ActionBanner,
    /// Material-change fingerprint the polling client compares; durations
    /// and ages are deliberately excluded so pure clock advance never
    /// reads as change.
    fingerprint: String,
}

impl RunRowView {
    fn from_summary(summary: &RunSummary, now: DateTime<Utc>) -> Self {
        Self {
            request_id: summary.request_id.clone(),
            request_id_short: present::short_request_id(&summary.request_id),
            parent: summary
                .parent_request_id
                .as_deref()
                .map(LineageLink::for_request),
            orphan: false,
            pipeline_children: Vec::new(),
            live_id: summary.request_id.clone(),
            workflow_type: summary.workflow_type.clone(),
            ticket_path: summary.ticket_path.clone(),
            ticket_stem: present::ticket_stem(&summary.ticket_path),
            risk_tier: summary.risk_tier.clone(),
            queue: summary.queue.as_str(),
            queue_class: present::queue_class(summary.queue.as_str()),
            sub_status: summary.sub_status.label().to_owned(),
            first_activity_at: ts(&summary.first_activity_at),
            first_activity_age: present::relative_age(now, summary.first_activity_at),
            last_activity_at: ts(&summary.last_activity_at),
            last_activity_age: present::relative_age(now, summary.last_activity_at),
            evidence_record_count: summary.evidence_record_count,
            progress: None,
            heartbeat: None,
            banner: action_banner(summary, None),
            fingerprint: format!(
                "{}|{}|{}|{}",
                summary.queue.as_str(),
                summary.sub_status.label(),
                summary.evidence_record_count,
                summary.last_activity_at.timestamp_micros(),
            ),
        }
    }

    /// Attaches the run's progress view, folds its signature into the
    /// change fingerprint, and lets the view refine the action banner
    /// (active-stage naming, resumed escalations — presentation only).
    fn with_progress(mut self, summary: &RunSummary, progress: Option<ProgressView>) -> Self {
        if let Some(view) = progress {
            self.banner = action_banner(summary, Some(&view));
            self.fingerprint = format!("{}|{}", self.fingerprint, view.signature);
            self.progress = Some(view);
        }
        self
    }
}

/// One pipeline in the run listing (MAMBO-5-12): the leader run that owns
/// the row, the run whose status the row reports, and the execution
/// children folded into it.
struct PipelineEntry<'a> {
    /// The run the row names and links: the plan run of a pipeline, or
    /// the run itself when it has no resolvable lineage.
    leader: &'a RunSummary,
    /// The furthest-plane run: the most recently active execution child
    /// when any was dispatched, otherwise the leader itself. Its queue,
    /// sub-status, banner, progress, and heartbeat carry the row.
    status: &'a RunSummary,
    /// The leader's execution children, most recently active first.
    children: Vec<&'a RunSummary>,
    /// An execution run whose plan is not in the run universe.
    orphan: bool,
}

/// Rolls the listing up into one entry per pipeline (MAMBO-5-12, AC5):
/// an execution run whose plan is in the same universe folds into that
/// plan's entry and never gets its own; an execution run whose plan is
/// unresolvable keeps its own entry, flagged as an orphan. An entry is
/// emitted at the position of its most recently active member (the
/// listing is most-recent-first), so collapsing never pushes fresh
/// activity down the page below unrelated older runs.
fn pipeline_entries(summaries: &[RunSummary]) -> Vec<PipelineEntry<'_>> {
    let ids: HashSet<&str> = summaries
        .iter()
        .map(|summary| summary.request_id.as_str())
        .collect();
    let mut children_of: HashMap<&str, Vec<&RunSummary>> = HashMap::new();
    for summary in summaries {
        if let Some(parent) = summary.parent_request_id.as_deref()
            && ids.contains(parent)
        {
            children_of.entry(parent).or_default().push(summary);
        }
    }
    let mut emitted: HashSet<&str> = HashSet::with_capacity(summaries.len());
    let mut entries = Vec::new();
    for summary in summaries {
        let leader_id = summary
            .parent_request_id
            .as_deref()
            .filter(|parent| ids.contains(parent))
            .unwrap_or(summary.request_id.as_str());
        if !emitted.insert(leader_id) {
            continue; // pipeline already emitted at its newest member
        }
        let leader = summaries
            .iter()
            .find(|candidate| candidate.request_id == leader_id)
            .expect("pipeline leader is in the universe");
        let children = children_of.remove(leader_id).unwrap_or_default();
        // Listing order is most-recent-first, so the first child is the
        // most recently active — the furthest plane's current truth.
        let status = children.first().copied().unwrap_or(leader);
        let orphan = leader.parent_request_id.is_some();
        entries.push(PipelineEntry {
            leader,
            status,
            children,
            orphan,
        });
    }
    entries
}

/// MAMBO-5-12 (AC5): one index row per pipeline. The row keeps the plan
/// run's identity (id, link, ticket, workflow, tier, first activity) and
/// carries the furthest plane's status: the newest child's queue and
/// sub-status, its banner (real request id in any operator command), its
/// progress strip, and its heartbeat. Evidence counts sum across the
/// pipeline and last activity is the pipeline's newest, so the change
/// fingerprint reacts to movement in either plane. The `?queue=` filter
/// applies to the row's effective (furthest-plane) queue.
fn lineage_rows(
    summaries: &[RunSummary],
    filter: Option<Queue>,
    now: DateTime<Utc>,
    progress_of: &HashMap<String, ProgressView>,
) -> Vec<RunRowView> {
    pipeline_entries(summaries)
        .into_iter()
        .filter(|entry| filter.is_none_or(|queue| queue == entry.status.queue))
        .map(|entry| pipeline_row(&entry, now, progress_of))
        .collect()
}

/// Builds the collapsed row for one pipeline entry.
fn pipeline_row(
    entry: &PipelineEntry<'_>,
    now: DateTime<Utc>,
    progress_of: &HashMap<String, ProgressView>,
) -> RunRowView {
    let mut display = entry.leader.clone();
    display.queue = entry.status.queue;
    display.sub_status = entry.status.sub_status.clone();
    for child in &entry.children {
        display.last_activity_at = display.last_activity_at.max(child.last_activity_at);
        display.evidence_record_count += child.evidence_record_count;
    }
    let mut row = RunRowView::from_summary(&display, now);
    // The banner always speaks for the status run (its request id is the
    // one an operator command must name), with or without a strip.
    row.banner = action_banner(entry.status, None);
    let mut row = row.with_progress(
        entry.status,
        progress_of.get(&entry.status.request_id).cloned(),
    );
    row.live_id = entry.status.request_id.clone();
    row.orphan = entry.orphan;
    row.pipeline_children = entry
        .children
        .iter()
        .map(|child| LineageLink::for_request(&child.request_id))
        .collect();
    row
}

/// A lineage link to a related run: full id for `href`/`title`, shortened
/// form as display text (discovery §5.3).
struct LineageLink {
    request_id: String,
    request_id_short: String,
}

impl LineageLink {
    fn for_request(request_id: &str) -> Self {
        Self {
            request_id: request_id.to_owned(),
            request_id_short: present::short_request_id(request_id),
        }
    }
}

/// One `name: value` pair inside a rendered timeline event.
struct EventField {
    name: &'static str,
    value: String,
}

/// One timeline event, flattened for rendering. `stage` is populated
/// only for [`TimelineEvent::Stage`] (enhanced timeline treatment,
/// discovery §5.5); every other variant keeps its generic field list
/// with content and order unchanged.
struct EventView {
    kind: &'static str,
    at: String,
    age: String,
    stage: Option<StageView>,
    fields: Vec<EventField>,
}

/// MAMBO-5-12 (AC3): one rendered timeline entry — the event plus the
/// plane label it belongs to. On a unified pipeline page the plan's and
/// every execution generation's events merge into one time-ordered
/// timeline and each entry names its plane; a run without children keeps
/// an unlabeled timeline, byte-identical to before.
struct TimelineEntryView {
    /// `plan`, `execution`, or `execution <short-id>` (multi-generation);
    /// empty when the timeline is not merged.
    plane: String,
    /// CSS class for the plane badge; empty when the timeline is not
    /// merged.
    plane_class: &'static str,
    event: EventView,
}

/// The event's instant — the merge key of the unified timeline. Every
/// [`TimelineEvent`] variant carries `at`.
const fn event_at(event: &TimelineEvent) -> DateTime<Utc> {
    match event {
        TimelineEvent::Stage { at, .. }
        | TimelineEvent::Approval { at, .. }
        | TimelineEvent::Consumption { at, .. }
        | TimelineEvent::Escalation { at, .. }
        | TimelineEvent::Disposition { at, .. }
        | TimelineEvent::UnreadableRecord { at, .. }
        | TimelineEvent::UnattributedStageSpend { at, .. }
        | TimelineEvent::Resume { at, .. } => *at,
    }
}

/// One artifact inside a stage event: display text (schema-aware
/// shortening, discovery §5.3) plus the full original value for `title`,
/// and a `/artifacts/<digest>` link whenever the value is a well-formed
/// digest.
struct ArtifactView {
    display: String,
    full: String,
    href: Option<String>,
}

/// The enhanced stage-event view: prominent name, verdict badge class,
/// muted metadata line, collapsed defects, artifact sub-list.
struct StageView {
    name: String,
    verdict: String,
    verdict_class: &'static str,
    started_at: String,
    started_age: String,
    ended_at: String,
    ended_age: String,
    meta: String,
    defects: Vec<String>,
    artifacts: Vec<ArtifactView>,
}

fn field(name: &'static str, value: String) -> EventField {
    EventField { name, value }
}

fn spend_fields(fields: &mut Vec<EventField>, spend: &RunSpend) {
    fields.push(field("cost_usd", cost(spend.cost_usd)));
    fields.push(field("input_tokens", spend.input_tokens.to_string()));
    fields.push(field(
        "cached_input_tokens",
        spend.cached_input_tokens.to_string(),
    ));
    fields.push(field("output_tokens", spend.output_tokens.to_string()));
    fields.push(field("invocations", spend.invocations.to_string()));
}

fn joined(values: &[String]) -> String {
    if values.is_empty() {
        "-".to_owned()
    } else {
        values.join(", ")
    }
}

impl EventView {
    #[allow(clippy::too_many_lines)]
    fn from_event(event: &TimelineEvent, now: DateTime<Utc>) -> Self {
        match event {
            TimelineEvent::Stage {
                at,
                stage_id,
                name,
                stage_kind,
                verdict,
                verdict_kind,
                attempts,
                started_at,
                ended_at,
                execution_plane,
                defects,
                artifacts,
                model_invocations,
                spend,
                schema_version,
            } => {
                let mut meta = vec![
                    format!("kind: {stage_kind} ({verdict_kind})"),
                    format!("attempts: {attempts}"),
                    format!("plane: {}", opt_text(execution_plane.as_deref())),
                    format!("model invocations: {}", model_invocations.len()),
                ];
                if let Some(spend) = spend {
                    meta.push(format!("cost: {}", present::format_usd(spend.cost_usd)));
                    meta.push(format!("in: {}", present::group_i64(spend.input_tokens)));
                    meta.push(format!(
                        "cached: {}",
                        present::group_i64(spend.cached_input_tokens)
                    ));
                    meta.push(format!("out: {}", present::group_i64(spend.output_tokens)));
                    meta.push(format!(
                        "invocations: {}",
                        present::group_i64(spend.invocations)
                    ));
                }
                meta.push(format!("stage_id: {stage_id}"));
                meta.push(schema_version.clone());
                Self {
                    kind: "stage",
                    at: ts(at),
                    age: present::relative_age(now, *at),
                    stage: Some(StageView {
                        name: name.clone(),
                        verdict: verdict.clone(),
                        verdict_class: present::verdict_class(verdict),
                        started_at: ts(started_at),
                        started_age: present::relative_age(now, *started_at),
                        ended_at: ts(ended_at),
                        ended_age: present::relative_age(now, *ended_at),
                        meta: meta.join(" · "),
                        defects: defects.clone(),
                        artifacts: artifacts
                            .iter()
                            .map(|artifact| {
                                let (display, full) =
                                    present::artifact_display(artifact, schema_version);
                                let href = present::artifact_href(artifact);
                                ArtifactView {
                                    display,
                                    full,
                                    href,
                                }
                            })
                            .collect(),
                    }),
                    fields: Vec::new(),
                }
            }
            TimelineEvent::Approval {
                at,
                approval_id,
                gate,
                state,
                approver,
                approved_digest,
                consumer_key,
                state_changed_by,
                granted_at,
                state_changed_at,
            } => Self {
                kind: "approval",
                at: ts(at),
                age: present::relative_age(now, *at),
                stage: None,
                fields: vec![
                    field("approval_id", approval_id.clone()),
                    field("gate", gate.clone()),
                    field("state", state.clone()),
                    field("approver", opt_text(approver.as_deref())),
                    field("approved_digest", opt_text(approved_digest.as_deref())),
                    field("consumer_key", opt_text(consumer_key.as_deref())),
                    field("state_changed_by", opt_text(state_changed_by.as_deref())),
                    field("granted_at", ts(granted_at)),
                    field("state_changed_at", opt_ts(state_changed_at.as_ref())),
                ],
            },
            TimelineEvent::Consumption {
                at,
                approval_id,
                gate,
                approved_digest,
                consumer_key,
                consumed_at,
            } => Self {
                kind: "consumption",
                at: ts(at),
                age: present::relative_age(now, *at),
                stage: None,
                fields: vec![
                    field("approval_id", approval_id.clone()),
                    field("gate", gate.clone()),
                    field("approved_digest", approved_digest.clone()),
                    field("consumer_key", consumer_key.clone()),
                    field("consumed_at", ts(consumed_at)),
                ],
            },
            TimelineEvent::Escalation {
                at,
                gate,
                iterations,
                defects,
                disposition,
            } => {
                let mut fields = vec![
                    field("gate", gate.clone()),
                    field("iterations", iterations.to_string()),
                    field("defects", joined(defects)),
                ];
                match disposition {
                    Some(EscalationDisposition {
                        text,
                        author,
                        ruling,
                        defect_digests,
                    }) => {
                        fields.push(field("disposition_text", text.clone()));
                        fields.push(field("disposition_author", author.clone()));
                        fields.push(field("disposition_ruling", ruling.clone()));
                        fields.push(field("disposition_defect_digests", joined(defect_digests)));
                    }
                    None => fields.push(field("disposition", "-".to_owned())),
                }
                Self {
                    kind: "escalation",
                    at: ts(at),
                    age: present::relative_age(now, *at),
                    stage: None,
                    fields,
                }
            }
            TimelineEvent::Disposition {
                at,
                artifact_digest,
                author,
                resolves_evidence_seq,
                resolves_record_hash,
            } => Self {
                kind: "disposition",
                at: ts(at),
                age: present::relative_age(now, *at),
                stage: None,
                fields: vec![
                    field("artifact_digest", artifact_digest.clone()),
                    field("author", author.clone()),
                    field("resolves_evidence_seq", resolves_evidence_seq.to_string()),
                    field("resolves_record_hash", resolves_record_hash.clone()),
                ],
            },
            TimelineEvent::UnreadableRecord {
                at,
                seq,
                record_hash,
                detail,
            } => Self {
                kind: "unreadable-record",
                at: ts(at),
                age: present::relative_age(now, *at),
                stage: None,
                fields: vec![
                    field("seq", seq.to_string()),
                    field("record_hash", record_hash.clone()),
                    field("detail", detail.clone()),
                ],
            },
            TimelineEvent::UnattributedStageSpend {
                at,
                stage_id,
                spend,
            } => {
                let mut fields = vec![field("stage_id", stage_id.clone())];
                spend_fields(&mut fields, spend);
                Self {
                    kind: "unattributed-stage-spend",
                    at: ts(at),
                    age: present::relative_age(now, *at),
                    stage: None,
                    fields,
                }
            }
            TimelineEvent::Resume { at, basis, pin } => Self {
                kind: "resume",
                at: ts(at),
                age: present::relative_age(now, *at),
                stage: None,
                fields: vec![
                    field("basis", basis.clone()),
                    field("pin", pin.clone().unwrap_or_else(|| "-".to_owned())),
                ],
            },
        }
    }
}

/// The detail page's view: the summary row, the timeline rendered
/// newest-first (the library's chronological order reversed, so the most
/// recent activity is always at the top of the page), and the request
/// spend total (library-produced aggregate rendered verbatim — never
/// re-summed, lib.rs invariant). `refresh` drives the zero-JS
/// auto-refresh meta tag (active runs only); `stopped` is the prominent
/// stopped/undetermined banner for terminal and escalated runs.
struct DetailView {
    summary: RunRowView,
    events: Vec<TimelineEntryView>,
    spend: SpendTotalsView,
    refresh: bool,
    stopped: Option<String>,
    /// Lineage: every execution run this plan dispatched, grouped on the
    /// unified pipeline page as generations (newest first) so the full
    /// pipeline path reads on one page.
    children: Vec<ChildRunView>,
    /// MAMBO-5-12 (AC1): the unified pipeline strip — one strip spanning
    /// both planes, the plan plane (every planning stage the run
    /// recorded) followed by the newest generation's execution plane.
    /// Empty when the run dispatched no execution: a plan-only page
    /// renders its existing strip unchanged.
    planes: Vec<PlaneStrip>,
    /// MAMBO-5-12 (AC4): pipeline spend — total plus the per-plane split.
    /// `None` when the run dispatched no execution (the single-run spend
    /// table renders unchanged).
    pipeline_spend: Option<PipelineSpendView>,
    /// MAMBO-5-10: the run's full stage attempt history — every durable
    /// `execution_operations` row in dispatch order with its outcome and
    /// attributed cost, each linking to the per-stage inspection view
    /// (AC4). Empty renders nothing: runs without attempts keep the
    /// existing layout unchanged.
    attempts: Vec<AttemptView>,
    /// SALSA-3-42: one link per probabilistic stage with persisted
    /// transcript chunks. Empty renders nothing.
    transcripts: Vec<TranscriptLinkView>,
    /// MAMBO-6-07: the advisory ticket-shape recommendation submission
    /// recorded as request measures, rendered read-only. `None` (no
    /// recorded measures, or a schema without the table) renders
    /// nothing: the existing layout is unchanged.
    shape: Option<shape::ShapeAdvisoryView>,
}

impl DetailView {
    fn from_detail(
        detail: &RunDetail,
        children: &[RunDetail],
        progress_of: &HashMap<String, ProgressView>,
        facts: &[StageFact],
        now: DateTime<Utc>,
    ) -> Self {
        let generations = children.len();
        let mut child_views: Vec<ChildRunView> = children
            .iter()
            .enumerate()
            .map(|(index, child)| {
                ChildRunView::from_detail(child, progress_of, now, index + 1, generations)
            })
            .collect();
        // Newest generation first: the live plane leads the page.
        child_views.reverse();
        // The plan page keeps refreshing while any inlined execution run
        // is still moving, even after the plan request itself settled.
        let refresh =
            queue_active(detail.summary.queue) || child_views.iter().any(|child| child.active);
        // MAMBO-5-12 (AC3): with dispatched executions, both planes'
        // events merge into one time-ordered timeline (newest first),
        // each entry labeled with its plane — every entry of every plane,
        // none dropped. Without children the timeline is unchanged.
        let events: Vec<TimelineEntryView> = if children.is_empty() {
            detail
                .events
                .iter()
                .rev()
                .map(|event| TimelineEntryView {
                    plane: String::new(),
                    plane_class: "",
                    event: EventView::from_event(event, now),
                })
                .collect()
        } else {
            let mut tagged: Vec<(DateTime<Utc>, String, &TimelineEvent)> = detail
                .events
                .iter()
                .map(|event| (event_at(event), "plan".to_owned(), event))
                .collect();
            for child in children {
                let label = execution_plane_label(&child.summary.request_id, generations);
                tagged.extend(
                    child
                        .events
                        .iter()
                        .map(|event| (event_at(event), label.clone(), event)),
                );
            }
            // Stable sort: same-instant entries keep plan-before-child,
            // older-generation-before-newer insertion order.
            tagged.sort_by_key(|entry| std::cmp::Reverse(entry.0));
            tagged
                .into_iter()
                .map(|(_, plane, event)| {
                    let plane_class = if plane == "plan" {
                        "plane-plan"
                    } else {
                        "plane-exec"
                    };
                    TimelineEntryView {
                        plane,
                        plane_class,
                        event: EventView::from_event(event, now),
                    }
                })
                .collect()
        };
        // MAMBO-5-12 (AC1): the unified strip spans both planes — every
        // planning stage the run recorded, then the newest generation's
        // execution stages (whose chips keep their per-stage links).
        let planes: Vec<PlaneStrip> = if children.is_empty() {
            Vec::new()
        } else {
            let canonical = progress_of
                .get(&detail.summary.request_id)
                .map(|view| view.segments.clone())
                .unwrap_or_default();
            let newest = children.last();
            let execution = newest
                .and_then(|child| progress_of.get(&child.summary.request_id))
                .map(|view| view.segments.clone())
                .unwrap_or_default();
            let execution_label = match (generations, newest) {
                (n, Some(child)) if n > 1 => format!(
                    "execution — generation {n} of {n} ({})",
                    present::short_request_id(&child.summary.request_id)
                ),
                _ => "execution".to_owned(),
            };
            vec![
                PlaneStrip {
                    label: "plan".to_owned(),
                    segments: plan_plane_segments(&canonical, facts),
                },
                PlaneStrip {
                    label: execution_label,
                    segments: execution,
                },
            ]
        };
        // MAMBO-5-12 (AC4): the pipeline totals — each plane's number is
        // the library's own per-run aggregate rendered verbatim; the
        // pipeline total is their presentation-level sum (a cross-run
        // aggregate the library deliberately does not produce).
        let pipeline_spend: Option<PipelineSpendView> = if children.is_empty() {
            None
        } else {
            let execution = spend_sum(children.iter().map(|child| &child.spend));
            let total = spend_sum([&detail.spend, &execution]);
            Some(PipelineSpendView {
                plan: SpendTotalsView::from_spend(&detail.spend),
                execution: SpendTotalsView::from_spend(&execution),
                total: SpendTotalsView::from_spend(&total),
            })
        };
        Self {
            summary: RunRowView::from_summary(&detail.summary, now).with_progress(
                &detail.summary,
                progress_of.get(&detail.summary.request_id).cloned(),
            ),
            events,
            spend: SpendTotalsView::from_spend(&detail.spend),
            refresh,
            stopped: stop_banner(detail),
            children: child_views,
            planes,
            pipeline_spend,
            attempts: Vec::new(),
            transcripts: Vec::new(),
            shape: None,
        }
    }

    /// SALSA-3-41: attaches the live attribution heartbeat for the run's
    /// and each inlined child's open stage (fingerprint folded, AC5).
    fn with_live(
        mut self,
        heartbeats: &HashMap<String, Vec<StageHeartbeat>>,
        now: DateTime<Utc>,
    ) -> Self {
        attach_heartbeats(std::slice::from_mut(&mut self.summary), heartbeats, now);
        for child in &mut self.children {
            attach_heartbeats(std::slice::from_mut(&mut child.summary), heartbeats, now);
        }
        self
    }

    /// MAMBO-5-10: attaches the stage attempt history for the run and
    /// each inlined child (one batched read, AC4) and derives the
    /// banner's next-step note from the active stage and the recorded
    /// fix attempts/spend (AC5).
    fn with_attempts(
        mut self,
        attempts: &HashMap<String, Vec<AttemptRollup>>,
        now: DateTime<Utc>,
    ) -> Self {
        self.attempts = attempt_views(&self.summary.request_id, attempts, now);
        attach_next_step(
            &mut self.summary.banner,
            self.summary.progress.as_ref(),
            rollups_of(&self.summary.request_id, attempts),
        );
        for child in &mut self.children {
            child.attempts = attempt_views(&child.summary.request_id, attempts, now);
            attach_next_step(
                &mut child.summary.banner,
                child.summary.progress.as_ref(),
                rollups_of(&child.summary.request_id, attempts),
            );
        }
        self
    }

    /// SALSA-3-42: attaches the transcript links for the run and each
    /// inlined child (one batched read, AC5). Runs without transcript
    /// rows keep the existing layout unchanged.
    fn with_transcripts(mut self, links: &HashMap<String, Vec<TranscriptLink>>) -> Self {
        self.transcripts = transcript_link_views(&self.summary.request_id, links);
        for child in &mut self.children {
            child.transcripts = transcript_link_views(&child.summary.request_id, links);
        }
        self
    }

    /// MAMBO-6-07: attaches the recorded ticket-shape advisory (one
    /// capability-gated read). `None` renders nothing.
    fn with_shape(mut self, shape: Option<shape::ShapeAdvisoryView>) -> Self {
        self.shape = shape;
        self
    }
}

fn transcript_link_views(
    request_id: &str,
    links: &HashMap<String, Vec<TranscriptLink>>,
) -> Vec<TranscriptLinkView> {
    links
        .get(request_id)
        .into_iter()
        .flatten()
        .map(|link| TranscriptLinkView::from_link(request_id, link))
        .collect()
}

/// SALSA-3-42 — one agent-transcript link on the detail page: the
/// stage's name and attempt, live/closed state, and chunk count. The
/// template builds the href with `|urlencode_strict` (the established
/// link discipline).
struct TranscriptLinkView {
    request_id: String,
    stage_id: String,
    stage_name: String,
    role_label: String,
    role_class: &'static str,
    attempt: i64,
    open: bool,
    chunks: i64,
}

impl TranscriptLinkView {
    fn from_link(request_id: &str, link: &TranscriptLink) -> Self {
        let (role_label, role_class) = present::stage_role(&link.stage_name);
        Self {
            request_id: request_id.to_owned(),
            stage_id: link.stage_id.clone(),
            stage_name: link.stage_name.clone(),
            role_label,
            role_class,
            attempt: link.attempt,
            open: link.open,
            chunks: link.chunks,
        }
    }
}

/// The run's rollups, or the empty slice when none were recorded.
fn rollups_of<'a>(
    request_id: &str,
    attempts: &'a HashMap<String, Vec<AttemptRollup>>,
) -> &'a [AttemptRollup] {
    attempts.get(request_id).map_or(&[], Vec::as_slice)
}

/// MAMBO-5-10 (AC5): sets the working banner's next-step note from the
/// pulsing (active) progress segment and the recorded fix attempts and
/// spend. Non-working banners — waiting on operator, ended — carry no
/// next step; the note is presentation only and excluded from the
/// material-change fingerprint by construction.
fn attach_next_step(
    banner: &mut ActionBanner,
    progress: Option<&ProgressView>,
    rollups: &[AttemptRollup],
) {
    if banner.family != "working" {
        return;
    }
    let Some(active) = progress.and_then(|progress| {
        progress
            .segments
            .iter()
            .find(|segment| segment.pulse)
            .map(|segment| segment.name)
    }) else {
        return;
    };
    let fix: Vec<&AttemptRollup> = rollups
        .iter()
        .filter(|rollup| rollup.stage_name == "fix")
        .collect();
    let fix_spent = fix.iter().filter_map(|rollup| rollup.cost_usd).sum();
    banner.next = progress::next_step_note(active, fix.len() as u64, fix_spent);
}

/// Dispatch order, matching the pipeline's own sequence: the attempt
/// history reads top-to-bottom as the run actually unfolded (AC4).
fn attempt_views(
    request_id: &str,
    attempts: &HashMap<String, Vec<AttemptRollup>>,
    now: DateTime<Utc>,
) -> Vec<AttemptView> {
    let rollups = rollups_of(request_id, attempts);
    rollups
        .iter()
        .enumerate()
        .map(|(index, rollup)| {
            let mut view = AttemptView::from_rollup(request_id, rollup, now);
            view.loop_note = debug_loop_note(&rollups[..index], rollup);
            view
        })
        .collect()
}

/// MAMBO-5-12 (AC2): a `fix` attempt is the debug loop's response to the
/// gate verdict that provoked it — the nearest preceding completed test
/// or review attempt. The note keeps each test verdict legibly adjacent
/// to the fix it provoked even when generations interleave other stages.
/// Presentation only; no note when no provoking verdict is on record.
fn debug_loop_note(prior: &[AttemptRollup], current: &AttemptRollup) -> String {
    if current.stage_name != "fix" {
        return String::new();
    }
    for rollup in prior.iter().rev() {
        if rollup.open || !matches!(rollup.stage_name.as_str(), "test" | "review") {
            continue;
        }
        let Some(verdict) = rollup.verdict.as_deref() else {
            continue;
        };
        return match (rollup.stage_name.as_str(), verdict) {
            ("test", "fail") => {
                format!("debug loop — fixing test attempt {} (fail)", rollup.attempt)
            }
            ("review", "hold") => format!(
                "debug loop — fixing review attempt {} (hold)",
                rollup.attempt
            ),
            _ => String::new(),
        };
    }
    String::new()
}

/// MAMBO-5-10 — one durable `execution_operations` row on the detail
/// page's stage attempt history: stage name, attempt, dispatch and
/// completion instants (relative age as display text, RFC 3339 in
/// `title`), the recorded outcome, and the attributed cost. An open row
/// renders honestly as `in progress`. Each row links to the per-stage
/// inspection view.
struct AttemptView {
    request_id: String,
    stage_name: String,
    role_label: String,
    role_class: &'static str,
    attempt: i64,
    outcome: String,
    outcome_class: &'static str,
    /// Attributed model spend for this attempt; `-` when none recorded.
    cost: String,
    dispatched_at: String,
    dispatched_age: String,
    /// RFC 3339 completion instant; `-` while the attempt is open.
    completed_at: String,
    /// Relative completion age; empty while the attempt is open (the
    /// template renders the completion fragment only when present).
    completed_age: String,
    /// MAMBO-5-12 (AC2): the deterministic test stage launches no agent;
    /// its rows say so instead of implying a missing transcript.
    deterministic: bool,
    /// MAMBO-5-12 (AC2): debug-loop annotation on fix attempts — names
    /// the test/review verdict that provoked this fix. Empty otherwise.
    loop_note: String,
}

impl AttemptView {
    fn from_rollup(request_id: &str, rollup: &AttemptRollup, now: DateTime<Utc>) -> Self {
        let outcome = match (&rollup.verdict, rollup.open) {
            (Some(verdict), _) => verdict.clone(),
            (None, false) => "completed".to_owned(),
            (None, true) => "in progress".to_owned(),
        };
        let outcome_class = match &rollup.verdict {
            Some(verdict) => present::verdict_class(verdict),
            None => "verdict-neutral",
        };
        let (role_label, role_class) = present::stage_role(&rollup.stage_name);
        Self {
            request_id: request_id.to_owned(),
            stage_name: rollup.stage_name.clone(),
            role_label,
            role_class,
            attempt: rollup.attempt,
            outcome,
            outcome_class,
            cost: rollup
                .cost_usd
                .map_or_else(|| "-".to_owned(), present::format_usd),
            dispatched_at: ts(&rollup.dispatched_at),
            dispatched_age: present::relative_age(now, rollup.dispatched_at),
            completed_at: opt_ts(rollup.completed_at.as_ref()),
            completed_age: rollup
                .completed_at
                .map_or_else(String::new, |at| present::relative_age(now, at)),
            deterministic: stage::is_deterministic(&rollup.stage_name),
            loop_note: String::new(),
        }
    }
}

fn queue_active(queue: Queue) -> bool {
    matches!(queue, Queue::InFlight | Queue::AwaitingRatification)
}

/// MAMBO-5-12: one plane of the unified pipeline strip — its label and
/// its display-ready segments (execution chips keep their per-stage
/// links from the child run's own progress derivation).
struct PlaneStrip {
    label: String,
    segments: Vec<SegmentView>,
}

/// MAMBO-5-12 (AC4): pipeline spend — the per-plane split (each the
/// library's own per-run aggregate, rendered verbatim) and the pipeline
/// total (their presentation-level sum).
struct PipelineSpendView {
    plan: SpendTotalsView,
    execution: SpendTotalsView,
    total: SpendTotalsView,
}

/// Sums per-run spend aggregates into a cross-run presentation total.
fn spend_sum<'a>(parts: impl IntoIterator<Item = &'a RunSpend>) -> RunSpend {
    let mut total = RunSpend::zero();
    for part in parts {
        total.cost_usd += part.cost_usd;
        total.input_tokens += part.input_tokens;
        total.cached_input_tokens += part.cached_input_tokens;
        total.output_tokens += part.output_tokens;
        total.invocations += part.invocations;
    }
    total
}

/// The merged timeline's plane label for one execution generation: the
/// bare plane name when the pipeline has a single generation, the plane
/// plus the generation's short id when re-arms made it ambiguous.
fn execution_plane_label(request_id: &str, generations: usize) -> String {
    if generations > 1 {
        format!("execution {}", present::short_request_id(request_id))
    } else {
        "execution".to_owned()
    }
}

/// One dispatched execution run grouped on its plan run's unified page:
/// linked header with current queue/sub-status and generation ordinal,
/// its stopped note when terminal, and its attempt history. Its timeline
/// events merge into the page's unified timeline (never rendered here).
struct ChildRunView {
    summary: RunRowView,
    stopped: Option<String>,
    active: bool,
    /// MAMBO-5-12 (AC7): dispatch ordinal of this generation (1-based).
    generation: usize,
    /// Total generations the plan dispatched.
    generations: usize,
    /// MAMBO-5-10: the child's own stage attempt history rows (AC4).
    attempts: Vec<AttemptView>,
    /// SALSA-3-42: the child's own transcript links.
    transcripts: Vec<TranscriptLinkView>,
}

impl ChildRunView {
    fn from_detail(
        detail: &RunDetail,
        progress_of: &HashMap<String, ProgressView>,
        now: DateTime<Utc>,
        generation: usize,
        generations: usize,
    ) -> Self {
        Self {
            summary: RunRowView::from_summary(&detail.summary, now).with_progress(
                &detail.summary,
                progress_of.get(&detail.summary.request_id).cloned(),
            ),
            stopped: stop_banner(detail),
            active: queue_active(detail.summary.queue),
            generation,
            generations,
            attempts: Vec::new(),
            transcripts: Vec::new(),
        }
    }
}

/// The stopped/undetermined banner text for a run that is no longer
/// moving. Escalated and terminal queues both count as stopped; when the
/// latest record is unreadable the banner says the run state cannot be
/// determined and why, instead of letting a stale queue badge stand
/// alone.
fn stop_banner(detail: &RunDetail) -> Option<String> {
    match detail.summary.queue {
        Queue::InFlight | Queue::AwaitingRatification => None,
        Queue::Escalated => Some(match &detail.summary.sub_status {
            SubStatus::Unreadable => {
                let reason = detail
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        TimelineEvent::UnreadableRecord { seq, detail, .. } => Some((*seq, detail)),
                        _ => None,
                    })
                    .max_by_key(|(seq, _)| *seq)
                    .map(|(_, detail)| detail.clone());
                match reason {
                    Some(reason) => format!(
                        "Run state cannot be determined: the latest evidence record is \
                         unreadable ({reason})."
                    ),
                    None => "Run state cannot be determined: the latest evidence record is \
                             unreadable."
                        .to_owned(),
                }
            }
            SubStatus::EscalationGate(gate) => {
                format!("This run has stopped: escalated at gate {gate}.")
            }
            other => format!("This run has stopped: escalated ({}).", other.label()),
        }),
        Queue::Terminal => Some(format!(
            "This run has stopped: {}.",
            detail.summary.sub_status.label()
        )),
    }
}

/// One [`RunSpend`] aggregate, pre-formatted (`$`-prefixed two-decimal
/// cost, locale-plain grouped integers — discovery §5.6). The library
/// aggregates are formatted verbatim, never re-summed.
struct SpendTotalsView {
    cost_usd: String,
    input_tokens: String,
    cached_input_tokens: String,
    output_tokens: String,
    invocations: String,
}

impl SpendTotalsView {
    fn from_spend(spend: &RunSpend) -> Self {
        Self {
            cost_usd: present::format_usd(spend.cost_usd),
            input_tokens: present::group_i64(spend.input_tokens),
            cached_input_tokens: present::group_i64(spend.cached_input_tokens),
            output_tokens: present::group_i64(spend.output_tokens),
            invocations: present::group_i64(spend.invocations),
        }
    }
}

struct RequestSpendView {
    request_id: String,
    request_id_short: String,
    totals: SpendTotalsView,
}

struct SpendGroupView {
    ticket_path: String,
    ticket_stem: String,
    totals: SpendTotalsView,
    requests: Vec<RequestSpendView>,
}

/// One by-model breakdown row, pre-formatted like every other spend view.
struct ModelSpendView {
    provider: String,
    model: String,
    totals: SpendTotalsView,
}

impl ModelSpendView {
    fn from_spend(spend: &ModelSpend) -> Self {
        Self {
            provider: spend.provider.clone(),
            model: spend.model.clone(),
            totals: SpendTotalsView::from_spend(&spend.totals),
        }
    }
}

/// One by-stage breakdown row, pre-formatted like every other spend view.
struct StageSpendView {
    stage_name: String,
    totals: SpendTotalsView,
}

impl StageSpendView {
    fn from_spend(spend: &StageSpend) -> Self {
        Self {
            stage_name: spend.stage_name.clone(),
            totals: SpendTotalsView::from_spend(&spend.totals),
        }
    }
}

struct SpendReportView {
    groups: Vec<SpendGroupView>,
    total: SpendTotalsView,
    models: Vec<ModelSpendView>,
    stages: Vec<StageSpendView>,
}

impl SpendReportView {
    fn from_report(report: &SpendReport) -> Self {
        Self {
            models: report
                .models
                .iter()
                .map(ModelSpendView::from_spend)
                .collect(),
            stages: report
                .stages
                .iter()
                .map(StageSpendView::from_spend)
                .collect(),
            groups: report
                .groups
                .iter()
                .map(|group| SpendGroupView {
                    ticket_path: group.ticket_path.clone(),
                    ticket_stem: present::ticket_stem(&group.ticket_path),
                    totals: SpendTotalsView::from_spend(&group.totals),
                    requests: group
                        .requests
                        .iter()
                        .map(|request| RequestSpendView {
                            request_id: request.request_id.clone(),
                            request_id_short: present::short_request_id(&request.request_id),
                            totals: SpendTotalsView::from_spend(&request.totals),
                        })
                        .collect(),
                })
                .collect(),
            total: SpendTotalsView::from_spend(&report.total),
        }
    }
}

// ---------------------------------------------------------------------------
// SALSA-3-33 ticket-rollup view models.
// ---------------------------------------------------------------------------

/// One run row inside the ticket rollup: the standard index row plus the
/// take ordinal and the current marker.
struct TicketRunRowView {
    take: String,
    current: bool,
    row: RunRowView,
}

/// The highlighted current run.
struct CurrentRunView {
    request_id: String,
    request_id_short: String,
    take: String,
    queue: &'static str,
    queue_class: &'static str,
    sub_status: String,
    stage_name: String,
    stage_verdict: String,
    stage_verdict_class: &'static str,
    stage_attempts: String,
}

/// One open escalation line.
struct OpenEscalationView {
    request_id: String,
    request_id_short: String,
    gate: String,
}

/// The whole `/ticket` page in one of three shapes: candidates non-empty ⇒
/// ambiguous selector; otherwise rows empty ⇒ clean no-runs; otherwise the
/// rollup.
struct TicketStatusView {
    ticket: String,
    candidates: Vec<String>,
    rows: Vec<TicketRunRowView>,
    current: Option<CurrentRunView>,
    spend: SpendTotalsView,
    escalations: Vec<OpenEscalationView>,
}

fn opt_take(take: Option<i64>) -> String {
    take.map_or_else(|| "-".to_owned(), |take| take.to_string())
}

impl TicketStatusView {
    fn from_outcome(outcome: &TicketStatusOutcome, now: DateTime<Utc>) -> Self {
        match outcome {
            TicketStatusOutcome::Status(status) => Self::from_status(status, now),
            TicketStatusOutcome::NoRuns { ticket } => {
                Self::from_status(&TicketStatus::empty(ticket), now)
            }
            TicketStatusOutcome::Ambiguous { ticket, candidates } => Self {
                ticket: ticket.clone(),
                candidates: candidates.clone(),
                rows: Vec::new(),
                current: None,
                spend: SpendTotalsView::from_spend(&RunSpend::zero()),
                escalations: Vec::new(),
            },
        }
    }

    fn from_status(status: &TicketStatus, now: DateTime<Utc>) -> Self {
        Self {
            ticket: status.ticket_path.clone(),
            candidates: Vec::new(),
            rows: status
                .runs
                .iter()
                .map(|run| TicketRunRowView {
                    take: opt_take(run.take),
                    current: run.current,
                    row: RunRowView::from_summary(&run.summary, now),
                })
                .collect(),
            current: status.current.as_ref().map(|current| {
                let stage = current.stage.as_ref();
                CurrentRunView {
                    request_id: current.request_id.clone(),
                    request_id_short: present::short_request_id(&current.request_id),
                    take: opt_take(current.take),
                    queue: current.queue.as_str(),
                    queue_class: present::queue_class(current.queue.as_str()),
                    sub_status: current.sub_status.label().to_owned(),
                    stage_name: stage.map_or_else(|| "-".to_owned(), |s| s.name.clone()),
                    stage_verdict: stage.map_or_else(|| "-".to_owned(), |s| s.verdict.clone()),
                    stage_verdict_class: stage
                        .map_or("verdict-neutral", |s| present::verdict_class(&s.verdict)),
                    stage_attempts: stage
                        .map_or_else(|| "-".to_owned(), |s| s.attempts.to_string()),
                }
            }),
            spend: SpendTotalsView::from_spend(&status.spend),
            escalations: status
                .open_escalations
                .iter()
                .map(|escalation| OpenEscalationView {
                    request_id: escalation.request_id.clone(),
                    request_id_short: present::short_request_id(&escalation.request_id),
                    gate: escalation.gate.clone(),
                })
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// Templates.
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    depths: QueueDepths,
    filter_label: &'static str,
    /// MAMBO-6-02 (gap #94): the waiting-on-operator tally — pipelines
    /// whose action banner is the waiting family, counted over the
    /// unfiltered listing (same snapshot as the queue depths).
    owed: usize,
    /// MAMBO-6-05 — the standing first-pass-yield KPI line, absent when
    /// the connected schema predates the execution plane.
    first_pass_yield: Option<String>,
    rows: Vec<RunRowView>,
}

#[derive(Template)]
#[template(path = "detail.html")]
struct DetailTemplate {
    depths: QueueDepths,
    run: DetailView,
}

/// SALSA-3-42 — the transcript tail page's data.
struct TranscriptPageView {
    request_id_short: String,
    request_id: String,
    stage_id: String,
    stage_name: String,
    role_label: String,
    role_class: &'static str,
    /// The execution pipeline strip: every stage in dispatch order with
    /// its role label and whether it is the stage being viewed. Empty
    /// for stages outside the execution pipeline.
    pipeline: Vec<PipelineStageView>,
    attempt: i64,
    open: bool,
    shown_chunks: i64,
    total_chunks: i64,
    blocks: Vec<TranscriptBlock>,
}

/// One cell of the transcript page's pipeline position strip.
struct PipelineStageView {
    stage_name: &'static str,
    role_label: String,
    role_class: &'static str,
    current: bool,
    /// MAMBO-5-10: the stage's latest recorded attempt, when operation
    /// rows exist — the chip links to that attempt's inspection view.
    attempt: Option<i64>,
}

/// The execution pipeline strip for `stage_name`: all four execution
/// stages in dispatch order with the viewed stage marked, or empty when
/// the stage is not part of the execution pipeline. Stages with recorded
/// attempts carry their latest attempt number so the chip can link to
/// the per-stage inspection view (MAMBO-5-10).
fn pipeline_strip(stage_name: &str, rollups: &[AttemptRollup]) -> Vec<PipelineStageView> {
    if present::execution_pipeline_position(stage_name).is_none() {
        return Vec::new();
    }
    ["code", "test", "review", "fix"]
        .into_iter()
        .map(|stage| {
            let (role_label, role_class) = present::stage_role(stage);
            PipelineStageView {
                stage_name: stage,
                role_label,
                role_class,
                current: stage == stage_name,
                attempt: rollups
                    .iter()
                    .filter(|rollup| rollup.stage_name == stage)
                    .map(|rollup| rollup.attempt)
                    .max(),
            }
        })
        .collect()
}

#[derive(Template)]
#[template(path = "transcript.html")]
struct TranscriptTemplate {
    depths: QueueDepths,
    view: TranscriptPageView,
}

/// MAMBO-5-10 — the per-stage inspection page's data: one attempt's
/// operation metadata, its transcript window, and its output artifacts.
struct StagePageView {
    request_id: String,
    request_id_short: String,
    stage_name: String,
    role_label: String,
    role_class: &'static str,
    attempt: i64,
    open: bool,
    /// Frozen-contract execution kind (`probabilistic`/`deterministic`);
    /// `-` for stages outside the embedded contracts.
    kind: String,
    /// Configured harness label for probabilistic stages; `-` for
    /// deterministic ones (no agent runs at all).
    harness: String,
    outcome: String,
    outcome_class: &'static str,
    cost: String,
    dispatched_at: String,
    dispatched_age: String,
    completed_at: String,
    completed_age: String,
    stage_id: String,
    banner: ActionBanner,
    pipeline: Vec<PipelineStageView>,
    /// Deterministic stages run no agent: the transcript section renders
    /// an honest note instead of an empty window.
    deterministic: bool,
    /// The classified transcript window; `None` for deterministic stages
    /// and for attempts without persisted transcript rows.
    transcript: Option<StageTranscriptView>,
    artifacts: Vec<StageArtifactView>,
}

/// The transcript window on the per-stage page: the same bounded,
/// classified tail the transcript page renders.
struct StageTranscriptView {
    shown_chunks: i64,
    total_chunks: i64,
    blocks: Vec<TranscriptBlock>,
}

impl StagePageView {
    fn new(
        request_id: &str,
        rollup: &AttemptRollup,
        banner: ActionBanner,
        pipeline: Vec<PipelineStageView>,
        transcript: Option<&transcript::TranscriptTail>,
        artifacts: Vec<StageArtifactView>,
        now: DateTime<Utc>,
    ) -> Self {
        // Outcome/cost/instant presentation is shared with the detail
        // page's attempt history — one rendering of the same facts.
        let attempt = AttemptView::from_rollup(request_id, rollup, now);
        Self {
            request_id: request_id.to_owned(),
            request_id_short: present::short_request_id(request_id),
            stage_name: attempt.stage_name,
            role_label: attempt.role_label,
            role_class: attempt.role_class,
            attempt: attempt.attempt,
            open: rollup.open,
            kind: stage::stage_kind(&rollup.stage_name)
                .map_or_else(|| "-".to_owned(), str::to_owned),
            harness: stage::harness_label(&rollup.stage_name).unwrap_or_else(|| "-".to_owned()),
            outcome: attempt.outcome,
            outcome_class: attempt.outcome_class,
            cost: attempt.cost,
            dispatched_at: attempt.dispatched_at,
            dispatched_age: attempt.dispatched_age,
            completed_at: attempt.completed_at,
            completed_age: attempt.completed_age,
            stage_id: rollup.stage_id.clone(),
            banner,
            pipeline,
            deterministic: stage::is_deterministic(&rollup.stage_name),
            transcript: transcript.map(|tail| StageTranscriptView {
                shown_chunks: i64::try_from(tail.chunks.len()).unwrap_or(i64::MAX),
                total_chunks: tail.total_chunks,
                blocks: transcript::tail_blocks(&tail.chunks),
            }),
            artifacts,
        }
    }
}

/// MAMBO-5-10 — one output artifact on the per-stage page. The two
/// review artifacts render inline (`review.v1` as sanitized markdown,
/// `review-findings.v1` as the drift-tolerant findings table); everything
/// else — patches, bundles — lists name/digest/size only, never bytes.
struct StageArtifactView {
    name: String,
    digest: String,
    /// `/artifacts/{digest}` for well-formed digests only.
    href: Option<String>,
    /// Stored size; `-` when the artifact row is absent.
    size: String,
    markdown: Option<String>,
    findings: Option<FindingsView>,
}

impl StageArtifactView {
    fn from_output(
        output: &stage::OutputRef,
        meta: Option<&stage::ArtifactMeta>,
        content: Option<&[u8]>,
    ) -> Self {
        let markdown = (output.name == "review.v1")
            .then(|| content.map(|bytes| stage::markdown_html(&String::from_utf8_lossy(bytes))))
            .flatten();
        let findings = (output.name == "review-findings.v1")
            .then(|| content.map(stage::findings_view))
            .flatten();
        Self {
            name: output.name.clone(),
            digest: output.digest.clone(),
            href: present::artifact_href(&output.digest),
            size: meta.map_or_else(
                || "-".to_owned(),
                |meta| format!("{} bytes", meta.size_bytes),
            ),
            markdown,
            findings,
        }
    }
}

#[derive(Template)]
#[template(path = "stage.html")]
struct StageTemplate {
    depths: QueueDepths,
    view: StagePageView,
}

#[derive(Template)]
#[template(path = "spend.html")]
struct SpendTemplate {
    depths: QueueDepths,
    report: SpendReportView,
}

#[derive(Template)]
#[template(path = "ticket.html")]
struct TicketTemplate {
    depths: QueueDepths,
    view: TicketStatusView,
}

// ---------------------------------------------------------------------------
// Responses.
// ---------------------------------------------------------------------------

fn render<T: Template>(template: &T) -> Response {
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(error) => {
            eprintln!("dashboard: template rendering failed: {error}");
            internal_error_page()
        }
    }
}

fn status_page(status: StatusCode, body: &'static str) -> Response {
    (status, Html(body)).into_response()
}

fn bad_request_page() -> Response {
    status_page(
        StatusCode::BAD_REQUEST,
        "<!doctype html><html><body><h1>400 — unknown queue filter</h1>\
         <p>Valid values: in-flight, awaiting-ratification, escalated, \
         terminal.</p><p><a href=\"/\">Back to runs</a></p></body></html>",
    )
}

fn ticket_bad_request_page() -> Response {
    status_page(
        StatusCode::BAD_REQUEST,
        "<!doctype html><html><body><h1>400 — missing ticket selector</h1>\
         <p>Provide ?ticket=&lt;ticket path or short id&gt;.</p>\
         <p><a href=\"/\">Back to runs</a></p></body></html>",
    )
}

fn not_found_page() -> Response {
    status_page(
        StatusCode::NOT_FOUND,
        "<!doctype html><html><body><h1>404 — run not found</h1>\
         <p><a href=\"/\">Back to runs</a></p></body></html>",
    )
}

/// Plain-text 404 for the artifact route (a short plain message, not an
/// HTML page — the target is raw content, not a dashboard view).
fn artifact_not_found(message: &'static str) -> Response {
    (StatusCode::NOT_FOUND, message).into_response()
}

/// Generic 500 — the database detail goes to stderr, never to the page.
fn internal_error_page() -> Response {
    status_page(
        StatusCode::INTERNAL_SERVER_ERROR,
        "<!doctype html><html><body><h1>500 — dashboard unavailable</h1>\
         <p>The read model could not be served. Check the dashboard \
         logs.</p></body></html>",
    )
}

fn database_error_page(error: &RunsError) -> Response {
    eprintln!("dashboard: read model error: {error}");
    internal_error_page()
}

// ---------------------------------------------------------------------------
// Unit tests (DB-free). Router-level tests live alongside because they
// need the private templates; gated PostgreSQL tests are in
// `tests/dashboard_postgres.rs`.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use chrono::TimeZone;
    use runs::{RequestSpend, SpendGroup};
    use tower::ServiceExt;

    fn summary(request_id: &str, queue: Queue) -> RunSummary {
        RunSummary {
            request_id: request_id.to_owned(),
            parent_request_id: None,
            workflow_type: "feature".to_owned(),
            ticket_path: "docs/tickets/phase-3/SALSA-3-19-dashboard.md".to_owned(),
            risk_tier: "tier-2".to_owned(),
            queue,
            sub_status: runs::SubStatus::Completed,
            first_activity_at: Utc.timestamp_opt(1_766_992_800, 0).unwrap(),
            last_activity_at: Utc.timestamp_opt(1_766_992_900, 0).unwrap(),
            evidence_record_count: 3,
        }
    }

    /// Deterministic render-time "now" for view-model tests: 200 s after
    /// the fixture's `first_activity_at`, 100 s after `last_activity_at`.
    fn test_now() -> DateTime<Utc> {
        Utc.timestamp_opt(1_766_993_000, 0).unwrap()
    }

    #[test]
    fn parse_queue_accepts_exactly_the_four_frozen_spellings() {
        assert_eq!(parse_queue("in-flight"), Some(Queue::InFlight));
        assert_eq!(
            parse_queue("awaiting-ratification"),
            Some(Queue::AwaitingRatification)
        );
        assert_eq!(parse_queue("escalated"), Some(Queue::Escalated));
        assert_eq!(parse_queue("terminal"), Some(Queue::Terminal));
        assert_eq!(parse_queue("in_flight"), None);
        assert_eq!(parse_queue("In-Flight"), None);
        assert_eq!(parse_queue(""), None);
        assert_eq!(parse_queue("all"), None);
    }

    #[test]
    fn tally_counts_every_queue_including_zero() {
        let summaries = vec![
            summary("a", Queue::Terminal),
            summary("b", Queue::InFlight),
            summary("c", Queue::Terminal),
            summary("d", Queue::AwaitingRatification),
        ];
        let depths = QueueDepths::tally(&summaries);
        assert_eq!(depths.in_flight, 1);
        assert_eq!(depths.awaiting_ratification, 1);
        assert_eq!(depths.escalated, 0);
        assert_eq!(depths.terminal, 2);
    }

    #[test]
    fn filtering_preserves_list_order_and_drops_nothing_else() {
        let summaries = [
            summary("newest", Queue::Terminal),
            summary("middle", Queue::InFlight),
            summary("oldest", Queue::Terminal),
        ];
        let filter = Some(Queue::Terminal);
        let kept: Vec<&str> = summaries
            .iter()
            .filter(|s| filter.is_none_or(|queue| queue == s.queue))
            .map(|s| s.request_id.as_str())
            .collect();
        assert_eq!(kept, ["newest", "oldest"]);
    }

    /// Encoding safety (discovery §4): the row link is produced by askama's
    /// `|urlencode_strict`, and interpolated text is HTML-escaped.
    #[test]
    fn index_template_percent_encodes_links_and_escapes_html() {
        let mut row = summary("weird/id?x=1 y#frag", Queue::InFlight);
        row.ticket_path = "<script>alert(1)</script>".to_owned();
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            owed: 0,
            rows: vec![RunRowView::from_summary(&row, test_now())],
        }
        .render()
        .expect("index template renders");
        assert!(
            html.contains("href=\"/runs/weird%2Fid%3Fx%3D1%20y%23frag\""),
            "strict percent-encoding of the path segment, got: {html}"
        );
        // askama's Html escaper emits numeric character references.
        assert!(
            html.contains("&#60;script&#62;alert(1)&#60;/script&#62;"),
            "HTML-escaped ticket path"
        );
        assert!(!html.contains("<script>alert(1)</script>"));
    }

    /// A plain UUID is untouched by `|urlencode_strict` (all unreserved
    /// characters) — links to real runs are the id verbatim.
    #[test]
    fn index_template_leaves_uuid_links_verbatim() {
        let row = summary("0193c9e4-7f3a-7000-8000-0123456789ab", Queue::Terminal);
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            owed: 0,
            rows: vec![RunRowView::from_summary(&row, test_now())],
        }
        .render()
        .expect("index template renders");
        assert!(html.contains("href=\"/runs/0193c9e4-7f3a-7000-8000-0123456789ab\""));
    }

    /// Template encoding and axum `Path` decoding are inverses: the href
    /// generated for a hostile id round-trips through a real axum router
    /// back to the original string.
    #[tokio::test]
    async fn generated_href_round_trips_through_axum_path_decoding() {
        let original = "weird/id?x=1 y#frag";
        let row = summary(original, Queue::InFlight);
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            owed: 0,
            rows: vec![RunRowView::from_summary(&row, test_now())],
        }
        .render()
        .expect("index template renders");
        let needle = "href=\"/runs/";
        let start = html.find(needle).expect("row link present") + needle.len();
        let end = html[start..].find('"').expect("closing quote") + start;
        let uri = format!("/runs/{}", &html[start..end]);

        let echo = Router::new().route(
            "/runs/{request_id}",
            get(|Path(request_id): Path<String>| async move { request_id }),
        );
        let response = echo
            .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(std::str::from_utf8(&body).unwrap(), original);
    }

    // -- Router tests against an unreachable lazy pool: anything that
    //    answers below proves it never needed the database. -------------

    fn offline_router() -> Router {
        let pool = read_only_pool("postgres://factory_boot_probe@127.0.0.1:1/void")
            .expect("parseable URL");
        router(DashboardState::new(pool))
    }

    async fn send(router: Router, request: Request<Body>) -> (StatusCode, String) {
        let response = router.oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn mutation_methods_are_rejected_on_every_route() {
        let digest_path = format!("/artifacts/sha256:{}", "a".repeat(64));
        for path in [
            "/",
            "/health",
            "/runs/some-id",
            "/spend",
            "/ticket",
            "/progress.json",
            "/assets/live.js",
            digest_path.as_str(),
        ] {
            for method in ["POST", "PUT", "PATCH", "DELETE"] {
                let request = Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap();
                let (status, _) = send(offline_router(), request).await;
                assert_eq!(
                    status,
                    StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path} must be 405"
                );
            }
        }
    }

    #[tokio::test]
    async fn health_is_database_independent_and_serves_head() {
        let (status, body) = send(
            offline_router(),
            Request::get("/health").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "ok");

        let (status, body) = send(
            offline_router(),
            Request::builder()
                .method("HEAD")
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.is_empty(), "HEAD responses carry no body");
    }

    #[tokio::test]
    async fn invalid_queue_filter_is_a_400_before_any_database_access() {
        let (status, body) = send(
            offline_router(),
            Request::get("/?queue=bogus").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("unknown queue filter"));
    }

    #[tokio::test]
    async fn missing_ticket_selector_is_a_400_before_any_database_access() {
        for uri in ["/ticket", "/ticket?ticket="] {
            let (status, body) = send(
                offline_router(),
                Request::get(uri).body(Body::empty()).unwrap(),
            )
            .await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{uri} must be 400");
            assert!(body.contains("missing ticket selector"));
        }
    }

    fn ticket_fixture() -> TicketStatus {
        let mut plan = summary("01900000-0000-7000-8000-00000000000a", Queue::Terminal);
        plan.workflow_type = "plan".to_owned();
        let mut take_one = summary("01900000-0000-7000-8000-00000000000b", Queue::Escalated);
        take_one.workflow_type = "execute".to_owned();
        take_one.sub_status = runs::SubStatus::EscalationGate("plan-approval".to_owned());
        let mut take_two = summary("01900000-0000-7000-8000-00000000000c", Queue::InFlight);
        take_two.workflow_type = "execute".to_owned();
        take_two.sub_status = runs::SubStatus::DispatchedAwaitingEvidence;
        take_two.evidence_record_count = 0;
        TicketStatus {
            ticket_path: plan.ticket_path.clone(),
            current: Some(runs::CurrentRun {
                request_id: take_two.request_id.clone(),
                take: Some(2),
                queue: take_two.queue,
                sub_status: take_two.sub_status.clone(),
                stage: Some(runs::CurrentStage {
                    name: "review".to_owned(),
                    verdict: "fail".to_owned(),
                    attempts: 3,
                }),
            }),
            spend: RunSpend {
                cost_usd: 1.75,
                input_tokens: 1000,
                cached_input_tokens: 10,
                output_tokens: 50,
                invocations: 2,
            },
            open_escalations: vec![runs::OpenEscalation {
                request_id: take_one.request_id.clone(),
                gate: "plan-approval".to_owned(),
            }],
            runs: vec![
                runs::TicketStatusRun {
                    take: None,
                    current: false,
                    summary: plan,
                },
                runs::TicketStatusRun {
                    take: Some(1),
                    current: false,
                    summary: take_one,
                },
                runs::TicketStatusRun {
                    take: Some(2),
                    current: true,
                    summary: take_two,
                },
            ],
        }
    }

    /// The ticket rollup page: takes, current marker, current-run stage,
    /// spend line, and open escalations all render from one view model.
    #[test]
    fn ticket_template_renders_takes_current_stage_spend_and_escalations() {
        let status = ticket_fixture();
        let view = TicketStatusView::from_status(&status, test_now());
        let html = TicketTemplate {
            depths: QueueDepths {
                in_flight: 1,
                awaiting_ratification: 0,
                escalated: 1,
                terminal: 1,
            },
            view,
        }
        .render()
        .expect("ticket template renders");
        assert!(html.contains("Ticket: docs/tickets/phase-3/SALSA-3-19-dashboard.md"));
        assert!(html.contains("dispatched-awaiting-evidence"));
        assert!(html.contains("review"));
        assert!(html.contains("attempts: 3"));
        assert!(html.contains("plan-approval"));
        assert!(html.contains("cost: $1.75"));
        assert!(html.contains("href=\"/runs/01900000-0000-7000-8000-00000000000c\""));
        // Current marker appears exactly once (one current run).
        assert_eq!(html.matches('●').count(), 1);
    }

    #[test]
    fn ticket_template_renders_no_runs_and_ambiguous_states() {
        let empty = TicketStatusView::from_outcome(
            &TicketStatusOutcome::NoRuns {
                ticket: "docs/tickets/phase-3/SALSA-3-99-void.md".to_owned(),
            },
            test_now(),
        );
        let html = TicketTemplate {
            depths: QueueDepths::tally(&[]),
            view: empty,
        }
        .render()
        .expect("empty ticket template renders");
        assert!(html.contains("No runs for this ticket."));

        let ambiguous = TicketStatusView::from_outcome(
            &TicketStatusOutcome::Ambiguous {
                ticket: "SALSA-3".to_owned(),
                candidates: vec![
                    "docs/tickets/phase-3/SALSA-3-1-a.md".to_owned(),
                    "docs/tickets/phase-3/SALSA-3-2-b.md".to_owned(),
                ],
            },
            test_now(),
        );
        let html = TicketTemplate {
            depths: QueueDepths::tally(&[]),
            view: ambiguous,
        }
        .render()
        .expect("ambiguous ticket template renders");
        assert!(html.contains("Ambiguous ticket id"));
        assert!(html.contains("href=\"/ticket?ticket=docs%2Ftickets%2Fphase-3%2FSALSA-3-1-a.md\""));
        assert!(html.contains("SALSA-3-2-b.md"));
    }

    #[tokio::test]
    async fn malformed_run_id_is_a_404_before_any_database_access() {
        let (status, _) = send(
            offline_router(),
            Request::get("/runs/not-a-uuid")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn malformed_artifact_digest_is_a_404_before_any_database_access() {
        for digest in [
            "not-a-digest",
            "sha256:short",
            &format!("sha256:{}", "A".repeat(64)),
            &format!("sha256:{}", "a".repeat(63)),
        ] {
            let (status, body) = send(
                offline_router(),
                Request::get(format!("/artifacts/{digest}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{digest} must be 404");
            assert!(body.contains("not an artifact digest"));
        }
    }

    #[tokio::test]
    async fn well_formed_artifact_digest_reaches_the_store() {
        // A valid digest passes validation and only then touches the
        // (unreachable) store: the all-or-nothing 500, not a 404.
        let (status, _) = send(
            offline_router(),
            Request::get(format!("/artifacts/sha256:{}", "a".repeat(64)))
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[tokio::test]
    async fn database_failures_are_all_or_nothing_500s() {
        for uri in [
            "/",
            "/?queue=terminal",
            "/runs/0193c9e4-7f3a-7000-8000-0123456789ab",
            "/spend",
            "/ticket?ticket=SALSA-3-33",
            "/progress.json",
        ] {
            let (status, body) = send(
                offline_router(),
                Request::get(uri).body(Body::empty()).unwrap(),
            )
            .await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "GET {uri}");
            assert!(
                body.contains("dashboard unavailable"),
                "generic page without database detail: {body}"
            );
            assert!(!body.contains("postgres"), "no connection detail leaks");
        }
    }

    #[tokio::test]
    async fn unknown_paths_are_404() {
        let (status, _) = send(
            offline_router(),
            Request::get("/nope").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// MAMBO-5-04: the polling client is embedded and served by the
    /// dashboard itself — database-independent, same-origin, non-cacheable.
    #[tokio::test]
    async fn live_client_is_served_by_the_dashboard_itself() {
        let response = offline_router()
            .oneshot(Request::get("/assets/live.js").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers().clone();
        assert_eq!(
            headers.get(header::CONTENT_TYPE).unwrap(),
            "text/javascript; charset=utf-8"
        );
        assert_eq!(
            headers.get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
            "nosniff"
        );
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(text.contains("/progress.json"), "polls the progress feed");
        assert!(!text.contains("http://"), "no external URLs");
        assert!(!text.contains("https://"), "no external URLs");
    }

    /// MAMBO-5-04: the progress feed validates `?queue=` before any
    /// database access, exactly like the index.
    #[tokio::test]
    async fn progress_feed_rejects_unknown_queue_before_any_database_access() {
        let (status, _) = send(
            offline_router(),
            Request::get("/progress.json?queue=bogus")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    // -- SALSA-3-22 presentation tests (rendered HTML, DB-free). --------

    fn uuid_summary(queue: Queue) -> RunSummary {
        summary("0193c9e4-7f3a-7000-8000-0123456789ab", queue)
    }

    fn stage_event(
        schema_version: &str,
        defects: Vec<String>,
        artifacts: Vec<String>,
    ) -> TimelineEvent {
        TimelineEvent::Stage {
            at: Utc.timestamp_opt(1_766_992_810, 0).unwrap(),
            stage_id: "019b0000-0000-7000-8000-0000000000d1".to_owned(),
            name: "architect".to_owned(),
            stage_kind: "deterministic".to_owned(),
            verdict: "pass".to_owned(),
            verdict_kind: "pass-fail".to_owned(),
            attempts: 1,
            started_at: Utc.timestamp_opt(1_766_992_805, 0).unwrap(),
            ended_at: Utc.timestamp_opt(1_766_992_808, 0).unwrap(),
            execution_plane: Some("local".to_owned()),
            defects,
            artifacts,
            model_invocations: Vec::new(),
            spend: Some(RunSpend {
                cost_usd: 1.75,
                input_tokens: 1500,
                cached_input_tokens: 0,
                output_tokens: 300,
                invocations: 2,
            }),
            schema_version: schema_version.to_owned(),
        }
    }

    fn render_detail(events: Vec<TimelineEvent>) -> String {
        let detail = RunDetail {
            summary: uuid_summary(Queue::Escalated),
            events,
            spend: RunSpend {
                cost_usd: 1.57,
                input_tokens: 409_990,
                cached_input_tokens: 0,
                output_tokens: 1_234,
                invocations: 7,
            },
        };
        DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&detail.summary)),
            run: DetailView::from_detail(&detail, &[], &HashMap::new(), &[], test_now()),
        }
        .render()
        .expect("detail template renders")
    }

    /// AC1: the index row carries queue/sub-status badge classes, and each
    /// queue value maps onto its frozen severity class.
    #[test]
    fn index_rows_render_queue_and_sub_status_badges() {
        for (queue, class) in [
            (Queue::Escalated, "queue-escalated"),
            (Queue::InFlight, "queue-in-flight"),
            (Queue::AwaitingRatification, "queue-awaiting-ratification"),
            (Queue::Terminal, "queue-terminal"),
        ] {
            let row = uuid_summary(queue);
            let html = IndexTemplate {
                first_pass_yield: None,
                depths: QueueDepths::tally(std::slice::from_ref(&row)),
                filter_label: "all",
                owed: 0,
                rows: vec![RunRowView::from_summary(&row, test_now())],
            }
            .render()
            .expect("index template renders");
            assert!(
                html.contains(&format!("badge {class}\">{}", queue.as_str())),
                "queue badge for {} uses {class}",
                queue.as_str()
            );
            assert!(html.contains("badge badge-sub\">completed"));
        }
    }

    /// SALSA-3-24: the parked sub-statuses render as sub-status badges
    /// through the same `label()` path as every other variant.
    #[test]
    fn index_rows_render_parked_sub_status_badges() {
        for (sub_status, label) in [
            (runs::SubStatus::PublicationParked, "publication-parked"),
            (
                runs::SubStatus::GateParked("gate-parked:merge-window".to_owned()),
                "gate-parked:merge-window",
            ),
        ] {
            let mut row = uuid_summary(Queue::InFlight);
            row.sub_status = sub_status;
            let html = IndexTemplate {
                first_pass_yield: None,
                depths: QueueDepths::tally(std::slice::from_ref(&row)),
                filter_label: "all",
                owed: 0,
                rows: vec![RunRowView::from_summary(&row, test_now())],
            }
            .render()
            .expect("index template renders");
            assert!(
                html.contains(&format!("badge badge-sub\">{label}")),
                "sub-status badge renders {label}"
            );
        }
    }

    /// AC2: a UUID request id is shortened to its first 8 hex chars in the
    /// link text while the href and the `title` keep the full id; the
    /// ticket path is reduced to its file stem with the full path in
    /// `title`.
    #[test]
    fn index_rows_shorten_identifiers_without_touching_hrefs() {
        let row = uuid_summary(Queue::Terminal);
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            owed: 0,
            rows: vec![RunRowView::from_summary(&row, test_now())],
        }
        .render()
        .expect("index template renders");
        assert!(html.contains("href=\"/runs/0193c9e4-7f3a-7000-8000-0123456789ab\""));
        assert!(html.contains("title=\"0193c9e4-7f3a-7000-8000-0123456789ab\">0193c9e4</a>"));
        assert!(
            html.contains(
                "title=\"docs/tickets/phase-3/SALSA-3-19-dashboard.md\">SALSA-3-19-dashboard<"
            ),
            "ticket stem with full path in title"
        );
    }

    /// AC3: activity cells show relative ages with the exact RFC 3339
    /// instant preserved in `title`.
    #[test]
    fn index_rows_show_relative_ages_with_iso_titles() {
        let row = uuid_summary(Queue::InFlight);
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            owed: 0,
            rows: vec![RunRowView::from_summary(&row, test_now())],
        }
        .render()
        .expect("index template renders");
        assert!(html.contains("title=\"2025-12-29T07:20:00Z\">3m ago<"));
        assert!(html.contains("title=\"2025-12-29T07:21:40Z\">1m ago<"));
    }

    /// AC4: a stage event renders as a timeline entry with a prominent
    /// name, verdict badge, defects collapsed in `<details>`, and
    /// schema-aware artifact shortening (full value in `title`).
    #[test]
    fn detail_stage_events_render_timeline_verdict_defects_and_artifacts() {
        let html = render_detail(vec![stage_event(
            "evidence-envelope.v1",
            vec!["critique: unpinned dependency left-pad".to_owned()],
            vec![format!("sha256:{}", "a".repeat(64))],
        )]);
        assert!(html.contains("<ol class=\"timeline\">"));
        assert!(html.contains("event event-stage"));
        assert!(html.contains("architect <span class=\"badge verdict-pass\">pass</span>"));
        assert!(html.contains("<details class=\"defects\">"));
        assert!(html.contains("<summary>defects (1)</summary>"));
        assert!(html.contains("critique: unpinned dependency left-pad"));
        let full = format!("sha256:{}", "a".repeat(64));
        assert!(html.contains(&format!("title=\"{full}\">sha256:aaaaaaaaaaaa<")));
    }

    /// MAMBO-5-02: a resume timeline event renders with the `resume` kind
    /// badge, its basis, and the fresh checkout pin (dash when absent).
    #[test]
    fn detail_resume_events_render_basis_and_pin() {
        let basis = format!("HumanVerdict sha256:{}", "a".repeat(64));
        let html = render_detail(vec![TimelineEvent::Resume {
            at: Utc.timestamp_opt(1_766_992_810, 0).unwrap(),
            basis: basis.clone(),
            pin: Some("https://example.invalid/repo.git@1111".to_owned()),
        }]);
        assert!(html.contains("event event-resume"));
        assert!(html.contains("badge badge-sub\">resume"));
        assert!(html.contains(&basis));
        assert!(html.contains("https://example.invalid/repo.git@1111"));

        let html = render_detail(vec![TimelineEvent::Resume {
            at: Utc.timestamp_opt(1_766_992_810, 0).unwrap(),
            basis,
            pin: None,
        }]);
        assert!(html.contains("event event-resume"));
    }

    /// AC4 guard: v0 envelopes never shorten artifacts, even digest-shaped
    /// ones (v0 artifacts are free text by contract).
    #[test]
    fn detail_v0_artifacts_are_never_shortened() {
        let full = format!("sha256:{}", "a".repeat(64));
        let html = render_detail(vec![stage_event(
            "evidence-envelope.v0",
            Vec::new(),
            vec![full.clone()],
        )]);
        assert!(html.contains(&format!("title=\"{full}\">{full}<")));
        assert!(!html.contains("sha256:aaaaaaaaaaaa<"));
    }

    /// AC4 guard: every non-stage variant stays visible, rendered
    /// newest-first (library chronological order reversed), with its
    /// generic field list intact.
    #[test]
    fn detail_keeps_all_non_stage_variants_visible_in_order() {
        let at = Utc.timestamp_opt(1_766_992_820, 0).unwrap();
        let events = vec![
            stage_event("evidence-envelope.v1", Vec::new(), Vec::new()),
            TimelineEvent::Approval {
                at,
                approval_id: "ap-1".to_owned(),
                gate: "human-review".to_owned(),
                state: "granted".to_owned(),
                approver: Some("mario".to_owned()),
                approved_digest: None,
                consumer_key: None,
                state_changed_by: None,
                granted_at: at,
                state_changed_at: None,
            },
            TimelineEvent::Consumption {
                at,
                approval_id: "ap-1".to_owned(),
                gate: "human-review".to_owned(),
                approved_digest: format!("sha256:{}", "b".repeat(64)),
                consumer_key: "ck-1".to_owned(),
                consumed_at: at,
            },
            TimelineEvent::Escalation {
                at,
                gate: "builder".to_owned(),
                iterations: 3,
                defects: vec!["defect-a".to_owned()],
                disposition: None,
            },
            TimelineEvent::Disposition {
                at,
                artifact_digest: format!("sha256:{}", "c".repeat(64)),
                author: "operator".to_owned(),
                resolves_evidence_seq: 4,
                resolves_record_hash: "d".repeat(64),
            },
            TimelineEvent::UnreadableRecord {
                at,
                seq: 9,
                record_hash: "e".repeat(64),
                detail: "unknown schema_version".to_owned(),
            },
            TimelineEvent::UnattributedStageSpend {
                at,
                stage_id: "019b0000-0000-7000-8000-0000000000ff".to_owned(),
                spend: RunSpend::zero(),
            },
        ];
        let html = render_detail(events);
        let kinds = [
            "event event-stage",
            "event event-approval",
            "event event-consumption",
            "event event-escalation",
            "event event-disposition",
            "event event-unreadable-record",
            "event event-unattributed-stage-spend",
        ];
        let mut last = 0;
        for kind in kinds.iter().rev() {
            let index = html.find(kind).unwrap_or_else(|| panic!("{kind} present"));
            assert!(index > last, "{kind} appears newest-first");
            last = index;
        }
        // The generic field lists stay intact for non-stage variants.
        for needle in [
            "approval_id",
            "consumer_key",
            "iterations",
            "resolves_evidence_seq",
            "record_hash",
            "stage_id",
        ] {
            assert!(html.contains(needle), "field {needle} still rendered");
        }
    }

    /// AC5: spend numbers are humanized — `$`-prefixed two-decimal cost
    /// and thousands-grouped token counts — and the spend page carries the
    /// group/request/grand-total row hierarchy.
    #[test]
    fn spend_page_formats_numbers_and_marks_row_hierarchy() {
        let totals = RunSpend {
            cost_usd: 1.57,
            input_tokens: 409_990,
            cached_input_tokens: 0,
            output_tokens: 1_234,
            invocations: 2,
        };
        let report = SpendReport {
            groups: vec![SpendGroup {
                ticket_path: "docs/tickets/phase-3/SALSA-3-19-dashboard.md".to_owned(),
                totals: totals.clone(),
                requests: vec![RequestSpend {
                    request_id: "0193c9e4-7f3a-7000-8000-0123456789ab".to_owned(),
                    totals: totals.clone(),
                }],
            }],
            total: totals,
            models: Vec::new(),
            stages: Vec::new(),
        };
        let html = SpendTemplate {
            depths: QueueDepths::tally(&[]),
            report: SpendReportView::from_report(&report),
        }
        .render()
        .expect("spend template renders");
        assert!(html.contains("$1.57"));
        assert!(html.contains("409,990"));
        assert!(html.contains("1,234"));
        assert!(html.contains("tr class=\"spend-group\""));
        assert!(html.contains("tr class=\"spend-request\""));
        assert!(html.contains("tr class=\"spend-grand-total\""));
        assert!(html.contains(">SALSA-3-19-dashboard<"));
        assert!(html.contains("title=\"0193c9e4-7f3a-7000-8000-0123456789ab\">0193c9e4</a>"));
    }

    /// Spend breakdowns: the by-model table carries provider, model, and
    /// the formatted totals; the by-stage table carries the stage name;
    /// both sit between the grand total and the per-ticket table.
    #[test]
    fn spend_page_renders_model_and_stage_breakdowns_between_total_and_tickets() {
        let totals = RunSpend {
            cost_usd: 2.5,
            input_tokens: 1_000,
            cached_input_tokens: 10,
            output_tokens: 200,
            invocations: 3,
        };
        let report = SpendReport {
            groups: vec![SpendGroup {
                ticket_path: "docs/tickets/phase-3/a.md".to_owned(),
                totals: totals.clone(),
                requests: Vec::new(),
            }],
            total: totals.clone(),
            models: vec![ModelSpend {
                provider: "test-provider".to_owned(),
                model: "test-model".to_owned(),
                totals: totals.clone(),
            }],
            stages: vec![StageSpend {
                stage_name: "architect".to_owned(),
                totals,
            }],
        };
        let html = SpendTemplate {
            depths: QueueDepths::tally(&[]),
            report: SpendReportView::from_report(&report),
        }
        .render()
        .expect("spend template renders");
        assert!(html.contains("<h2>By model</h2>"));
        assert!(html.contains("tr class=\"spend-model\""));
        assert!(html.contains("<td>test-provider</td>"));
        assert!(html.contains("<td>test-model</td>"));
        assert!(html.contains("$2.50"));
        assert!(html.contains("1,000"));
        assert!(html.contains("<h2>By stage</h2>"));
        assert!(html.contains("tr class=\"spend-stage\""));
        assert!(html.contains("<td>architect</td>"));
        // Row (not stylesheet) positions: the inline CSS also names the
        // pre-existing spend classes.
        let grand = html
            .find("tr class=\"spend-grand-total\"")
            .expect("grand-total row");
        let model = html.find("tr class=\"spend-model\"").expect("model row");
        let stage = html.find("tr class=\"spend-stage\"").expect("stage row");
        let group = html
            .find("tr class=\"spend-group\"")
            .expect("per-ticket group row");
        assert!(grand < model, "by-model follows the grand total");
        assert!(model < stage, "by-stage follows by-model");
        assert!(stage < group, "the per-ticket table follows both");
    }

    /// AC6/AC7 structural guard: every page renders with the inline
    /// stylesheet and zero scripts or external fetches.
    #[test]
    fn rendered_pages_have_inline_css_and_no_scripts_or_external_urls() {
        let row = uuid_summary(Queue::InFlight);
        let index = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            owed: 0,
            rows: vec![RunRowView::from_summary(&row, test_now())],
        }
        .render()
        .expect("index renders");
        let detail = render_detail(vec![stage_event(
            "evidence-envelope.v1",
            Vec::new(),
            Vec::new(),
        )]);
        let spend = SpendTemplate {
            depths: QueueDepths::tally(&[]),
            report: SpendReportView::from_report(&SpendReport {
                groups: Vec::new(),
                total: RunSpend::zero(),
                models: Vec::new(),
                stages: Vec::new(),
            }),
        }
        .render()
        .expect("spend renders");
        for (page, html) in [("index", &index), ("detail", &detail), ("spend", &spend)] {
            assert!(html.contains("<style>"), "{page} carries the inline CSS");
            assert!(
                !html.contains("href=\"http"),
                "{page} has no external links"
            );
            assert!(!html.contains("src=\"http"), "{page} fetches nothing");
            assert!(!html.contains("url(http"), "{page} CSS fetches nothing");
            assert!(!html.contains("@import"), "{page} CSS imports nothing");
        }
        // MAMBO-5-04: index and detail carry exactly one script — the
        // dashboard-served polling client, a same-origin absolute path,
        // never an external URL. Spend stays entirely script-free.
        for (page, html) in [("index", &index), ("detail", &detail)] {
            assert_eq!(
                html.matches("<script").count(),
                1,
                "{page} has exactly one script tag"
            );
            assert!(
                html.contains("<script src=\"/assets/live.js\" defer></script>"),
                "{page} loads only the dashboard-served client"
            );
        }
        assert!(!spend.contains("<script"), "spend has no scripts");
    }

    /// AC7: every page keeps its frozen empty-state message.
    #[test]
    fn empty_states_are_rendered_on_every_page() {
        let index = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&[]),
            filter_label: "all",
            owed: 0,
            rows: Vec::new(),
        }
        .render()
        .expect("index renders");
        assert!(index.contains("No runs in this view."));

        let detail = render_detail(Vec::new());
        assert!(detail.contains("No timeline events."));

        let spend = SpendTemplate {
            depths: QueueDepths::tally(&[]),
            report: SpendReportView::from_report(&SpendReport {
                groups: Vec::new(),
                total: RunSpend::zero(),
                models: Vec::new(),
                stages: Vec::new(),
            }),
        }
        .render()
        .expect("spend renders");
        assert!(spend.contains("No attributed spend."));
    }

    // -- Dashboard hardening: artifact links, auto-refresh, stop banner. --

    fn render_detail_for(
        queue: Queue,
        sub_status: runs::SubStatus,
        events: Vec<TimelineEvent>,
    ) -> String {
        let mut summary = uuid_summary(queue);
        summary.sub_status = sub_status;
        let detail = RunDetail {
            summary,
            events,
            spend: RunSpend::zero(),
        };
        DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&detail.summary)),
            run: DetailView::from_detail(&detail, &[], &HashMap::new(), &[], test_now()),
        }
        .render()
        .expect("detail template renders")
    }

    /// Task 2: every well-formed digest in the timeline links to the
    /// artifact route (any schema version); free text never links.
    #[test]
    fn detail_artifact_digests_link_to_the_artifact_route() {
        let full = format!("sha256:{}", "a".repeat(64));
        let v1 = render_detail(vec![stage_event(
            "evidence-envelope.v1",
            Vec::new(),
            vec![full.clone()],
        )]);
        assert!(v1.contains(&format!(
            "<a href=\"/artifacts/{full}\" title=\"{full}\">sha256:aaaaaaaaaaaa</a>"
        )));
        let v0 = render_detail(vec![stage_event(
            "evidence-envelope.v0",
            Vec::new(),
            vec![full.clone()],
        )]);
        assert!(v0.contains(&format!(
            "<a href=\"/artifacts/{full}\" title=\"{full}\">{full}</a>"
        )));
        let free = render_detail(vec![stage_event(
            "evidence-envelope.v0",
            Vec::new(),
            vec!["plan converged after 2 iterations".to_owned()],
        )]);
        assert!(!free.contains("/artifacts/plan"));
        assert!(free.contains(">plan converged after 2 iterations</span></li>"));
    }

    /// Task 3: the detail page auto-refreshes only while the run can
    /// still change; stopped runs never refresh.
    #[test]
    fn detail_refresh_meta_is_present_only_for_active_runs() {
        const META: &str = "<meta http-equiv=\"refresh\" content=\"30\">";
        for (queue, sub_status, expected) in [
            (Queue::InFlight, runs::SubStatus::ExecutionDispatched, true),
            (
                Queue::AwaitingRatification,
                runs::SubStatus::Converged,
                true,
            ),
            (Queue::Terminal, runs::SubStatus::Completed, false),
            (
                Queue::Escalated,
                runs::SubStatus::EscalationGate("code".to_owned()),
                false,
            ),
        ] {
            let html = render_detail_for(queue, sub_status, Vec::new());
            assert_eq!(
                html.contains(META),
                expected,
                "refresh meta for {} must be {expected}",
                queue.as_str()
            );
        }
    }

    /// Task 3: the index auto-refreshes only while any non-terminal run
    /// exists.
    #[test]
    fn index_refresh_meta_is_present_only_with_active_rows() {
        const META: &str = "<meta http-equiv=\"refresh\" content=\"30\">";
        let active = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&[summary("a", Queue::InFlight)]),
            filter_label: "all",
            owed: 0,
            rows: Vec::new(),
        }
        .render()
        .expect("index renders");
        assert!(active.contains(META));
        let stopped = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&[
                summary("a", Queue::Terminal),
                summary("b", Queue::Escalated),
            ]),
            filter_label: "all",
            owed: 0,
            rows: Vec::new(),
        }
        .render()
        .expect("index renders");
        assert!(!stopped.contains("http-equiv=\"refresh\""));
    }

    // -- MAMBO-5-04 live-progress rendering (template-level, DB-free). --

    /// A planning summary with real workflow typing for progress views.
    fn plan_summary(queue: Queue, sub_status: runs::SubStatus) -> RunSummary {
        let mut summary = uuid_summary(queue);
        summary.workflow_type = "plan".to_owned();
        summary.sub_status = sub_status;
        summary
    }

    /// The meta refresh is now the no-JS fallback: present for active
    /// views but always inside `<noscript>`, so the polling client and
    /// the fallback never both drive the page.
    #[test]
    fn refresh_meta_is_wrapped_in_noscript_on_both_pages() {
        const WRAPPED: &str = "<noscript><meta http-equiv=\"refresh\" content=\"30\"></noscript>";
        let index = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&[summary("a", Queue::InFlight)]),
            filter_label: "all",
            owed: 0,
            rows: Vec::new(),
        }
        .render()
        .expect("index renders");
        assert!(index.contains(WRAPPED));
        let detail = render_detail_for(
            Queue::InFlight,
            runs::SubStatus::ExecutionDispatched,
            Vec::new(),
        );
        assert!(detail.contains(WRAPPED));
    }

    /// The index renders the stage strip with held/pending segments, the
    /// attempt counter against the contract budget, the live stage note,
    /// and the change-detection data attributes; the live client is the
    /// one dashboard-served script.
    #[test]
    fn index_renders_progress_strip_note_and_change_attributes() {
        let row = plan_summary(Queue::InFlight, runs::SubStatus::Planning);
        let facts = vec![
            runs::StageFact {
                name: "architect".to_owned(),
                verdict: "report".to_owned(),
                attempts: 1,
                started_at: Utc.timestamp_opt(1_766_992_810, 0).unwrap(),
                ended_at: Utc.timestamp_opt(1_766_992_850, 0).unwrap(),
            },
            runs::StageFact {
                name: "critique".to_owned(),
                verdict: "hold".to_owned(),
                attempts: 1,
                started_at: Utc.timestamp_opt(1_766_992_860, 0).unwrap(),
                ended_at: Utc.timestamp_opt(1_766_992_900, 0).unwrap(),
            },
        ];
        let mut progress_of = HashMap::new();
        progress_of.insert(
            row.request_id.clone(),
            run_progress(&row, &facts, &[], test_now()).expect("plan strip"),
        );
        let listing = vec![row];
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&listing),
            filter_label: "all",
            owed: 0,
            rows: lineage_rows(&listing, None, test_now(), &progress_of),
        }
        .render()
        .expect("index renders");
        assert!(html.contains("data-request-id=\"0193c9e4-7f3a-7000-8000-0123456789ab\""));
        assert!(html.contains("data-fingerprint=\""));
        assert!(html.contains("seg-done\""), "architect renders done");
        assert!(
            html.contains("seg-held seg-pulse"),
            "the held frontier pulses"
        );
        assert!(html.contains("1/4"), "attempt counter against budget 4");
        assert!(html.contains("1 hold"), "hold count is visible");
        assert!(
            html.contains("seg-pending\""),
            "untouched stages are pending"
        );
        assert!(html.contains("in critique for 1m"), "honest stage note");
        assert!(html.contains("data-note-prefix=\"in critique for\""));
        assert!(html.contains("data-since=\""));
        assert!(html.contains("id=\"live-indicator\""));
        assert!(html.contains("data-kind=\"index\""));
        assert!(html.contains("<script src=\"/assets/live.js\" defer></script>"));
        assert!(
            !html.to_lowercase().contains("% complete"),
            "no percent-complete claims anywhere"
        );
    }

    /// The detail page renders the elapsed bar labeled as elapsed time
    /// against the 75-minute ceiling — never as completion — plus the
    /// honest last-evidence/last-signal line.
    #[test]
    fn detail_renders_elapsed_bar_labeled_as_elapsed_time() {
        let row = plan_summary(Queue::InFlight, runs::SubStatus::Planning);
        let facts = vec![runs::StageFact {
            name: "architect".to_owned(),
            verdict: "report".to_owned(),
            attempts: 1,
            started_at: Utc.timestamp_opt(1_766_992_810, 0).unwrap(),
            ended_at: Utc.timestamp_opt(1_766_992_850, 0).unwrap(),
        }];
        let mut progress_of = HashMap::new();
        progress_of.insert(
            row.request_id.clone(),
            run_progress(&row, &facts, &[], test_now()).expect("plan strip"),
        );
        let detail = RunDetail {
            summary: row,
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&detail.summary)),
            run: DetailView::from_detail(&detail, &[], &progress_of, &[], test_now()),
        }
        .render()
        .expect("detail renders");
        assert!(html.contains("class=\"elapsed-track\""));
        assert!(html.contains("elapsed 1m of 75m stage ceiling"));
        assert!(html.contains("last evidence 1m ago"));
        assert!(html.contains("last durable signal 1m ago"));
        assert!(html.contains("data-kind=\"detail\""));
        assert!(
            !html.to_lowercase().contains("% complete"),
            "no percent-complete claims anywhere"
        );
    }

    /// Quiet and stalled badges render with their exact honest wording —
    /// quiet past ten minutes of silence, stalled past the stage timeout
    /// (stalled replaces quiet, never both).
    #[test]
    fn quiet_and_stalled_badges_render_with_honest_wording() {
        let row = plan_summary(Queue::InFlight, runs::SubStatus::Planning);
        let render_at = |now: DateTime<Utc>| {
            let mut progress_of = HashMap::new();
            progress_of.insert(
                row.request_id.clone(),
                run_progress(&row, &[], &[], now).expect("plan strip"),
            );
            let listing = vec![row.clone()];
            IndexTemplate {
                first_pass_yield: None,
                depths: QueueDepths::tally(&listing),
                filter_label: "all",
                owed: 0,
                rows: lineage_rows(&listing, None, now, &progress_of),
            }
            .render()
            .expect("index renders")
        };
        // 1_766_992_900 is the fixture's last activity.
        let fresh = render_at(Utc.timestamp_opt(1_766_993_000, 0).unwrap());
        assert!(!fresh.contains("badge badge-quiet"));
        assert!(!fresh.contains("badge badge-stalled"));
        let quiet = render_at(Utc.timestamp_opt(1_766_992_900 + 661, 0).unwrap());
        assert!(quiet.contains("badge badge-quiet"));
        assert!(quiet.contains("quiet — last signal 11m ago"));
        assert!(!quiet.contains("badge badge-stalled"));
        let stalled = render_at(Utc.timestamp_opt(1_766_992_900 + 4561, 0).unwrap());
        assert!(stalled.contains("badge badge-stalled"));
        assert!(stalled.contains("stalled — exceeds stage timeout"));
        assert!(!stalled.contains("badge badge-quiet"));
    }

    // -- 2026-12-06 amendment (gap #94): action banners (AC7). --

    /// Exactly one action banner per run card, of the correct family, for
    /// every queue/sub-status combination the AC2 fixtures exercise; the
    /// ratification and escalation banners carry the run's real request
    /// id in the concrete next command.
    #[test]
    fn index_rows_render_exactly_one_action_banner_of_the_correct_family() {
        let id = "0193c9e4-7f3a-7000-8000-0123456789ab";
        for (queue, sub_status, family, fragment) in [
            (
                Queue::InFlight,
                runs::SubStatus::Planning,
                "action-working",
                "system working".to_owned(),
            ),
            (
                Queue::InFlight,
                runs::SubStatus::DispatchedAwaitingEvidence,
                "action-working",
                "no action needed".to_owned(),
            ),
            (
                Queue::AwaitingRatification,
                runs::SubStatus::Converged,
                "action-waiting",
                format!("<code class=\"mono\">mambo execute {id}</code>"),
            ),
            (
                Queue::Escalated,
                runs::SubStatus::EscalationGate("review".to_owned()),
                "action-waiting",
                format!(
                    "<code class=\"mono\">mambo escalation resolve {id} --decision \
                     accept|reject ...</code>"
                ),
            ),
            (
                Queue::Terminal,
                runs::SubStatus::Completed,
                "action-ended",
                "ended — completed".to_owned(),
            ),
            (
                Queue::Terminal,
                runs::SubStatus::Rejected,
                "action-ended",
                "ended — rejected".to_owned(),
            ),
            (
                Queue::Terminal,
                runs::SubStatus::Abandoned,
                "action-ended",
                "ended — abandoned".to_owned(),
            ),
        ] {
            let row = plan_summary(queue, sub_status.clone());
            let mut progress_of = HashMap::new();
            if let Some(view) = run_progress(&row, &[], &[], test_now()) {
                progress_of.insert(row.request_id.clone(), view);
            }
            let listing = vec![row];
            let html = IndexTemplate {
                first_pass_yield: None,
                depths: QueueDepths::tally(&listing),
                filter_label: "all",
                owed: 0,
                rows: lineage_rows(&listing, None, test_now(), &progress_of),
            }
            .render()
            .expect("index renders");
            assert_eq!(
                html.matches("class=\"action-banner").count(),
                1,
                "exactly one action banner for {}/{}",
                queue.as_str(),
                sub_status.label()
            );
            assert!(
                html.contains(&format!("action-banner {family}")),
                "family {family} for {}/{}: {html}",
                queue.as_str(),
                sub_status.label()
            );
            assert!(
                html.contains(&fragment),
                "banner fragment {fragment:?} for {}/{}",
                queue.as_str(),
                sub_status.label()
            );
        }
    }

    /// The escalation banner names the gate; the working banner names the
    /// active stage the strip knows.
    #[test]
    fn action_banner_names_the_gate_and_the_active_stage() {
        let escalated = plan_summary(
            Queue::Escalated,
            runs::SubStatus::EscalationGate("critique".to_owned()),
        );
        let listing = vec![escalated];
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&listing),
            filter_label: "all",
            owed: 0,
            rows: lineage_rows(&listing, None, test_now(), &HashMap::new()),
        }
        .render()
        .expect("index renders");
        assert!(html.contains(
            "waiting on operator — escalated at gate critique; review defects and resolve:"
        ));

        let working = plan_summary(Queue::InFlight, runs::SubStatus::Planning);
        let facts = vec![runs::StageFact {
            name: "architect".to_owned(),
            verdict: "report".to_owned(),
            attempts: 1,
            started_at: Utc.timestamp_opt(1_766_992_810, 0).unwrap(),
            ended_at: Utc.timestamp_opt(1_766_992_850, 0).unwrap(),
        }];
        let mut progress_of = HashMap::new();
        progress_of.insert(
            working.request_id.clone(),
            run_progress(&working, &facts, &[], test_now()).expect("plan strip"),
        );
        let listing = vec![working];
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&listing),
            filter_label: "all",
            owed: 0,
            rows: lineage_rows(&listing, None, test_now(), &progress_of),
        }
        .render()
        .expect("index renders");
        assert!(
            html.contains("system working — in critique (plan plane); no action needed"),
            "working banner names the frontier stage: {html}"
        );
    }

    /// The run detail renders exactly one action banner for the run, in
    /// the same family logic as the index rows.
    #[test]
    fn detail_renders_exactly_one_action_banner() {
        let converged = render_detail_for(
            Queue::AwaitingRatification,
            runs::SubStatus::Converged,
            Vec::new(),
        );
        assert_eq!(converged.matches("class=\"action-banner").count(), 1);
        assert!(converged.contains("waiting on operator — plan converged; ratify and dispatch:"));
        assert!(
            converged.contains("mambo execute 0193c9e4-7f3a-7000-8000-0123456789ab"),
            "the real request id is in the command"
        );

        let ended = render_detail_for(Queue::Terminal, runs::SubStatus::Completed, Vec::new());
        assert_eq!(ended.matches("class=\"action-banner").count(), 1);
        assert!(ended.contains("action-banner action-ended"));
        assert!(ended.contains("ended — completed"));
    }

    // -- MAMBO-6-02 (gap #94): owed-action marker and tally (AC3), and
    //    the escalated banner's link to the on-page escalation detail. --

    /// Waiting-on-operator rows carry the compact YOUR MOVE chip, other
    /// rows do not, and the header tally counts exactly the waiting rows.
    #[test]
    fn index_marks_waiting_rows_and_tallies_owed_actions() {
        let mut converged = summary(
            "0193c9e4-7f3a-7000-8000-00000000aaa1",
            Queue::AwaitingRatification,
        );
        converged.sub_status = runs::SubStatus::Converged;
        let mut escalated = summary("0193c9e4-7f3a-7000-8000-00000000aaa2", Queue::Escalated);
        escalated.sub_status = runs::SubStatus::EscalationGate("review".to_owned());
        let mut working = summary("0193c9e4-7f3a-7000-8000-00000000aaa3", Queue::InFlight);
        working.sub_status = runs::SubStatus::Planning;
        let ended = summary("0193c9e4-7f3a-7000-8000-00000000aaa4", Queue::Terminal);
        let listing = vec![converged, escalated, working.clone(), ended];
        let progress_of = HashMap::new();
        let owed = owed_action_count(&listing, &progress_of);
        assert_eq!(owed, 2, "two pipelines owe an operator action");
        let html = IndexTemplate {
            depths: QueueDepths::tally(&listing),
            filter_label: "all",
            owed,
            first_pass_yield: None,
            rows: lineage_rows(&listing, None, test_now(), &progress_of),
        }
        .render()
        .expect("index renders");
        assert!(
            html.contains("your move: 2"),
            "the tally counts the waiting rows: {html}"
        );
        assert_eq!(
            html.matches(">YOUR MOVE<").count(),
            2,
            "one chip per waiting row: {html}"
        );
        // The chip sits in the waiting rows only.
        for (id, marked) in [
            ("0193c9e4-7f3a-7000-8000-00000000aaa1", true),
            ("0193c9e4-7f3a-7000-8000-00000000aaa2", true),
            ("0193c9e4-7f3a-7000-8000-00000000aaa3", false),
            ("0193c9e4-7f3a-7000-8000-00000000aaa4", false),
        ] {
            let start = html
                .find(&format!("data-request-id=\"{id}\""))
                .expect("row present");
            let end = html[start..].find("</tr>").expect("row closes") + start;
            assert_eq!(
                html[start..end].contains(">YOUR MOVE<"),
                marked,
                "owed-action marker for {id}: {html}"
            );
        }
    }

    /// The tally derives from the same banner mapping the rows render:
    /// a resumed escalation reads as working and is not counted as owed.
    #[test]
    fn owed_tally_follows_the_resumed_escalation_refinement() {
        let mut escalated = plan_summary(
            Queue::Escalated,
            runs::SubStatus::EscalationGate("review".to_owned()),
        );
        escalated.workflow_type = "execute".to_owned();
        assert_eq!(
            owed_action_count(std::slice::from_ref(&escalated), &HashMap::new()),
            1
        );
        // An accepted disposition re-opened a stage: the run is working.
        let ops = vec![runs::StageOperation {
            stage_name: "fix".to_owned(),
            attempt: 3,
            completed: false,
            stage_verdict: None,
            dispatched_at: Utc.timestamp_opt(1_766_992_950, 0).unwrap(),
            completed_at: None,
        }];
        let mut progress_of = HashMap::new();
        progress_of.insert(
            escalated.request_id.clone(),
            run_progress(&escalated, &[], &ops, test_now()).expect("exec strip"),
        );
        assert_eq!(
            owed_action_count(std::slice::from_ref(&escalated), &progress_of),
            0,
            "a resumed escalation is working, not owed"
        );
    }

    /// The escalated run page links the escalation detail already on the
    /// page (the timeline anchor); non-escalated pages carry no such link.
    #[test]
    fn detail_escalated_banner_links_the_escalation_detail() {
        let escalated = render_detail_for(
            Queue::Escalated,
            runs::SubStatus::EscalationGate("code".to_owned()),
            Vec::new(),
        );
        assert!(
            escalated.contains("href=\"#timeline\""),
            "the waiting banner links the on-page escalation detail: {escalated}"
        );
        assert!(escalated.contains("id=\"timeline\""), "{escalated}");
        for html in [
            render_detail_for(Queue::InFlight, runs::SubStatus::Planning, Vec::new()),
            render_detail_for(Queue::Terminal, runs::SubStatus::Completed, Vec::new()),
            render_detail_for(
                Queue::AwaitingRatification,
                runs::SubStatus::Converged,
                Vec::new(),
            ),
        ] {
            assert!(
                !html.contains("class=\"banner-link\""),
                "only escalated pages link the escalation detail: {html}"
            );
        }
    }

    /// Task 4: terminal and escalated runs carry a prominent stopped
    /// banner with the final status and gate; active runs carry none.
    #[test]
    fn detail_stop_banner_states_final_status_and_gate() {
        let escalated = render_detail_for(
            Queue::Escalated,
            runs::SubStatus::EscalationGate("code".to_owned()),
            Vec::new(),
        );
        assert!(escalated.contains("class=\"stop-banner\""));
        assert!(escalated.contains("This run has stopped: escalated at gate code."));

        let completed = render_detail_for(Queue::Terminal, runs::SubStatus::Completed, Vec::new());
        assert!(completed.contains("This run has stopped: completed."));

        let active = render_detail_for(
            Queue::InFlight,
            runs::SubStatus::ExecutionDispatched,
            Vec::new(),
        );
        assert!(!active.contains("class=\"stop-banner\""));
    }

    /// Task 4: when the latest record is unreadable, the banner explains
    /// that the run state cannot be determined and why.
    #[test]
    fn detail_unreadable_banner_explains_why_state_is_unknown() {
        let html = render_detail_for(
            Queue::Escalated,
            runs::SubStatus::Unreadable,
            vec![TimelineEvent::UnreadableRecord {
                at: Utc.timestamp_opt(1_766_992_820, 0).unwrap(),
                seq: 9,
                record_hash: "e".repeat(64),
                detail: "unsupported schema_version evidence-envelope.v9".to_owned(),
            }],
        );
        assert!(html.contains("class=\"stop-banner\""));
        assert!(html.contains(
            "Run state cannot be determined: the latest evidence record is unreadable \
             (unsupported schema_version evidence-envelope.v9)."
        ));
    }

    // -- Lineage: plan and execution runs read as one pipeline. --

    const PLAN_ID: &str = "0193c9e4-7f3a-7000-8000-0123456789ab";
    const EXEC_ID: &str = "0193c9e4-7f3a-7000-8000-00000000e4ec";

    /// MAMBO-5-12 (AC5): a pipeline is ONE index row — the plan leads it,
    /// the row carries the furthest plane's status (the newest execution
    /// generation's), surfaces at the newest member's position, and the
    /// queue filter reads the pipeline's effective status.
    #[test]
    fn index_collapses_a_pipeline_into_one_row() {
        let plan = summary(PLAN_ID, Queue::Terminal);
        let mut exec = summary(EXEC_ID, Queue::InFlight);
        exec.parent_request_id = Some(PLAN_ID.to_owned());
        let unrelated = summary("0193c9e4-7f3a-7000-8000-000000000bbb", Queue::InFlight);
        // Library order is most-recent-first: exec, unrelated, plan.
        let listing = [exec, unrelated, plan];

        let rows = lineage_rows(&listing, None, test_now(), &HashMap::new());
        let ids: Vec<&str> = rows.iter().map(|row| row.request_id.as_str()).collect();
        assert_eq!(
            ids,
            [PLAN_ID, "0193c9e4-7f3a-7000-8000-000000000bbb"],
            "the pipeline collapses to its plan row, surfacing at the newest \
             member's (execution's) position"
        );
        assert_eq!(
            rows[0].queue, "in-flight",
            "the pipeline row carries the furthest plane's queue"
        );
        assert_eq!(
            rows[0].live_id, EXEC_ID,
            "live polling follows the plane that is actually moving"
        );
        assert_eq!(
            rows[0]
                .pipeline_children
                .iter()
                .map(|child| child.request_id.as_str())
                .collect::<Vec<_>>(),
            [EXEC_ID]
        );
        assert!(!rows[0].orphan);

        // The queue filter reads the pipeline's effective status: the
        // in-flight view keeps the pipeline (its execution is in flight)
        // and the terminal view drops it.
        let rows = lineage_rows(&listing, Some(Queue::InFlight), test_now(), &HashMap::new());
        let ids: Vec<&str> = rows.iter().map(|row| row.request_id.as_str()).collect();
        assert_eq!(
            ids,
            [PLAN_ID, "0193c9e4-7f3a-7000-8000-000000000bbb"],
            "the pipeline row passes the filter its execution plane matches"
        );
        let rows = lineage_rows(&listing, Some(Queue::Terminal), test_now(), &HashMap::new());
        assert!(
            rows.is_empty(),
            "a pipeline whose execution is still moving is not terminal"
        );

        // The tallies agree with the collapsed rows: two in-flight
        // pipelines, zero terminal.
        let depths = QueueDepths::tally(&listing);
        assert_eq!(depths.in_flight, 2);
        assert_eq!(depths.terminal, 0);
    }

    /// MAMBO-5-12 (AC5): the index renders the collapsed pipeline row with
    /// links to its execution generations, and an orphan execution (parent
    /// outside the run universe) renders as its own flagged row with the
    /// parent named as plain text — never a dead link.
    #[test]
    fn index_renders_pipeline_rows_and_flags_orphans() {
        let plan = summary(PLAN_ID, Queue::Terminal);
        let mut exec = summary(EXEC_ID, Queue::InFlight);
        exec.parent_request_id = Some(PLAN_ID.to_owned());
        let listing = [exec, plan];
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&listing),
            filter_label: "all",
            owed: 0,
            rows: lineage_rows(&listing, None, test_now(), &HashMap::new()),
        }
        .render()
        .expect("index renders");
        assert!(
            !html.contains(&format!("data-request-id=\"{EXEC_ID}\"")),
            "the execution run is not its own row"
        );
        assert!(html.contains(&format!(
            "▸ <a class=\"mono\" href=\"/runs/{EXEC_ID}\" title=\"{EXEC_ID}\">execution"
        )));
        assert!(!html.contains("orphan execution"));

        // Orphan: the parent id is on record but absent from the universe.
        let mut orphan = summary(EXEC_ID, Queue::InFlight);
        orphan.parent_request_id = Some(PLAN_ID.to_owned());
        let listing = [orphan];
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&listing),
            filter_label: "all",
            owed: 0,
            rows: lineage_rows(&listing, None, test_now(), &HashMap::new()),
        }
        .render()
        .expect("index renders");
        assert!(html.contains("orphan execution"));
        assert!(
            !html.contains(&format!("href=\"/runs/{PLAN_ID}\"")),
            "an unresolvable parent is plain text, not a dead link"
        );
    }

    /// MAMBO-5-12 (AC5): an orphan execution run's page flags the orphan
    /// state and names its unresolvable plan request as plain text.
    #[test]
    fn detail_flags_an_orphan_execution_run() {
        let mut summary = summary(EXEC_ID, Queue::InFlight);
        summary.parent_request_id = Some(PLAN_ID.to_owned());
        let detail = RunDetail {
            summary,
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&detail.summary)),
            run: DetailView::from_detail(&detail, &[], &HashMap::new(), &[], test_now()),
        }
        .render()
        .expect("detail template renders");
        assert!(html.contains("orphan execution"));
        assert!(html.contains("Dispatched by plan run"));
        assert!(
            !html.contains(&format!("href=\"/runs/{PLAN_ID}\"")),
            "an unresolvable parent is plain text, not a dead link"
        );
    }

    /// MAMBO-5-12 (AC1/AC3): a plan run's page is the unified pipeline
    /// page — one plane-labeled progress strip, the execution generation
    /// as an anchored section, the child's events merged into the one
    /// plane-labeled timeline — and it keeps refreshing while that
    /// execution run is still moving even though the plan itself settled.
    #[test]
    fn detail_inlines_dispatched_execution_runs_on_the_plan_page() {
        const META: &str = "<meta http-equiv=\"refresh\" content=\"30\">";
        let plan = RunDetail {
            summary: summary(PLAN_ID, Queue::Terminal),
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let mut child_summary = summary(EXEC_ID, Queue::InFlight);
        child_summary.parent_request_id = Some(PLAN_ID.to_owned());
        let child = RunDetail {
            summary: child_summary,
            events: vec![stage_event("evidence-envelope.v1", Vec::new(), Vec::new())],
            spend: RunSpend::zero(),
        };
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&plan.summary)),
            run: DetailView::from_detail(
                &plan,
                std::slice::from_ref(&child),
                &HashMap::new(),
                &[],
                test_now(),
            ),
        }
        .render()
        .expect("detail template renders");
        assert!(html.contains("<h2>Stage attempts</h2>"));
        assert!(
            html.contains(&format!("id=\"execution-{EXEC_ID}\"")),
            "the execution generation is an anchored section of the one page"
        );
        assert!(html.contains("generation 1 of 1"));
        assert!(
            html.contains("class=\"badge plane-plan\"") && html.contains(">plan</span>"),
            "the pipeline strip labels the plan plane"
        );
        assert!(
            html.contains("class=\"badge plane-exec\"") && html.contains(">execution</span>"),
            "the pipeline strip labels the execution plane"
        );
        assert!(
            html.contains("architect"),
            "the child's events merge into the unified timeline"
        );
        assert!(
            html.contains(META),
            "the plan page refreshes while its execution run is active"
        );

        // A stopped execution run carries its own stopped note and stops
        // the refresh (the plan is terminal too).
        let mut stopped_summary = summary(EXEC_ID, Queue::Escalated);
        stopped_summary.parent_request_id = Some(PLAN_ID.to_owned());
        stopped_summary.sub_status = runs::SubStatus::EscalationGate("code".to_owned());
        let stopped_child = RunDetail {
            summary: stopped_summary,
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&plan.summary)),
            run: DetailView::from_detail(
                &plan,
                std::slice::from_ref(&stopped_child),
                &HashMap::new(),
                &[],
                test_now(),
            ),
        }
        .render()
        .expect("detail template renders");
        assert!(html.contains("This run has stopped: escalated at gate code."));
        assert!(!html.contains("http-equiv=\"refresh\""));
    }

    /// A stage event with a chosen name and instant, for merged-timeline
    /// ordering scenarios.
    fn named_stage_event(name: &str, epoch: i64) -> TimelineEvent {
        match stage_event("evidence-envelope.v1", Vec::new(), Vec::new()) {
            TimelineEvent::Stage {
                stage_id,
                stage_kind,
                verdict,
                verdict_kind,
                attempts,
                execution_plane,
                defects,
                artifacts,
                model_invocations,
                spend,
                schema_version,
                ..
            } => TimelineEvent::Stage {
                at: Utc.timestamp_opt(epoch, 0).unwrap(),
                stage_id,
                name: name.to_owned(),
                stage_kind,
                verdict,
                verdict_kind,
                attempts,
                started_at: Utc.timestamp_opt(epoch - 5, 0).unwrap(),
                ended_at: Utc.timestamp_opt(epoch - 2, 0).unwrap(),
                execution_plane,
                defects,
                artifacts,
                model_invocations,
                spend,
                schema_version,
            },
            _ => unreachable!("stage_event builds a stage event"),
        }
    }

    /// MAMBO-5-12 (AC3): the unified timeline merges both planes' events
    /// into one newest-first order, labels every entry with its plane,
    /// and drops nothing.
    #[test]
    fn merged_timeline_orders_both_planes_and_drops_nothing() {
        let plan = RunDetail {
            summary: summary(PLAN_ID, Queue::Terminal),
            events: vec![
                named_stage_event("architect", 1_766_992_100),
                named_stage_event("tickets", 1_766_992_300),
            ],
            spend: RunSpend::zero(),
        };
        let mut child_summary = summary(EXEC_ID, Queue::InFlight);
        child_summary.parent_request_id = Some(PLAN_ID.to_owned());
        let child = RunDetail {
            summary: child_summary,
            events: vec![
                named_stage_event("code", 1_766_992_200),
                named_stage_event("test", 1_766_992_400),
            ],
            spend: RunSpend::zero(),
        };
        let view = DetailView::from_detail(
            &plan,
            std::slice::from_ref(&child),
            &HashMap::new(),
            &[],
            test_now(),
        );
        let order: Vec<(&str, &str)> = view
            .events
            .iter()
            .map(|entry| {
                (
                    entry.plane.as_str(),
                    entry.event.stage.as_ref().expect("stage").name.as_str(),
                )
            })
            .collect();
        assert_eq!(
            order,
            [
                ("execution", "test"),
                ("plan", "tickets"),
                ("execution", "code"),
                ("plan", "architect"),
            ],
            "every event of both planes, merged newest-first, plane-labeled"
        );
        assert!(
            view.events
                .iter()
                .all(|entry| !entry.plane_class.is_empty()),
            "merged entries carry a plane badge class"
        );

        // A run with no children keeps its unlabeled timeline.
        let solo = DetailView::from_detail(&plan, &[], &HashMap::new(), &[], test_now());
        assert!(solo.events.iter().all(|entry| entry.plane.is_empty()));
        assert!(solo.planes.is_empty());
        assert!(solo.pipeline_spend.is_none());
    }

    /// MAMBO-5-12 (AC4): pipeline spend reports each plane's own
    /// aggregate verbatim and their sum as the pipeline total.
    #[test]
    fn pipeline_spend_splits_planes_and_sums_the_total() {
        let plan_spend = RunSpend {
            cost_usd: 1.25,
            input_tokens: 1000,
            cached_input_tokens: 100,
            output_tokens: 200,
            invocations: 3,
        };
        let exec_spend = RunSpend {
            cost_usd: 2.50,
            input_tokens: 4000,
            cached_input_tokens: 400,
            output_tokens: 800,
            invocations: 7,
        };
        let plan = RunDetail {
            summary: summary(PLAN_ID, Queue::Terminal),
            events: Vec::new(),
            spend: plan_spend.clone(),
        };
        let mut child_summary = summary(EXEC_ID, Queue::InFlight);
        child_summary.parent_request_id = Some(PLAN_ID.to_owned());
        let child = RunDetail {
            summary: child_summary,
            events: Vec::new(),
            spend: exec_spend.clone(),
        };
        let view = DetailView::from_detail(
            &plan,
            std::slice::from_ref(&child),
            &HashMap::new(),
            &[],
            test_now(),
        );
        let pipeline = view.pipeline_spend.expect("pipeline spend");
        let expected_plan = SpendTotalsView::from_spend(&plan_spend);
        let expected_exec = SpendTotalsView::from_spend(&exec_spend);
        let expected_total = SpendTotalsView::from_spend(&RunSpend {
            cost_usd: 3.75,
            input_tokens: 5000,
            cached_input_tokens: 500,
            output_tokens: 1000,
            invocations: 10,
        });
        assert_eq!(pipeline.plan.cost_usd, expected_plan.cost_usd);
        assert_eq!(pipeline.execution.cost_usd, expected_exec.cost_usd);
        assert_eq!(pipeline.total.cost_usd, expected_total.cost_usd);
        assert_eq!(pipeline.total.input_tokens, expected_total.input_tokens);
        assert_eq!(
            pipeline.total.cached_input_tokens,
            expected_total.cached_input_tokens
        );
        assert_eq!(pipeline.total.output_tokens, expected_total.output_tokens);
        assert_eq!(pipeline.total.invocations, expected_total.invocations);
    }

    /// MAMBO-5-12 (AC7): a re-armed pipeline groups every generation on
    /// the one page — newest first, each an anchored section with its
    /// ordinal — and the merged timeline disambiguates the generations'
    /// plane labels with their short ids.
    #[test]
    fn re_armed_generations_group_newest_first_on_one_page() {
        const EXEC2_ID: &str = "0193c9e4-7f3a-7000-8000-00000000e4ed";
        let plan = RunDetail {
            summary: summary(PLAN_ID, Queue::Terminal),
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let mut first = summary(EXEC_ID, Queue::Escalated);
        first.parent_request_id = Some(PLAN_ID.to_owned());
        let mut second = summary(EXEC2_ID, Queue::InFlight);
        second.parent_request_id = Some(PLAN_ID.to_owned());
        // Dispatch order: oldest generation first.
        let children = [
            RunDetail {
                summary: first,
                events: vec![named_stage_event("code", 1_766_992_100)],
                spend: RunSpend::zero(),
            },
            RunDetail {
                summary: second,
                events: vec![named_stage_event("code", 1_766_992_200)],
                spend: RunSpend::zero(),
            },
        ];
        let view = DetailView::from_detail(&plan, &children, &HashMap::new(), &[], test_now());
        assert_eq!(
            view.children
                .iter()
                .map(|child| (child.generation, child.summary.request_id.as_str()))
                .collect::<Vec<_>>(),
            [(2, EXEC2_ID), (1, EXEC_ID)],
            "generations render newest first"
        );
        assert!(view.children.iter().all(|child| child.generations == 2));
        assert!(
            view.events
                .iter()
                .filter(|entry| entry.plane != "plan")
                .all(|entry| entry.plane.starts_with("execution ")),
            "multi-generation plane labels carry the generation's short id"
        );
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&plan.summary)),
            run: view,
        }
        .render()
        .expect("detail template renders");
        assert!(html.contains(&format!("id=\"execution-{EXEC_ID}\"")));
        assert!(html.contains(&format!("id=\"execution-{EXEC2_ID}\"")));
        let newest = html
            .find("generation 2 of 2")
            .expect("newest generation badge");
        let oldest = html
            .find("generation 1 of 2")
            .expect("oldest generation badge");
        assert!(newest < oldest, "the newest generation leads the page");
        assert!(
            html.contains("generation 2 of 2 ("),
            "the pipeline strip names the generation it shows"
        );
    }

    /// MAMBO-5-12 (AC2): fix attempts carry a debug-loop note naming the
    /// exact test/review verdict that provoked them, and deterministic
    /// test attempts are flagged as agentless.
    #[test]
    fn fix_attempts_name_the_verdict_that_provoked_them() {
        let base = test_now() - chrono::Duration::seconds(900);
        let step = |offset: i64| base + chrono::Duration::seconds(offset);
        let rollups = vec![
            test_rollup("code", 1, Some("pass"), step(0), Some(step(10)), Some(1.0)),
            test_rollup("test", 1, Some("fail"), step(20), Some(step(30)), None),
            test_rollup("fix", 1, Some("pass"), step(40), Some(step(50)), Some(2.0)),
            test_rollup("test", 2, Some("fail"), step(60), Some(step(70)), None),
            test_rollup("fix", 2, Some("pass"), step(80), Some(step(90)), Some(2.0)),
            test_rollup(
                "review",
                1,
                Some("hold"),
                step(100),
                Some(step(110)),
                Some(0.5),
            ),
            test_rollup("fix", 3, None, step(120), None, None),
        ];
        let attempts = HashMap::from([(EXEC_ID.to_owned(), rollups)]);
        let views = attempt_views(EXEC_ID, &attempts, test_now());
        let notes: Vec<&str> = views
            .iter()
            .filter(|view| view.stage_name == "fix")
            .map(|view| view.loop_note.as_str())
            .collect();
        assert_eq!(
            notes,
            [
                "debug loop — fixing test attempt 1 (fail)",
                "debug loop — fixing test attempt 2 (fail)",
                "debug loop — fixing review attempt 1 (hold)",
            ],
            "two test→fix cycles and a review→fix read as distinct loops"
        );
        assert!(
            views
                .iter()
                .filter(|view| view.stage_name == "test")
                .all(|view| view.deterministic),
            "the deterministic test stage is flagged as agentless"
        );
        assert!(
            views
                .iter()
                .filter(|view| view.stage_name != "test")
                .all(|view| !view.deterministic
                    && (view.stage_name == "fix" || view.loop_note.is_empty())),
            "non-fix, non-test attempts carry no loop note"
        );
    }

    // -- SALSA-3-41: live stage heartbeat and operation timeline. --

    fn test_beat(stage_id: &str, calls: i64, cost_usd: f64, last: DateTime<Utc>) -> StageHeartbeat {
        StageHeartbeat {
            stage_id: stage_id.to_owned(),
            model: "test-model".to_owned(),
            calls,
            cost_usd,
            input_tokens: 1500,
            output_tokens: 300,
            last_recorded_at: last,
        }
    }

    fn test_rollup(
        stage: &str,
        attempt: i64,
        verdict: Option<&str>,
        dispatched: DateTime<Utc>,
        completed: Option<DateTime<Utc>>,
        cost_usd: Option<f64>,
    ) -> AttemptRollup {
        AttemptRollup {
            stage_id: format!("stage-{stage}-{attempt}"),
            stage_name: stage.to_owned(),
            attempt,
            open: completed.is_none(),
            verdict: verdict.map(str::to_owned),
            dispatched_at: dispatched,
            completed_at: completed,
            cost_usd,
            outputs: Vec::new(),
        }
    }

    /// AC2: the heartbeat read set is exactly the rendered rows — the
    /// same queue filter the page applies — minus terminal runs.
    #[test]
    fn heartbeat_read_set_is_the_rendered_non_terminal_runs() {
        let summaries = vec![
            summary("term", Queue::Terminal),
            summary("flight", Queue::InFlight),
            summary("waiting", Queue::AwaitingRatification),
            summary("esc", Queue::Escalated),
        ];
        assert_eq!(heartbeat_ids(&summaries), ["flight", "waiting", "esc"]);
        assert!(heartbeat_ids(&[]).is_empty());

        // The index reads heartbeats for its rendered rows' live ids: a
        // collapsed pipeline polls the execution run that is moving.
        let plan = summary(PLAN_ID, Queue::Terminal);
        let mut exec = summary(EXEC_ID, Queue::InFlight);
        exec.parent_request_id = Some(PLAN_ID.to_owned());
        let listing = [exec, plan];
        let rows = lineage_rows(&listing, None, test_now(), &HashMap::new());
        assert_eq!(row_heartbeat_ids(&rows), [EXEC_ID]);
    }

    /// AC1: an in-flight index row renders the heartbeat — call count,
    /// spend, and relative last-call age — while terminal rows are
    /// untouched; the signature folds into the row fingerprint.
    #[test]
    fn index_renders_heartbeat_calls_spend_and_age_for_in_flight_rows() {
        let now = test_now();
        let flight = summary("flight", Queue::InFlight);
        let term = summary("term", Queue::Terminal);
        let mut rows = vec![
            RunRowView::from_summary(&flight, now),
            RunRowView::from_summary(&term, now),
        ];
        let heartbeats = HashMap::from([(
            "flight".to_owned(),
            vec![test_beat(
                "stage-open",
                2,
                1.75,
                now - chrono::Duration::seconds(12),
            )],
        )]);
        let fingerprint_before = rows[0].fingerprint.clone();
        attach_heartbeats(&mut rows, &heartbeats, now);
        assert!(
            rows[0].fingerprint.starts_with(&fingerprint_before),
            "existing fingerprint inputs are preserved"
        );
        assert_ne!(
            rows[0].fingerprint, fingerprint_before,
            "the heartbeat signature folds into the fingerprint"
        );
        assert!(
            rows[1].heartbeat.is_none(),
            "terminal rows render exactly as before"
        );
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(&[flight, term]),
            filter_label: "all",
            owed: 0,
            rows,
        }
        .render()
        .expect("index template renders");
        assert!(html.contains("active 12s ago"), "badge with relative age");
        assert!(html.contains("2 calls · $1.75"), "call count and spend");
        assert_eq!(
            html.matches("class=\"heartbeat\"").count(),
            1,
            "only the in-flight row grew a heartbeat cell"
        );
    }

    /// AC3: zero attribution rows for an in-flight run is the honest
    /// `starting` state, not a stall.
    #[test]
    fn in_flight_run_with_no_attribution_renders_starting_badge() {
        let now = test_now();
        let flight = summary("flight", Queue::InFlight);
        let mut rows = vec![RunRowView::from_summary(&flight, now)];
        attach_heartbeats(&mut rows, &HashMap::new(), now);
        let view = rows[0].heartbeat.as_ref().expect("starting view attached");
        assert_eq!(view.badge_label, "starting");
        assert_eq!(view.badge_class, "verdict-neutral");
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&flight)),
            filter_label: "all",
            owed: 0,
            rows,
        }
        .render()
        .expect("index template renders");
        assert!(html.contains(">starting</span>"));
    }

    /// AC3: a stalled open stage renders amber through the existing
    /// severity color system.
    #[test]
    fn stalled_in_flight_row_renders_amber_badge() {
        let now = test_now();
        let flight = summary("flight", Queue::InFlight);
        let mut rows = vec![RunRowView::from_summary(&flight, now)];
        let heartbeats = HashMap::from([(
            "flight".to_owned(),
            vec![test_beat(
                "stage-open",
                106,
                4.81,
                now - chrono::Duration::seconds(1020),
            )],
        )]);
        attach_heartbeats(&mut rows, &heartbeats, now);
        let html = IndexTemplate {
            first_pass_yield: None,
            depths: QueueDepths::tally(std::slice::from_ref(&flight)),
            filter_label: "all",
            owed: 0,
            rows,
        }
        .render()
        .expect("index template renders");
        assert!(
            html.contains("badge verdict-hold\""),
            "amber severity class"
        );
        assert!(html.contains(">stalled 17m ago</span>"));
    }

    /// AC5 at the wiring level: the same run with one more attribution
    /// row produces a different row fingerprint.
    #[test]
    fn fingerprint_treats_a_new_attribution_row_as_material() {
        let now = test_now();
        let flight = summary("flight", Queue::InFlight);
        let mut before = vec![RunRowView::from_summary(&flight, now)];
        let mut after = vec![RunRowView::from_summary(&flight, now)];
        attach_heartbeats(
            &mut before,
            &HashMap::from([(
                "flight".to_owned(),
                vec![test_beat("s", 2, 1.75, now - chrono::Duration::seconds(40))],
            )]),
            now,
        );
        attach_heartbeats(
            &mut after,
            &HashMap::from([(
                "flight".to_owned(),
                vec![test_beat("s", 3, 1.95, now - chrono::Duration::seconds(10))],
            )]),
            now,
        );
        assert_ne!(before[0].fingerprint, after[0].fingerprint);
    }

    /// The detail page renders the open stage's heartbeat line (model,
    /// calls, spend, tokens, age) and the stage attempt history (name,
    /// attempt, outcome, cost, relative ages) in dispatch order, with an
    /// open attempt honestly `in progress` and each stage linking to its
    /// inspection view (MAMBO-5-10 AC4).
    #[test]
    fn detail_renders_heartbeat_line_and_attempt_history() {
        let now = test_now();
        let detail = RunDetail {
            summary: uuid_summary(Queue::InFlight),
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let id = detail.summary.request_id.clone();
        let attempts = HashMap::from([(
            id.clone(),
            vec![
                test_rollup(
                    "code",
                    1,
                    Some("pass"),
                    now - chrono::Duration::seconds(180),
                    Some(now - chrono::Duration::seconds(150)),
                    Some(12.5),
                ),
                test_rollup(
                    "review",
                    1,
                    None,
                    now - chrono::Duration::seconds(140),
                    None,
                    None,
                ),
            ],
        )]);
        let heartbeats = HashMap::from([(
            id.clone(),
            vec![test_beat(
                "stage-open",
                2,
                1.75,
                now - chrono::Duration::seconds(12),
            )],
        )]);
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&detail.summary)),
            run: DetailView::from_detail(&detail, &[], &HashMap::new(), &[], now)
                .with_live(&heartbeats, now)
                .with_attempts(&attempts, now),
        }
        .render()
        .expect("detail template renders");
        assert!(
            html.contains("model test-model · 2 calls · $1.75 · 1,500 in / 300 out tokens"),
            "heartbeat detail line, got: {html}"
        );
        assert!(html.contains("active 12s ago"));
        assert!(html.contains("<h2>Stage attempts</h2>"));
        let code = html
            .find("/stages/code/attempts/1")
            .expect("code attempt link");
        let review = html
            .find("/stages/review/attempts/1")
            .expect("review attempt link");
        assert!(code < review, "attempts render in dispatch order");
        assert!(
            html.contains(&format!("/runs/{id}/stages/code/attempts/1")),
            "each row links to the per-stage inspection view"
        );
        assert!(html.contains("attempt 1"));
        assert!(html.contains("verdict-pass\">pass"));
        assert!(
            html.contains("verdict-neutral\">in progress"),
            "an open attempt reads as in progress"
        );
        assert!(html.contains("cost $12.50"), "attributed cost per attempt");
        assert!(html.contains("cost -"), "no attribution renders as -");
        assert!(html.contains("dispatched <span"));
        assert!(html.contains("completed <span"));
    }

    /// A run with no durable operation rows keeps the existing detail
    /// layout — no stage-attempts section at all.
    #[test]
    fn detail_without_attempts_renders_no_attempt_section() {
        let now = test_now();
        let detail = RunDetail {
            summary: uuid_summary(Queue::InFlight),
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&detail.summary)),
            run: DetailView::from_detail(&detail, &[], &HashMap::new(), &[], now)
                .with_live(&HashMap::new(), now)
                .with_attempts(&HashMap::new(), now),
        }
        .render()
        .expect("detail template renders");
        assert!(!html.contains("<h2>Stage attempts</h2>"));
        assert!(!html.contains("event-operation"));
    }

    /// Lineage: an inlined in-flight execution run carries its own
    /// heartbeat and attempt rows on the plan page, while the terminal
    /// plan run itself renders no heartbeat.
    #[test]
    fn detail_inlined_children_carry_their_own_heartbeat_and_attempts() {
        let now = test_now();
        let plan = RunDetail {
            summary: summary(PLAN_ID, Queue::Terminal),
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let mut child_summary = summary(EXEC_ID, Queue::InFlight);
        child_summary.parent_request_id = Some(PLAN_ID.to_owned());
        let child = RunDetail {
            summary: child_summary,
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let attempts = HashMap::from([(
            EXEC_ID.to_owned(),
            vec![test_rollup(
                "code",
                1,
                None,
                now - chrono::Duration::seconds(90),
                None,
                Some(0.05),
            )],
        )]);
        let heartbeats = HashMap::from([(
            EXEC_ID.to_owned(),
            vec![test_beat(
                "stage-open",
                1,
                0.05,
                now - chrono::Duration::seconds(5),
            )],
        )]);
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&plan.summary)),
            run: DetailView::from_detail(
                &plan,
                std::slice::from_ref(&child),
                &HashMap::new(),
                &[],
                now,
            )
            .with_live(&heartbeats, now)
            .with_attempts(&attempts, now),
        }
        .render()
        .expect("detail template renders");
        assert!(html.contains("model test-model · 1 call · $0.05"));
        assert!(html.contains("active 5s ago"));
        assert!(html.contains("event-operation"));
        assert!(html.contains(&format!("/runs/{EXEC_ID}/stages/code/attempts/1")));
        assert_eq!(
            html.matches("class=\"heartbeat\"").count(),
            1,
            "only the in-flight child renders a heartbeat line"
        );
    }

    /// MAMBO-5-10 AC5: a working banner on a run whose review stage is
    /// live names both outgoing transitions with the real remaining fix
    /// budget; non-working banners carry no next step.
    #[test]
    fn attach_next_step_names_transitions_for_working_banners_only() {
        let segments = |pulsing: &str| -> ProgressView {
            let summary = RunSummary {
                request_id: EXEC_ID.to_owned(),
                parent_request_id: None,
                workflow_type: "execute".to_owned(),
                ticket_path: "docs/tickets/phase-5/MAMBO-5-10.md".to_owned(),
                risk_tier: "T2".to_owned(),
                queue: Queue::InFlight,
                sub_status: SubStatus::DispatchedAwaitingEvidence,
                first_activity_at: test_now() - chrono::Duration::seconds(600),
                last_activity_at: test_now() - chrono::Duration::seconds(30),
                evidence_record_count: 2,
            };
            let ops = [StageOperation {
                stage_name: pulsing.to_owned(),
                attempt: 1,
                completed: false,
                stage_verdict: None,
                dispatched_at: test_now() - chrono::Duration::seconds(30),
                completed_at: None,
            }];
            run_progress(&summary, &[], &ops, test_now()).expect("execution strip")
        };
        let progress = segments("review");
        let fix_history = vec![test_rollup(
            "fix",
            1,
            Some("pass"),
            test_now() - chrono::Duration::seconds(500),
            Some(test_now() - chrono::Duration::seconds(400)),
            Some(12.5),
        )];
        let mut working = ActionBanner {
            family: "working",
            text: "system working".to_owned(),
            command: String::new(),
            next: String::new(),
        };
        attach_next_step(&mut working, Some(&progress), &fix_history);
        assert_eq!(
            working.next,
            "next: on go → test gate; on hold → fix (attempt 2, $27.50 remaining)"
        );
        let mut ended = ActionBanner {
            family: "ended",
            text: "ended".to_owned(),
            command: String::new(),
            next: String::new(),
        };
        attach_next_step(&mut ended, Some(&progress), &fix_history);
        assert!(ended.next.is_empty(), "only working banners owe a next");
        let mut no_pulse = ActionBanner {
            family: "working",
            text: "system working".to_owned(),
            command: String::new(),
            next: String::new(),
        };
        attach_next_step(&mut no_pulse, None, &fix_history);
        assert!(no_pulse.next.is_empty(), "no active stage, no claim");
    }

    /// MAMBO-5-10: the banner's next-step note renders on the page while
    /// staying out of the material-change fingerprint the polling client
    /// compares.
    #[test]
    fn banner_next_renders_and_is_not_material() {
        let now = test_now();
        let detail = RunDetail {
            summary: uuid_summary(Queue::InFlight),
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let mut view = DetailView::from_detail(&detail, &[], &HashMap::new(), &[], now);
        view.summary.banner.family = "working";
        view.summary.banner.next = "next: review".to_owned();
        assert!(
            !view.summary.fingerprint.contains("next: review"),
            "the note never participates in the fingerprint"
        );
        let html = DetailTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&detail.summary)),
            run: view,
        }
        .render()
        .expect("detail template renders");
        assert!(
            html.contains("<span class=\"banner-next\">next: review</span>"),
            "the banner carries the next-step note"
        );
    }

    // -- MAMBO-5-10: the per-stage inspection view. ----------------------

    /// A malformed request id, a non-numeric attempt, and an attempt
    /// below one are all 404s decided before any database access.
    #[tokio::test]
    async fn stage_view_validates_the_path_before_any_database_access() {
        for path in [
            "/runs/not-a-uuid/stages/review/attempts/1",
            "/runs/0193c9e4-7f3a-7000-8000-0123456789ab/stages/review/attempts/two",
            "/runs/0193c9e4-7f3a-7000-8000-0123456789ab/stages/review/attempts/0",
            "/runs/0193c9e4-7f3a-7000-8000-0123456789ab/stages/review/attempts/-1",
        ] {
            let (status, _) = send(
                offline_router(),
                Request::get(path).body(Body::empty()).unwrap(),
            )
            .await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{path} must be 404");
        }
    }

    fn stage_fixture_rollup(stage: &str, outputs: Vec<stage::OutputRef>) -> AttemptRollup {
        let now = test_now();
        AttemptRollup {
            stage_id: format!("stage-{stage}-2"),
            stage_name: stage.to_owned(),
            attempt: 2,
            open: false,
            verdict: Some("hold".to_owned()),
            dispatched_at: now - chrono::Duration::seconds(300),
            completed_at: Some(now - chrono::Duration::seconds(120)),
            cost_usd: Some(3.25),
            outputs,
        }
    }

    /// AC2: the stage page renders the attempt's metadata — stage, kind,
    /// harness, attempt, outcome, instants, cost, stage id — plus the run
    /// banner and a back link to the run.
    #[test]
    fn stage_page_renders_attempt_metadata_and_run_context() {
        let now = test_now();
        let rollup = stage_fixture_rollup("review", Vec::new());
        let html = StageTemplate {
            depths: QueueDepths::tally(&[]),
            view: StagePageView::new(
                EXEC_ID,
                &rollup,
                ActionBanner {
                    family: "working",
                    text: "system working — review underway".to_owned(),
                    command: String::new(),
                    next: "next: on go → test gate; on hold → fix (attempt 1, $40.00 \
                           remaining)"
                        .to_owned(),
                },
                pipeline_strip("review", std::slice::from_ref(&rollup)),
                None,
                Vec::new(),
                now,
            ),
        }
        .render()
        .expect("stage template renders");
        assert!(html.contains("<th>stage</th>"));
        assert!(html.contains("review"));
        assert!(html.contains("<th>kind</th><td>probabilistic</td>"));
        assert!(html.contains("<th>harness</th><td>codex</td>"));
        assert!(html.contains("attempt 2"));
        assert!(html.contains("verdict-hold\">hold"));
        assert!(
            html.contains("<td class=\"num\">$3.25</td>"),
            "cost: {html}"
        );
        assert!(html.contains("stage-review-2"), "stage id shown");
        assert!(
            html.contains(&format!("href=\"/runs/{EXEC_ID}\"")),
            "back link to the run"
        );
        assert!(
            html.contains("system working — review underway"),
            "the run banner travels with the drill-down"
        );
        assert!(
            html.contains("banner-next"),
            "next-step guidance on the stage page too"
        );
        assert!(
            html.contains(&format!("/runs/{EXEC_ID}/stages/review/attempts/2")),
            "the pipeline strip links recorded attempts"
        );
        assert!(
            html.contains("No transcript recorded for this attempt."),
            "a probabilistic stage without transcript rows says so"
        );
        assert!(html.contains("No output artifacts recorded for this attempt."));
    }

    /// AC1: `review.v1` renders inline as markdown prose and
    /// `review-findings.v1` as the findings table; other artifacts list
    /// name/digest/size only — bytes are never rendered.
    #[test]
    fn stage_page_renders_review_artifacts_inline_and_patches_as_references() {
        let now = test_now();
        let review_digest = format!("sha256:{}", "a".repeat(64));
        let findings_digest = format!("sha256:{}", "b".repeat(64));
        let patch_digest = format!("sha256:{}", "c".repeat(64));
        let rollup = stage_fixture_rollup("review", Vec::new());
        let artifacts = vec![
            StageArtifactView::from_output(
                &stage::OutputRef {
                    name: "review.v1".to_owned(),
                    digest: review_digest.clone(),
                },
                Some(&stage::ArtifactMeta {
                    size_bytes: 512,
                    media_type: "text/markdown".to_owned(),
                }),
                Some(b"# Review\n\n- holds on `lib.rs`\n".as_slice()),
            ),
            StageArtifactView::from_output(
                &stage::OutputRef {
                    name: "review-findings.v1".to_owned(),
                    digest: findings_digest.clone(),
                },
                Some(&stage::ArtifactMeta {
                    size_bytes: 128,
                    media_type: "application/json".to_owned(),
                }),
                Some(
                    br#"{"verdict":"HOLD","findings":[{"severity":"major","file":"src/lib.rs","message":"boundary unchecked"}]}"#
                        .as_slice(),
                ),
            ),
            StageArtifactView::from_output(
                &stage::OutputRef {
                    name: "patch.v1".to_owned(),
                    digest: patch_digest.clone(),
                },
                Some(&stage::ArtifactMeta {
                    size_bytes: 2048,
                    media_type: "text/x-patch".to_owned(),
                }),
                None,
            ),
        ];
        let html = StageTemplate {
            depths: QueueDepths::tally(&[]),
            view: StagePageView::new(
                EXEC_ID,
                &rollup,
                ActionBanner {
                    family: "ended",
                    text: "ended".to_owned(),
                    command: String::new(),
                    next: String::new(),
                },
                Vec::new(),
                None,
                artifacts,
                now,
            ),
        }
        .render()
        .expect("stage template renders");
        assert!(html.contains("<h3>Review</h3>"), "markdown heading: {html}");
        assert!(html.contains("<li>holds on <code>lib.rs</code></li>"));
        assert!(html.contains("verdict-hold\">HOLD"), "findings verdict");
        assert!(html.contains("<td class=\"mono\">src/lib.rs</td>"));
        assert!(html.contains("<td>boundary unchecked</td>"));
        assert!(html.contains("512 bytes"));
        assert!(html.contains("patch.v1"));
        assert!(html.contains("2048 bytes"));
        assert!(
            html.contains(&format!("href=\"/artifacts/{patch_digest}\"")),
            "the patch is a digest reference, never inlined"
        );
    }

    /// AC3: a deterministic stage says plainly that no agent ran — no
    /// fake empty transcript window.
    #[test]
    fn stage_page_is_honest_about_deterministic_stages() {
        let now = test_now();
        let rollup = stage_fixture_rollup("test", Vec::new());
        let html = StageTemplate {
            depths: QueueDepths::tally(&[]),
            view: StagePageView::new(
                EXEC_ID,
                &rollup,
                ActionBanner {
                    family: "ended",
                    text: "ended".to_owned(),
                    command: String::new(),
                    next: String::new(),
                },
                Vec::new(),
                None,
                Vec::new(),
                now,
            ),
        }
        .render()
        .expect("stage template renders");
        assert!(html.contains("<th>kind</th><td>deterministic</td>"));
        assert!(html.contains("<th>harness</th><td>-</td>"), "no agent");
        assert!(
            html.contains("Deterministic stage — scripted checks, no agent, no transcript."),
            "honest note instead of an empty window"
        );
        assert!(!html.contains("No transcript lines yet."));
    }

    /// AC1: the transcript page's pipeline strip links stages with
    /// recorded attempts to their latest attempt's inspection view.
    #[test]
    fn pipeline_strip_links_latest_recorded_attempts() {
        let rollups = vec![
            stage_fixture_rollup("review", Vec::new()),
            stage_fixture_rollup("code", Vec::new()),
        ];
        let strip = pipeline_strip("review", &rollups);
        let review = strip
            .iter()
            .find(|stage| stage.stage_name == "review")
            .expect("review chip");
        assert_eq!(review.attempt, Some(2), "latest recorded attempt");
        assert!(review.current);
        let fix = strip
            .iter()
            .find(|stage| stage.stage_name == "fix")
            .expect("fix chip");
        assert_eq!(fix.attempt, None, "no rows, no link");
    }
}
