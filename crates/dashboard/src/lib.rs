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

mod api;
mod board;
mod floor;
mod heartbeat;
mod kpi;
mod present;
mod progress;
mod session;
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
    EscalationDisposition, LatestOutcome, ModelSpend, Queue, RunDetail, RunSpend, RunSummary,
    RunsError, RunsFilter, RunsStore, SpendReport, StageFact, StageOperation, StageSpend,
    SubStatus, TicketStatus, TicketStatusOutcome, TimelineEvent,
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
        // Dashboard front door: `/` renders the 3-level Pipeline Workbench
        // (Entry Points -> Epic DAG & Parallel Lanes -> Slide-Over Inspector).
        // The legacy board and factory-floor overview keep their full
        // contracts at `/board` and `/runs`.
        .route("/", get(workbench_page))
        .route("/api/overview", get(api::overview_json))
        .route("/api/programs/{program_id}", get(api::program_detail_json))
        .route("/api/runs/{request_id}", get(api::run_inspector_json))
        .route(
            "/api/runs/{request_id}/transcript/{stage_id}",
            get(api::transcript_tail_json),
        )
        .route("/assets/workbench.css", get(workbench_css))
        .route("/assets/workbench.js", get(workbench_js))
        .route("/assets/js/format.js", get(workbench_format_js))
        .route("/assets/js/components.js", get(workbench_components_js))
        .route("/assets/js/api.js", get(workbench_api_js))
        .route("/assets/js/app.js", get(workbench_app_js))
        .route("/assets/js/containers.js", get(workbench_containers_js))
        .route("/assets/js/dag.js", get(workbench_dag_js))
        .route("/assets/js/detail.js", get(workbench_detail_js))
        .route("/runs", get(index))
        .route("/runs/{request_id}", get(run_detail))
        .route("/sessions/{request_id}", get(session_view))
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
        // Dashboard rethink MVP: the ticket-centric program board —
        // additive (new routes only), rendered from orchestration's own
        // program-dispatch read model, polled on the same 5s pattern.
        .route("/board", get(board::board_page))
        .route("/board.json", get(board::board_json))
        .route("/assets/board.js", get(board::board_js))
        // MAMBO-8-01: the factory-floor skin and its interaction layer,
        // plus the three self-hosted OFL families. Additive, GET-only,
        // embedded at build time — the binary serves every byte the
        // pages reference, so a rendered page has no external origin.
        .route("/assets/app.css", get(app_css))
        .route("/assets/floor.js", get(floor_js))
        .route("/assets/fonts/inter.woff2", get(font_inter))
        .route(
            "/assets/fonts/jetbrains-mono.woff2",
            get(font_jetbrains_mono),
        )
        .route("/assets/fonts/space-grotesk.woff2", get(font_space_grotesk))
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
    /// MAMBO-8-01: the segmented row-state filter. Additive — the
    /// legacy `?queue=` contract is untouched and the two compose. The
    /// poll target parses it too, so the client and the page always
    /// describe the same row set.
    view: Option<String>,
}

/// The five row-state filter keys the index segments offer.
const VIEW_KEYS: [&str; 5] = ["all", "inflight", "yourmove", "merged", "terminal"];

/// Parses `?view=`: absent is `all`, an unknown value is rejected before
/// any database access (the `?queue=` precedent).
fn parse_view(value: Option<&str>) -> Option<&'static str> {
    match value {
        None => Some("all"),
        Some(raw) => VIEW_KEYS.into_iter().find(|key| *key == raw),
    }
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
    let Some(view) = parse_view(params.view.as_deref()) else {
        return bad_request_page();
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let inputs = match stage_inputs(&state.store, &state.pool, &summaries).await {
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
    let first_pass_yield_figure = match kpi::first_pass_yield(&state.pool).await {
        Ok(value) => value,
        Err(error) => return database_error_page(&RunsError::Database(error)),
    };
    // MAMBO-8-01: the factory total and the per-pipeline cost column —
    // the existing bounded, SELECT-only spend roll-up `/spend` already
    // serves, mapped onto the rendered rows. No new query shape.
    let report = match state.store.spend().await {
        Ok(report) => report,
        Err(error) => return database_error_page(&error),
    };
    attach_costs(&mut rows, &report);
    attach_previews(&mut rows, &inputs.outcomes);
    let owed = owed_action_count(&summaries, &progress_of);
    let unreadable = summaries
        .iter()
        .filter(|summary| matches!(summary.sub_status, SubStatus::Unreadable))
        .count();
    let records: i64 = summaries
        .iter()
        .map(|summary| summary.evidence_record_count)
        .sum();
    render(&IndexTemplate::assemble(
        IndexFacts {
            depths,
            filter_label: filter.map_or("all", Queue::as_str),
            view,
            owed,
            unreadable,
            records,
            pipelines: summaries.len(),
            first_pass_yield: first_pass_yield_figure,
            factory_spend: present::format_usd(report.total.cost_usd),
        },
        rows,
    ))
}

#[cfg(test)]
impl IndexTemplate {
    /// Fixture constructor: a snapshot with no spend attributed and no
    /// first-pass-yield population, assembled through the production
    /// path so a fixture can never drift from the handler's shaping.
    fn for_test(
        depths: QueueDepths,
        filter_label: &'static str,
        owed: usize,
        rows: Vec<RunRowView>,
    ) -> Self {
        let unreadable = rows
            .iter()
            .filter(|row| row.sub_status == "unreadable")
            .count();
        Self::assemble(
            IndexFacts {
                depths,
                filter_label,
                view: "all",
                owed,
                unreadable,
                records: 0,
                pipelines: rows.len(),
                first_pass_yield: None,
                factory_spend: present::format_usd(0.0),
            },
            rows,
        )
    }
}

/// The index facts the derived bands are computed from — the handler's
/// snapshot, named so the one assembly path can be reused verbatim by
/// the fidelity fixtures (§2.5) instead of being re-stated there.
struct IndexFacts {
    depths: QueueDepths,
    filter_label: &'static str,
    view: &'static str,
    owed: usize,
    unreadable: usize,
    records: i64,
    pipelines: usize,
    first_pass_yield: Option<kpi::FirstPassYield>,
    factory_spend: String,
}

impl IndexTemplate {
    /// MAMBO-8-01: the single assembly path for the listing — the KPI
    /// band, the chain readout, the filter segments and the focal
    /// your-move card are all derived here, from the same rows the table
    /// renders, before the view filter narrows them.
    fn assemble(facts: IndexFacts, mut rows: Vec<RunRowView>) -> Self {
        let chain = floor::chain_health(facts.unreadable, facts.records, facts.pipelines);
        let kpis = index_kpis(
            facts.owed,
            facts.first_pass_yield,
            &chain,
            &facts.factory_spend,
        );
        let states: Vec<&'static str> = rows.iter().map(|row| row.state).collect();
        // D9: the section head counts the pipelines the table renders —
        // the same population the `All` segment counts — so the two
        // numbers beside each other can never disagree. A folded
        // execution generation is part of its pipeline, not a seventh.
        let pipelines = states.len();
        let queue = (facts.filter_label != "all").then_some(facts.filter_label);
        let filters = floor::filter_segments(&states, queue, facts.view);
        let your_move = YourMoveView::pick(&rows);
        if facts.view != "all" {
            rows.retain(|row| row.state == facts.view);
        }
        Self {
            depths: facts.depths,
            filter_label: facts.filter_label,
            chain,
            kpis,
            filters,
            your_move,
            factory_spend: facts.factory_spend,
            pipelines,
            rows,
        }
    }
}

/// Attributes the spend roll-up's per-request subtotals to the rendered
/// pipeline rows: a collapsed row carries its plan run's cost plus every
/// execution child's (the same presentation-level sum the run page's
/// pipeline total uses — the library deliberately produces no cross-run
/// aggregate).
/// MAMBO-8-01 D10 — attaches each row's status preview. Runs after the
/// spend roll-up so the panel can state what the pipeline has cost, and
/// reads the recorded outcome from the batched envelope map the stage
/// strip already loaded: zero additional queries, per row or otherwise.
fn attach_previews(rows: &mut [RunRowView], outcomes: &HashMap<String, LatestOutcome>) {
    for row in rows {
        let outcome = outcomes.get(&row.status_id);
        let escalation = outcome.and_then(|outcome| outcome.escalation.as_ref());
        let progress = row.progress.as_ref();
        let active = progress.and_then(active_segment).unwrap_or_default();
        row.preview = floor::row_preview(&floor::PreviewFacts {
            state: row.state,
            label: row.state_label,
            sub_status: &row.sub_status,
            escalation: escalation.map(|escalation| floor::PreviewEscalation {
                gate: &escalation.gate,
                iterations: escalation.iterations,
                defects: &escalation.defects,
                ruling: &escalation.ruling,
            }),
            outcome_status: outcome.map_or("", |outcome| outcome.status.as_str()),
            disposition_author: outcome
                .and_then(|outcome| outcome.disposition.as_ref())
                .map_or_else(
                    || escalation.map_or("", |escalation| escalation.ruling_author.as_str()),
                    |disposition| disposition.author.as_str(),
                ),
            disposed: outcome.is_some_and(|outcome| outcome.disposition.is_some()),
            stage_note: progress.map_or("", |view| view.stage_note.as_str()),
            active_stage: &active,
            stalled: progress.is_some_and(|view| view.stalled),
            quiet: progress.is_some_and(|view| view.quiet),
            silent_for: progress.map_or("", |view| view.last_signal_age.trim_end_matches(" ago")),
            // The money column's unattributed placeholder is an ASCII
            // hyphen; inside the panel the standing honesty dash is the
            // em dash, so an unattributed pipeline reads the same way
            // every other unmeasured fact does.
            cost: if row.cost == "-" { "" } else { &row.cost },
            updated: &row.last_activity_age,
            command: &row.banner.command,
            // D11: the head of the recorded rationale, carried in by the
            // same batched envelope read — the listing answers "why"
            // itself instead of sending the operator to another page.
            rationale: outcome
                .and_then(|outcome| outcome.disposition.as_ref())
                .map_or("", |disposition| disposition.rationale.as_str()),
            // MAMBO-8-03: the ruling's own stated reason, when the
            // record carries one. Shown verbatim; never derived.
            summary: outcome
                .and_then(|outcome| outcome.disposition.as_ref())
                .and_then(|disposition| disposition.summary.as_deref())
                .unwrap_or_default(),
        });
    }
}

/// The stage a run is at: the pulsing frontier when one is running,
/// otherwise the furthest segment that recorded anything. Empty when the
/// strip recorded no stage at all.
fn active_segment(view: &ProgressView) -> Option<String> {
    let segment = view
        .segments
        .iter()
        .find(|segment| segment.pulse)
        .or_else(|| {
            view.segments
                .iter()
                .rev()
                .find(|segment| segment.state != "pending")
        })?;
    Some(if segment.label.is_empty() {
        segment.name.to_owned()
    } else {
        format!("{} · {}", segment.name, segment.label)
    })
}

fn attach_costs(rows: &mut [RunRowView], report: &SpendReport) {
    let mut cost_of: HashMap<&str, f64> = HashMap::new();
    for group in &report.groups {
        for request in &group.requests {
            *cost_of.entry(request.request_id.as_str()).or_default() += request.totals.cost_usd;
        }
    }
    for row in rows {
        let mut total = cost_of
            .get(row.request_id.as_str())
            .copied()
            .unwrap_or_default();
        let mut attributed = cost_of.contains_key(row.request_id.as_str());
        for child in &row.pipeline_children {
            if let Some(cost) = cost_of.get(child.request_id.as_str()) {
                total += cost;
                attributed = true;
            }
        }
        row.cost = if attributed {
            present::format_usd(total)
        } else {
            "-".to_owned()
        };
    }
}

/// The index KPI band — exactly the mockup's four cards, in the
/// mockup's order: evidence chain, first-pass yield, operator time per
/// ticket, spend today. Two of the four are facts this read model does
/// not hold (no operator clock, no time-windowed spend and no daily
/// cap); they keep their card, their position and their copy, and state
/// an honest em dash with a one-line reason instead of a number nobody
/// measured.
fn index_kpis(
    owed: usize,
    yield_figure: Option<kpi::FirstPassYield>,
    chain: &floor::ChainHealth,
    factory_spend: &str,
) -> Vec<floor::KpiCard> {
    let (yield_value, yield_note, yield_unmeasured) = match yield_figure {
        Some(figure) if figure.first_reviews > 0 => {
            (figure.percent_text(), figure.population_note(), false)
        }
        Some(figure) => ("—".to_owned(), figure.population_note(), true),
        None => (
            "—".to_owned(),
            "no execution plane in this schema".to_owned(),
            true,
        ),
    };
    vec![
        floor::KpiCard {
            label: "Evidence chain",
            value: chain.value.to_owned(),
            unit: String::new(),
            note: chain.note.clone(),
            class: chain.class,
            dot: true,
            unmeasured: false,
            meter: None,
            track: false,
        },
        floor::KpiCard {
            label: "First-pass yield",
            value: yield_value,
            unit: if yield_unmeasured {
                String::new()
            } else {
                "%".to_owned()
            },
            note: yield_note,
            class: "",
            dot: false,
            unmeasured: yield_unmeasured,
            meter: None,
            track: false,
        },
        floor::KpiCard {
            label: "Operator time / ticket",
            value: "—".to_owned(),
            unit: String::new(),
            note: format!(
                "not measured — the read model records no operator time ({owed} pipelines owe you a move)"
            ),
            class: "",
            dot: false,
            unmeasured: true,
            meter: None,
            track: false,
        },
        floor::KpiCard {
            label: "Spend today",
            value: "—".to_owned(),
            unit: String::new(),
            note: format!(
                "no daily window or cap in the read model — factory total, all history: {factory_spend}"
            ),
            class: "",
            dot: false,
            unmeasured: true,
            meter: None,
            track: true,
        },
    ]
}

/// The focal your-move card (§2.3): the single pipeline that most needs
/// the operator, taken from the rendered rows in listing order (most
/// recently active first). `None` renders the quiet nothing-owed state.
struct YourMoveView {
    request_id: String,
    ticket_id: String,
    ticket_title: String,
    text: String,
    command: String,
}

impl YourMoveView {
    fn pick(rows: &[RunRowView]) -> Option<Self> {
        let row = rows
            .iter()
            .find(|row| row.banner.family == "waiting" && row.queue == "escalated")
            .or_else(|| rows.iter().find(|row| row.banner.family == "waiting"))?;
        Some(Self {
            request_id: row.live_id.clone(),
            ticket_id: row.ticket_id.clone(),
            ticket_title: row.ticket_title.clone(),
            text: row.banner.text.clone(),
            command: row.banner.command.clone(),
        })
    }
}

/// Stage facts (newest stored envelope) and durable operation rows for a
/// set of runs — the live-progress inputs, both SELECT-only batched reads.
struct StageInputs {
    facts: HashMap<String, Vec<StageFact>>,
    ops: HashMap<String, Vec<StageOperation>>,
    /// MAMBO-8-01 D10: the recorded outcome of the same newest envelope
    /// the stage facts come from — read by the same batched query, so a
    /// row's status preview costs no additional query.
    outcomes: HashMap<String, LatestOutcome>,
    /// Newest persisted transcript chunk per run: the earliest honest
    /// liveness signal while a phase's envelope has not landed yet.
    pulse: HashMap<String, DateTime<Utc>>,
}

async fn stage_inputs(
    store: &RunsStore,
    pool: &sqlx::PgPool,
    summaries: &[RunSummary],
) -> Result<StageInputs, RunsError> {
    let ids: Vec<String> = summaries
        .iter()
        .map(|summary| summary.request_id.clone())
        .collect();
    let envelopes = store.latest_envelope_facts(&ids).await?;
    let ops = store.stage_operations(&ids).await?;
    let pulse = transcript::transcript_pulse(pool, &ids)
        .await
        .map_err(RunsError::Database)?;
    let mut facts = HashMap::with_capacity(envelopes.len());
    let mut outcomes = HashMap::with_capacity(envelopes.len());
    for (request_id, envelope) in envelopes {
        facts.insert(request_id.clone(), envelope.stages);
        outcomes.insert(request_id, envelope.outcome);
    }
    Ok(StageInputs {
        facts,
        ops,
        outcomes,
        pulse,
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
            let pulse = inputs.pulse.get(&summary.request_id).copied();
            run_progress(summary, facts, ops, pulse, now)
                .map(|view| (summary.request_id.clone(), view))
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
    // MAMBO-8-01: the poll target honours the same row-state filter the
    // page is rendering, so the client never compares two different row
    // sets and never falls into a permanent repaint loop.
    let Some(view) = parse_view(params.view.as_deref()) else {
        return (StatusCode::BAD_REQUEST, "unknown view filter\n").into_response();
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let inputs = match stage_inputs(&state.store, &state.pool, &summaries).await {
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
    if view != "all" {
        rows.retain(|row| row.state == view);
    }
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

/// The factory-floor stylesheet, embedded at build time.
async fn app_css() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/app.css"),
    )
        .into_response()
}

/// MAMBO-8-01 interaction layer — progressive enhancement only.
async fn floor_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/floor.js"),
    )
        .into_response()
}

/// Front-door 3-level Pipeline Workbench shell. Verifies database reachability
/// through the typed `RunsStore` before serving so offline-DB requests fail
/// closed with the standard 500 page (all-or-nothing contract).
async fn workbench_page(State(state): State<DashboardState>) -> Response {
    if let Err(error) = state.store.spend().await {
        return database_error_page(&error);
    }
    Html(include_str!("../templates/workbench.html")).into_response()
}

async fn workbench_css() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/workbench.css"),
    )
        .into_response()
}

async fn workbench_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/workbench.js"),
    )
        .into_response()
}

/// Browser ES module: pure formatting helpers, embedded at build time.
async fn workbench_format_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/js/format.js"),
    )
        .into_response()
}

/// Browser ES module: safe DOM builders, embedded at build time.
async fn workbench_components_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/js/components.js"),
    )
        .into_response()
}

/// Browser ES module: read-only API client and transcript stream ownership.
async fn workbench_api_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/js/api.js"),
    )
        .into_response()
}

/// Browser ES module: application bootstrap, routing, overview, dialog.
async fn workbench_app_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/js/app.js"),
    )
        .into_response()
}

/// Browser ES module: live containers surface.
async fn workbench_containers_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/js/containers.js"),
    )
        .into_response()
}

/// Browser ES module: program DAG surface.
async fn workbench_dag_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/js/dag.js"),
    )
        .into_response()
}

/// Browser ES module: full-width Ticket Detail surface.
async fn workbench_detail_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/js/detail.js"),
    )
        .into_response()
}

/// Self-hosted font bytes (SIL Open Font License; the license texts are
/// committed beside them under `assets/fonts/`). Immutable content —
/// unlike the pages, these may be cached hard.
fn font(bytes: &'static [u8]) -> Response {
    (
        [
            (header::CONTENT_TYPE, "font/woff2"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        bytes,
    )
        .into_response()
}

async fn font_inter() -> Response {
    font(include_bytes!("../assets/fonts/inter.woff2"))
}

async fn font_jetbrains_mono() -> Response {
    font(include_bytes!("../assets/fonts/jetbrains-mono.woff2"))
}

async fn font_space_grotesk() -> Response {
    font(include_bytes!("../assets/fonts/space-grotesk.woff2"))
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
    let inputs = match stage_inputs(&state.store, &state.pool, &page_summaries).await {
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
        .with_transcripts(&transcripts, now)
        .with_shape(shape)
        .with_floor();
    // MAMBO-8-01 D3: the disposition's rationale lives in the artifact
    // store, keyed by the digest the disposition record names. One
    // SELECT-only read, and only when a disposition without inline
    // rationale text is actually on the page.
    if let Some(digest) = run.rationale_digest() {
        match state.store.artifact(&digest).await {
            Ok(Some(blob)) => run = run.with_rationale(&String::from_utf8_lossy(&blob.content)),
            // A missing artifact is an honest em dash, never a 500: the
            // decision is still recorded, only its prose is absent.
            Ok(None) => {}
            Err(error) => return database_error_page(&error),
        }
    }
    run.summary.orphan = orphan;
    // D8: the same per-ticket run identity the index row rendered, from
    // the same snapshot, so a click-through confirms which run this is.
    run.summary
        .with_identity(run_identities(&pipeline_entries(&summaries)).get(&request_id));
    render(&DetailTemplate { run })
}

/// Per-session v2 operator view.
async fn session_view(
    State(state): State<DashboardState>,
    Path(request_id): Path<String>,
) -> Response {
    if Uuid::parse_str(&request_id).is_err() {
        return not_found_page();
    }
    match session::load(&state.pool, &request_id).await {
        Ok(view) => render(&session::SessionTemplate {
            depths: QueueDepths {
                in_flight: 0,
                awaiting_ratification: 0,
                escalated: 0,
                terminal: 0,
            },
            view,
        }),
        Err(error) => database_error_page(&RunsError::Database(error)),
    }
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
    let inputs = match stage_inputs(&state.store, &state.pool, &page_summaries).await {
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
        let mut view = heartbeat::heartbeat_view(groups, now);
        // The heartbeat only sees *completed* model calls, so one long
        // in-flight call reads as "stalled" — but a fresh transcript
        // chunk proves the agent is mid-call and producing output. The
        // positive observation outranks the inferred stall.
        if view.badge_class == "warn"
            && let Some(progress) = row.progress.as_ref().filter(|progress| progress.streaming)
        {
            view.badge_class = "working";
            view.badge_label = format!("streaming — output {}", progress.streaming_age);
            view.signature.push_str(":streaming");
        }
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
    /// Program-family hierarchy/activity from the shared runs projection.
    program_phase: String,
    program_activity: String,
    program_run_key: String,
    ticket_path: String,
    risk_tier: String,
    queue: &'static str,
    queue_class: &'static str,
    sub_status: String,
    first_activity_at: String,
    first_activity_age: String,
    /// `YYYY-MM-DD HH:MM` UTC — the run header's `started` stamp.
    started_stamp: String,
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
    // ----- MAMBO-8-01 factory-floor shaping (presentation only) -----
    /// The ticket id as filed, derived from `ticket_path`.
    ticket_id: String,
    /// The humanized remainder of the ticket file stem. The read model
    /// stores no ticket title; this is the nearest truthful equivalent.
    ticket_title: String,
    /// `inflight` | `yourmove` | `merged` | `terminal` — the row state
    /// the segmented filters key off.
    state: &'static str,
    /// Allowlisted pill modifier for the row's state.
    state_class: &'static str,
    state_label: &'static str,
    /// Whether the state pill carries a dot, and whether it pulses.
    state_dot: bool,
    state_pulse: bool,
    /// The compact tier the mockup's tier column renders (`T2`).
    tier_label: String,
    /// The tilted MERGED stamp: the single rotated element in the design.
    merged: bool,
    /// Mini stage strip — the plan plane, then the newest execution
    /// generation when the pipeline dispatched one.
    plan_dots: Vec<floor::DotView>,
    exec_dots: Vec<floor::DotView>,
    /// Attributed pipeline spend; `-` until the index attaches it.
    cost: String,
    /// MAMBO-8-01 D8: which run of this ticket this row is — a 1-based
    /// ordinal over the ticket's pipelines in dispatch order. `—` when
    /// the row carries no ticket to be ordered within.
    run_ordinal: String,
    /// How many pipelines that ticket has, so the run page can echo
    /// `run 12 of 12`. `—` alongside an unknown ordinal.
    run_total: String,
    /// MAMBO-8-01 D10: the run whose recorded outcome the row's preview
    /// panel explains — the stopped newest generation when there is one,
    /// otherwise the run whose state the row reports.
    status_id: String,
    /// MAMBO-8-01 D10: the row's status preview, shown under the row by
    /// its own disclosure chevron. Built from facts the listing already
    /// holds; never a per-row query.
    preview: floor::RowPreview,
}

impl RunRowView {
    fn from_summary(summary: &RunSummary, now: DateTime<Utc>) -> Self {
        let name = floor::ticket_name(&summary.ticket_path);
        let mut row = Self {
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
            program_phase: summary
                .program_activity
                .as_ref()
                .map_or_else(String::new, |activity| activity.label.clone()),
            program_activity: summary
                .program_activity
                .as_ref()
                .map_or_else(String::new, |activity| {
                    format!("{} · {}", activity.status.replace('_', " "), activity.step)
                }),
            program_run_key: summary
                .program_activity
                .as_ref()
                .map_or_else(String::new, |activity| activity.run_key.clone()),
            ticket_path: summary.ticket_path.clone(),
            tier_label: floor::tier_label(&summary.risk_tier),
            risk_tier: summary.risk_tier.clone(),
            queue: summary.queue.as_str(),
            queue_class: present::queue_class(summary.queue.as_str()),
            sub_status: summary.sub_status.label().to_owned(),
            first_activity_at: ts(&summary.first_activity_at),
            first_activity_age: present::relative_age(now, summary.first_activity_at),
            started_stamp: present::stamp_minutes(summary.first_activity_at),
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
            ticket_id: name.id,
            ticket_title: name.title,
            state: "",
            state_class: "",
            state_label: "",
            state_dot: false,
            state_pulse: false,
            merged: false,
            plan_dots: Vec::new(),
            exec_dots: Vec::new(),
            cost: "-".to_owned(),
            run_ordinal: "—".to_owned(),
            run_total: "—".to_owned(),
            status_id: summary.request_id.clone(),
            preview: floor::row_preview(&floor::PreviewFacts {
                state: "",
                label: "",
                sub_status: summary.sub_status.label(),
                escalation: None,
                outcome_status: "",
                disposition_author: "",
                disposed: false,
                stage_note: "",
                active_stage: "",
                stalled: false,
                quiet: false,
                silent_for: "",
                cost: "",
                updated: "",
                command: "",
                rationale: "",
                summary: "",
            }),
        };
        row.refresh_state();
        row
    }

    /// MAMBO-8-01: re-derives the row's state vocabulary (pill, filter
    /// key, MERGED stamp) and its single-plane mini strip from the facts
    /// already on the row. Called whenever the banner or the progress
    /// view changes, so the three never disagree.
    fn refresh_state(&mut self) {
        let state = floor::row_state(self.queue, &self.sub_status, self.banner.family);
        self.state = state.key;
        self.state_class = state.pill_class;
        self.state_label = state.label;
        self.state_dot = state.dot;
        self.state_pulse = state.pulse;
        self.merged = state.merged;
        if let Some(progress) = self.progress.as_ref() {
            self.plan_dots = floor::dots(&progress.segments, self.merged);
        }
    }

    /// MAMBO-8-01 D9: overrides the row's state with the reconciled
    /// headline the run page's own header renders, so a row and the
    /// page it links to can never tell different stories. The filter
    /// segments and their counts key off `state`, so they follow.
    fn apply_status(&mut self, status: &floor::StatusHeadline) {
        self.state = status.key;
        self.state_class = status.pill_class;
        self.state_label = status.label;
        self.state_dot = status.dot;
        self.state_pulse = status.pulse;
        self.merged = status.merged;
        if let Some(progress) = self.progress.as_ref() {
            self.plan_dots = floor::dots(&progress.segments, self.merged);
        }
    }

    /// MAMBO-8-01 D8: stamps the row with its per-ticket run identity.
    fn with_identity(&mut self, identity: Option<&(usize, usize)>) {
        if let Some((ordinal, total)) = identity {
            self.run_ordinal = ordinal.to_string();
            self.run_total = total.to_string();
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
        self.refresh_state();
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
    let entries = pipeline_entries(summaries);
    // D8: identity is numbered over the whole snapshot, before any
    // filter narrows it, so narrowing the view never renumbers a run.
    let identities = run_identities(&entries);
    entries
        .into_iter()
        .filter(|entry| filter.is_none_or(|queue| queue == entry.status.queue))
        .map(|entry| {
            let mut row = pipeline_row(&entry, now, progress_of);
            row.with_identity(identities.get(entry.leader.request_id.as_str()));
            row
        })
        .collect()
}

/// MAMBO-8-01 D8 — per-ticket run identity, computed read-only from the
/// snapshot the listing already holds: the pipelines of one ticket are
/// numbered oldest-first by the leader run's first recorded activity
/// (the nearest truthful stand-in for dispatch order), so "run 12 of 12"
/// names the same pipeline on the index and on the run page. Keyed by
/// leader request id; a pipeline whose ticket cannot be read is absent
/// and renders an honest dash.
fn run_identities(entries: &[PipelineEntry<'_>]) -> HashMap<String, (usize, usize)> {
    let mut by_ticket: HashMap<&str, Vec<&PipelineEntry<'_>>> = HashMap::new();
    for entry in entries {
        let ticket = entry.leader.ticket_path.trim();
        if ticket.is_empty() {
            continue;
        }
        by_ticket.entry(ticket).or_default().push(entry);
    }
    let mut identities = HashMap::new();
    for (_, mut pipelines) in by_ticket {
        pipelines.sort_by(|left, right| {
            left.leader
                .first_activity_at
                .cmp(&right.leader.first_activity_at)
                .then_with(|| left.leader.request_id.cmp(&right.leader.request_id))
        });
        let total = pipelines.len();
        for (index, entry) in pipelines.into_iter().enumerate() {
            identities.insert(entry.leader.request_id.clone(), (index + 1, total));
        }
    }
    identities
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
    // MAMBO-8-01 D9: the row states what the run page states. The page
    // header reconciles the queue row against the newest generation's
    // recorded stop and against liveness; the row runs the same
    // reconciliation over the same facts rather than a second one.
    //
    // Generations are ordered by first recorded activity — the listing
    // carries no dispatch timestamps, and this is the same order the
    // run page numbers them in.
    let mut generations: Vec<&RunSummary> = entry.children.clone();
    generations.sort_by(|left, right| {
        left.first_activity_at
            .cmp(&right.first_activity_at)
            .then_with(|| left.request_id.cmp(&right.request_id))
    });
    let newest = generations.len();
    let stopped = generations
        .last()
        .copied()
        .filter(|child| !queue_active(child.queue));
    if let Some(child) = stopped {
        // The move the pipeline owes is the stopped generation's, and
        // so is the command that answers it.
        row.banner = action_banner(child, progress_of.get(&child.request_id));
    }
    let progress = progress_of.get(&entry.status.request_id);
    let status = floor::reconcile_status(&floor::StatusFacts {
        queue: display.queue.as_str(),
        sub_status: &row.sub_status,
        banner_family: row.banner.family,
        stop: stopped.map(|child| floor::StatusStop {
            queue: child.queue.as_str(),
            sub_status: child.sub_status.label(),
            generation: Some(newest),
        }),
        stalled: progress.is_some_and(|view| view.stalled),
        quiet: progress.is_some_and(|view| view.quiet),
        silent_for: progress
            .map(|view| view.last_signal_age.trim_end_matches(" ago"))
            .unwrap_or_default(),
    });
    row.apply_status(&status);
    row.live_id = entry.status.request_id.clone();
    // D10: the preview explains the run the row's state came from — the
    // stopped generation when one outranked the queue row.
    row.status_id = stopped.unwrap_or(entry.status).request_id.clone();
    row.orphan = entry.orphan;
    row.pipeline_children = entry
        .children
        .iter()
        .map(|child| LineageLink::for_request(&child.request_id))
        .collect();
    // MAMBO-8-01: a collapsed pipeline shows both planes in its mini
    // strip — the plan run's own stages, then the furthest plane's.
    if !entry.children.is_empty() {
        row.plan_dots = progress_of
            .get(&entry.leader.request_id)
            .map(|view| floor::dots(&view.segments, row.merged))
            .unwrap_or_default();
        row.exec_dots = progress_of
            .get(&entry.status.request_id)
            .map(|view| floor::dots(&view.segments, row.merged))
            .unwrap_or_default();
    }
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
    /// MAMBO-8-01: the timeline's `HH:MM` left gutter (UTC).
    clock: String,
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
    /// MAMBO-8-01: the run that recorded the event — the attempt anchor
    /// the drill-down jumps to is keyed by it.
    request_id: String,
    /// `plan`, `execution`, or `execution <short-id>` (multi-generation);
    /// empty when the timeline is not merged.
    plane: String,
    /// The mockup's compact plane tag (`PLAN` / `EXEC`); empty when the
    /// timeline is not merged.
    plane_tag: &'static str,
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
    /// MAMBO-8-01: how many attempts the envelope recorded — the
    /// timeline's drill-down deep-links to that attempt's row.
    attempts: u64,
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
                    clock: present::clock(*at),
                    age: present::relative_age(now, *at),
                    stage: Some(StageView {
                        name: name.clone(),
                        attempts: *attempts,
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
                clock: present::clock(*at),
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
                clock: present::clock(*at),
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
                    clock: present::clock(*at),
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
                record_status,
                summary,
            } => Self {
                kind: "disposition",
                at: ts(at),
                clock: present::clock(*at),
                age: present::relative_age(now, *at),
                stage: None,
                fields: vec![
                    field("record_status", record_status.clone()),
                    // MAMBO-8-03: the stated reason, verbatim; an honest
                    // dash on the records that never carried one.
                    field("summary", summary.clone().unwrap_or_else(|| "-".to_owned())),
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
                clock: present::clock(*at),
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
                    clock: present::clock(*at),
                    age: present::relative_age(now, *at),
                    stage: None,
                    fields,
                }
            }
            TimelineEvent::Resume { at, basis, pin } => Self {
                kind: "resume",
                at: ts(at),
                clock: present::clock(*at),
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
    /// MAMBO-5-12 (AC6): `/runs/<child>` redirects to
    /// `/runs/<plan>#execution-<child>`, so every inlined execution run
    /// needs its anchor on this page. Generations with recorded attempts
    /// carry theirs on their own card; this holds the anchors of the
    /// ones that recorded nothing yet, so the route contract holds for
    /// every child.
    child_anchors: Vec<String>,
    /// Every stopped run of this pipeline, in page order: the page's own
    /// run first, then each inlined execution generation that stopped.
    /// MAMBO-5-12 kept a child's stopped note on its section; the
    /// mockup's run view has no per-child section, so the pipeline's
    /// stopped notes gather in the one banner stack.
    stops: Vec<String>,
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
    /// The chain's recorded stages by stage id — the label source for
    /// transcript links whose stage wrote no `execution_operations` row
    /// (program-chain stages): name and attempts from the stage record;
    /// absence means the stage has not completed yet.
    stage_lookup: HashMap<String, (String, u64)>,
    /// MAMBO-6-07: the advisory ticket-shape recommendation submission
    /// recorded as request measures, rendered read-only. `None` (no
    /// recorded measures, or a schema without the table) renders
    /// nothing: the existing layout is unchanged.
    shape: Option<shape::ShapeAdvisoryView>,
    // ----- MAMBO-8-01 factory-floor shaping (presentation only) -----
    /// The two-plane stage flow and its server-rendered inspector
    /// panels. Empty when the workflow has no known pipeline.
    flow: Vec<floor::FlowPlane>,
    /// The stage whose panel the interaction layer opens on load — the
    /// live frontier, else the newest stage with a panel.
    inspector_key: String,
    /// The run header's meta line (the mockup's five facts).
    meta: RunMetaView,
    /// The stage-attempts section: one card per generation, newest
    /// first, superseded generations collapsed.
    gens: Vec<GenView>,
    /// The right rail's spend split and evidence readout.
    rail: RailView,
    /// MAMBO-8-01 D1: the single reconciled status headline — the one
    /// badge the run header renders, plus the one note stating whatever
    /// it had to subordinate.
    status: floor::StatusHeadline,
    /// MAMBO-8-01 D2: the open escalation's recorded gate, iteration
    /// count and defect strings. `None` when the pipeline recorded no
    /// escalation.
    escalation: Option<EscalationCardView>,
    /// MAMBO-8-01 D3: the recorded disposition — decision, author and
    /// the rationale artifact. `None` until an escalation is resolved.
    disposition: Option<DispositionCardView>,
}

/// MAMBO-8-01 D2: the escalation card — what the factory actually
/// refused to decide, in the mockup's defect grammar. Every field comes
/// from the escalation record the read model already parses out of the
/// evidence envelope; nothing here is inferred.
struct EscalationCardView {
    gate: String,
    iterations: String,
    /// The recorded defect strings, verbatim, newest escalation first.
    defects: Vec<String>,
    at: String,
    clock: String,
    age: String,
    /// `open` while the escalation owes the operator a decision,
    /// otherwise the recorded ruling.
    ruling: String,
    ruling_class: &'static str,
    resolved: bool,
    /// The run the escalation record belongs to — a dispatched
    /// generation, or the page run itself.
    request_id_short: String,
    /// The disposition command for that run, rendered only while the
    /// escalation is open. The dashboard states the command; it never
    /// executes anything.
    command: String,
}

/// MAMBO-8-01 D3: the disposition card — the decision a human recorded
/// against an escalation, its author, and the rationale artifact behind
/// it. The rationale is the stored artifact's text; `—` when the
/// artifact is absent from the store.
struct DispositionCardView {
    decision: String,
    decision_class: &'static str,
    author: String,
    at: String,
    clock: String,
    age: String,
    digest: String,
    digest_short: String,
    /// `/artifacts/<digest>` when the digest is well formed.
    href: String,
    resolves_seq: String,
    /// MAMBO-8-03 — the ruling's own one-line reason, rendered VERBATIM
    /// from the v3 record. Empty on pre-v3 dispositions, which stated
    /// no reason of their own; nothing is ever derived to fill it.
    summary: String,
    /// The first lines of the rationale; empty when nothing is stored.
    rationale: Vec<String>,
    /// `+ N more lines` when the rationale was clipped; empty otherwise.
    more: String,
}

impl EscalationCardView {
    /// Marks the escalation answered by a recorded disposition: the
    /// ruling replaces `open`, and the card stops offering a verb the
    /// operator has already used.
    fn settled_by(mut self, decision: &str, class: &'static str) -> Self {
        self.ruling = decision.to_owned();
        self.ruling_class = class;
        self.resolved = true;
        self.command = String::new();
        self
    }
}

impl DispositionCardView {
    /// The rationale preview: the first ten non-empty lines of the
    /// stored artifact, with the remainder counted rather than dropped.
    const PREVIEW_LINES: usize = 10;

    fn with_rationale(mut self, text: &str) -> Self {
        let lines: Vec<String> = text
            .lines()
            .map(|line| line.trim_end().to_owned())
            .skip_while(|line| line.is_empty())
            .collect();
        let total = lines.len();
        self.rationale = lines.into_iter().take(Self::PREVIEW_LINES).collect();
        while self.rationale.last().is_some_and(String::is_empty) {
            self.rationale.pop();
        }
        self.more = if total > Self::PREVIEW_LINES {
            format!(
                "+ {} more line(s) — open the full rationale artifact",
                total - Self::PREVIEW_LINES
            )
        } else {
            String::new()
        };
        self
    }
}

/// MAMBO-8-01: the run header's meta line — tier, the plan → execution
/// identities, when the pipeline started, when it was last updated and
/// what evidence it holds. The read model records no evidence *sequence*
/// range, so that fact renders an honest em dash and the record count it
/// does hold is stated in the rail.
struct RunMetaView {
    tier: String,
    plan: String,
    plan_full: String,
    exec: String,
    started: String,
    started_at: String,
    updated: String,
    evidence: String,
}

/// MAMBO-8-01: one generation block of the stage-attempts section.
/// Newest first; every generation older than the newest is superseded
/// and collapses into a single closed row carrying its roll-up.
struct GenView {
    /// `GEN 2 · 6DB2CA3E`, or `PLAN · 01A256DC` for the planning plane.
    tag: String,
    /// The one-line note beside the tag.
    note: String,
    superseded: bool,
    /// Anchor the timeline's drill-down jumps to.
    anchor: String,
    request_id: String,
    fingerprint: String,
    rows: Vec<AttemptView>,
    /// A superseded generation's roll-up facts (`code attempt 1` →
    /// `24m · $1.92`), rendered inside its single collapsed row.
    facts: Vec<GenFact>,
    dur: String,
    cost: String,
}

/// One `label — value` fact inside a collapsed generation.
struct GenFact {
    label: String,
    value: String,
}

/// The run view's right rail (§2.3). Every figure is the library's own
/// aggregate; the ones the read model does not produce — a reserved
/// envelope, a daily cap — render as an honest em dash with a note
/// rather than a fabricated budget.
struct RailView {
    total: String,
    plan: String,
    execution: String,
    plan_pct: u8,
    execution_pct: u8,
    /// Whether the pipeline has two planes to split.
    split: bool,
    /// A program chain spends on one chain across its phases — it has no
    /// plan/execution planes, so the rail claims no split at all.
    program: bool,
    /// Allowlisted semantic class for the evidence readout.
    chain_class: &'static str,
    chain_label: String,
    records: i64,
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
        // A program chain's events split at Gate P: everything up to and
        // including the ratification's consumption belongs to the PRD
        // phase, everything after it to the decomposition (DAG) phase.
        // The consumption instant is the dispatch of the decomposition
        // run — the chain's only consumption until Gate D.
        let program = detail.summary.workflow_type == "program";
        let gate_p_at: Option<DateTime<Utc>> = if program {
            detail
                .events
                .iter()
                .filter_map(|event| match event {
                    TimelineEvent::Consumption { at, .. } => Some(*at),
                    _ => None,
                })
                .min()
        } else {
            None
        };
        let events: Vec<TimelineEntryView> = if children.is_empty() {
            detail
                .events
                .iter()
                .rev()
                .map(|event| TimelineEntryView {
                    request_id: detail.summary.request_id.clone(),
                    // No second plane to disambiguate, so the entries
                    // are ungrouped — but the mockup's timeline always
                    // chips the plane an event happened on, and for a
                    // single-plane run that is the run's own.
                    plane: String::new(),
                    plane_tag: if detail.summary.workflow_type == "execute" {
                        "EXEC"
                    } else if program {
                        match gate_p_at {
                            Some(boundary) if event_at(event) > boundary => "DAG",
                            _ => "PRD",
                        }
                    } else {
                        "PLAN"
                    },
                    event: EventView::from_event(event, now),
                })
                .collect()
        } else {
            let mut tagged: Vec<(DateTime<Utc>, String, String, &TimelineEvent)> = detail
                .events
                .iter()
                .map(|event| {
                    (
                        event_at(event),
                        "plan".to_owned(),
                        detail.summary.request_id.clone(),
                        event,
                    )
                })
                .collect();
            for child in children {
                let label = execution_plane_label(&child.summary.request_id, generations);
                tagged.extend(child.events.iter().map(|event| {
                    (
                        event_at(event),
                        label.clone(),
                        child.summary.request_id.clone(),
                        event,
                    )
                }));
            }
            // Stable sort: same-instant entries keep plan-before-child,
            // older-generation-before-newer insertion order.
            tagged.sort_by_key(|entry| std::cmp::Reverse(entry.0));
            tagged
                .into_iter()
                .map(|(_, plane, request_id, event)| {
                    let plane_tag = if plane == "plan" { "PLAN" } else { "EXEC" };
                    TimelineEntryView {
                        request_id,
                        plane,
                        plane_tag,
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
            vec![
                PlaneStrip {
                    segments: plan_plane_segments(&canonical, facts),
                },
                PlaneStrip {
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
        // D3: a disposition recorded against the escalation settles it,
        // whether the ruling rode inside the escalation record or
        // arrived as its own disposition event. An escalation the
        // operator has already answered never asks again.
        let disposition = disposition_card(detail, children, now);
        let escalation = escalation_card(detail, children, now).map(|card| match &disposition {
            Some(ruled) => card.settled_by(&ruled.decision, ruled.decision_class),
            None => card,
        });
        Self {
            summary: RunRowView::from_summary(&detail.summary, now).with_progress(
                &detail.summary,
                progress_of.get(&detail.summary.request_id).cloned(),
            ),
            events,
            spend: SpendTotalsView::from_spend(&detail.spend),
            refresh,
            child_anchors: child_views
                .iter()
                .filter(|child| child.attempts.is_empty())
                .map(|child| format!("execution-{}", child.summary.request_id))
                .collect(),
            stops: {
                let mut stops: Vec<String> = Vec::new();
                if let Some(note) = stop_banner(detail) {
                    stops.push(note);
                }
                for child in &child_views {
                    if let Some(note) = child.stopped.clone() {
                        stops.push(format!(
                            "Execution generation {} ({}) — {note}",
                            child.generation, child.summary.request_id_short
                        ));
                    }
                }
                stops
            },
            children: child_views,
            planes,
            pipeline_spend,
            attempts: Vec::new(),
            transcripts: Vec::new(),
            stage_lookup: detail
                .events
                .iter()
                .filter_map(|event| match event {
                    TimelineEvent::Stage {
                        stage_id,
                        name,
                        attempts,
                        ..
                    } => Some((stage_id.clone(), (name.clone(), *attempts))),
                    _ => None,
                })
                .collect(),
            shape: None,
            flow: Vec::new(),
            inspector_key: String::new(),
            meta: RunMetaView {
                tier: String::new(),
                plan: String::new(),
                plan_full: String::new(),
                exec: String::new(),
                started: present::stamp_minutes(detail.summary.first_activity_at),
                started_at: ts(&detail.summary.first_activity_at),
                updated: present::relative_age(now, detail.summary.last_activity_at),
                evidence: String::new(),
            },
            gens: Vec::new(),
            rail: RailView {
                total: present::format_usd(detail.spend.cost_usd),
                plan: String::new(),
                execution: String::new(),
                plan_pct: 0,
                execution_pct: 0,
                split: false,
                program,
                chain_class: "",
                chain_label: String::new(),
                records: detail.summary.evidence_record_count,
            },
            status: floor::StatusHeadline {
                key: "",
                pill_class: "",
                label: "",
                detail: String::new(),
                dot: false,
                pulse: false,
                merged: false,
                note: String::new(),
                suppress_working: false,
                stopped: false,
            },
            // MAMBO-8-01 D2/D3: the escalation and disposition the
            // evidence envelopes already record for this pipeline — the
            // page's own records first, then its generations', newest
            // first, so a re-armed pipeline shows the escalation that
            // stopped it.
            escalation,
            disposition,
        }
        // The floor shaping is derived, never supplied: a view is never
        // half-rendered, and each later builder re-derives it from the
        // facts it attached.
        .with_floor()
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
        self.with_floor()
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
        self.with_floor()
    }

    /// SALSA-3-42: attaches the transcript links for the run and each
    /// inlined child (one batched read, AC5). Runs without transcript
    /// rows keep the existing layout unchanged.
    fn with_transcripts(
        mut self,
        links: &HashMap<String, Vec<TranscriptLink>>,
        now: DateTime<Utc>,
    ) -> Self {
        self.transcripts =
            transcript_link_views(&self.summary.request_id, links, &self.stage_lookup, now);
        for child in &mut self.children {
            // Execution children always write operation rows, so their
            // links carry their own labels; no chain lookup is needed.
            child.transcripts =
                transcript_link_views(&child.summary.request_id, links, &HashMap::new(), now);
        }
        self.with_floor()
    }

    /// MAMBO-6-07: attaches the recorded ticket-shape advisory (one
    /// capability-gated read). `None` renders nothing.
    fn with_shape(mut self, shape: Option<shape::ShapeAdvisoryView>) -> Self {
        self.shape = shape;
        self.with_floor()
    }

    /// MAMBO-8-01 (§2.3, AC3): builds the two-plane stage flow, the
    /// server-rendered inspector panel behind every operable node, and
    /// the right rail — all from facts already on this view, so the
    /// flow, the attempt rows and the timeline are three renderings of
    /// one set of facts and can never disagree. Must run last: it reads
    /// the attempts and transcripts the earlier builders attached.
    fn with_floor(mut self) -> Self {
        self.flow = self.build_flow();
        self.inspector_key = self
            .flow
            .iter()
            .flat_map(|plane| plane.stages.iter())
            .filter(|stage| stage.panel.is_some())
            .find(|stage| stage.state == "current")
            .or_else(|| {
                self.flow
                    .iter()
                    .flat_map(|plane| plane.stages.iter())
                    .rfind(|stage| stage.panel.is_some())
            })
            .map(|stage| stage.key.clone())
            .unwrap_or_default();
        self.attach_transcripts();
        self.attach_verdicts();
        self.meta = self.build_meta();
        self.gens = self.build_gens();
        self.rail = self.build_rail();
        self.status = self.build_status();
        self
    }

    /// MAMBO-8-01 D3: the rationale artifact this page still has to
    /// read — a well-formed digest on a disposition whose record
    /// carried no inline rationale text. `None` means no read.
    fn rationale_digest(&self) -> Option<String> {
        self.disposition
            .as_ref()
            .filter(|card| card.rationale.is_empty() && !card.href.is_empty())
            .map(|card| card.digest.clone())
    }

    /// Attaches the stored rationale text to the disposition card.
    fn with_rationale(mut self, text: &str) -> Self {
        self.disposition = self
            .disposition
            .take()
            .map(|card| card.with_rationale(text));
        self
    }

    /// MAMBO-8-01 D1: reconciles the queue classification, the newest
    /// generation's recorded stop and the run's liveness into the one
    /// headline the run header renders. Derived from facts already on
    /// the view, so every builder call re-derives the same answer.
    fn build_status(&self) -> floor::StatusHeadline {
        // Only the *newest* generation's stop can speak for the
        // pipeline: an older generation that stopped was superseded by
        // the re-arm that followed it.
        let newest = self
            .children
            .iter()
            .max_by_key(|child| child.generation)
            .filter(|child| child.stopped.is_some());
        let stop = newest.map(|child| floor::StatusStop {
            queue: child.summary.queue,
            sub_status: child.summary.sub_status.as_str(),
            generation: Some(child.generation),
        });
        let progress = self.summary.progress.as_ref();
        let silent_for = progress
            .map(|view| view.last_signal_age.trim_end_matches(" ago"))
            .unwrap_or_default();
        let stalled = progress.is_some_and(|view| view.stalled);
        let quiet = progress.is_some_and(|view| view.quiet);
        let mut status = floor::reconcile_status(&floor::StatusFacts {
            queue: self.summary.queue,
            sub_status: &self.summary.sub_status,
            banner_family: self.summary.banner.family,
            stop,
            stalled,
            quiet,
            silent_for,
        });
        // The pipeline's own stop sentences are more precise than the
        // headline's generic one (an unreadable record states why), so
        // they become the single supporting note — and the separate
        // banner stack that used to carry them does not render.
        if !self.stops.is_empty() {
            let mut note = self.stops.join(" ");
            let silence = floor::silence_clause(stalled, quiet, silent_for);
            if !silence.is_empty() {
                note.push_str(&format!(" Silent since: {silence}."));
            }
            status.note = note;
        }
        status
    }

    /// Folds each persisted transcript into the attempt row it belongs
    /// to — the mockup's in-row "Show transcript" affordance. A link
    /// with no matching attempt row keeps the standing transcript list.
    fn attach_transcripts(&mut self) {
        fn fold(rows: &mut [AttemptView], links: &mut Vec<TranscriptLinkView>) {
            links.retain(|link| {
                let Some(row) = rows.iter_mut().find(|row| {
                    row.stage_name == link.stage_name && Some(row.attempt) == link.attempt
                }) else {
                    return true;
                };
                row.transcript_href = format!(
                    "/runs/{}/stages/{}/transcript",
                    url_segment(&link.request_id),
                    url_segment(&link.stage_id),
                );
                false
            });
        }
        fold(&mut self.attempts, &mut self.transcripts);
        for child in &mut self.children {
            let mut links = std::mem::take(&mut child.transcripts);
            fold(&mut child.attempts, &mut links);
            child.transcripts = links;
        }
    }

    /// Appends the recorded defect count to a refusal verdict, exactly
    /// as the mockup renders it (`HOLD · 2 defects`). The count comes
    /// from the stage's own evidence; a stage whose envelope lists none
    /// keeps the bare verdict.
    fn attach_verdicts(&mut self) {
        let defects: HashMap<(String, u64), usize> = self
            .events
            .iter()
            .filter_map(|entry| entry.event.stage.as_ref())
            .filter(|stage| !stage.defects.is_empty())
            .map(|stage| ((stage.name.clone(), stage.attempts), stage.defects.len()))
            .collect();
        let apply = |rows: &mut Vec<AttemptView>| {
            for row in rows {
                let key = (
                    row.stage_name.clone(),
                    u64::try_from(row.attempt).unwrap_or_default(),
                );
                // Derived from the recorded outcome every time, never
                // appended to: the shaping re-runs whenever a builder
                // attaches new facts.
                row.verdict_label = match defects.get(&key) {
                    Some(count) => {
                        let noun = if *count == 1 { "defect" } else { "defects" };
                        format!("{} · {count} {noun}", row.outcome.to_uppercase())
                    }
                    None => row.outcome.to_uppercase(),
                };
            }
        };
        apply(&mut self.attempts);
        for child in &mut self.children {
            apply(&mut child.attempts);
        }
    }

    /// The run header's meta line (the mockup's five facts).
    fn build_meta(&self) -> RunMetaView {
        let exec = if self.children.is_empty() {
            "not dispatched".to_owned()
        } else {
            self.children
                .iter()
                .rev()
                .map(|child| present::short_request_id(&child.summary.request_id))
                .collect::<Vec<String>>()
                .join(" · ")
        };
        let (plan, plan_full) = match self.summary.parent.as_ref() {
            Some(parent) => (parent.request_id_short.clone(), parent.request_id.clone()),
            None => (
                self.summary.request_id_short.clone(),
                self.summary.request_id.clone(),
            ),
        };
        RunMetaView {
            tier: floor::tier_label(&self.summary.risk_tier),
            plan,
            plan_full,
            exec,
            started: self.summary.started_stamp.clone(),
            started_at: self.summary.first_activity_at.clone(),
            updated: self.summary.last_activity_age.clone(),
            evidence: "—".to_owned(),
        }
    }

    /// The stage-attempts section: the execution generations newest
    /// first (every one older than the newest collapsed as superseded),
    /// then the planning plane's own attempts when it recorded any.
    fn build_gens(&self) -> Vec<GenView> {
        let mut gens: Vec<GenView> = Vec::new();
        for (index, child) in self.children.iter().enumerate() {
            if child.attempts.is_empty() {
                continue;
            }
            let short = present::short_request_id(&child.summary.request_id);
            let superseded = index > 0;
            let stopped = child.stopped.clone().unwrap_or_default();
            let note = if !stopped.is_empty() {
                stopped
            } else if superseded {
                format!(
                    "superseded — {} · {}",
                    child.summary.banner.text, child.summary.sub_status
                )
            } else if child.generation > 1 {
                format!(
                    "re-armed from gen {} · {}",
                    child.generation - 1,
                    child.summary.banner.text
                )
            } else {
                child.summary.banner.text.clone()
            };
            // SALSA-3-41: the child's own liveness rides its generation
            // banner — the mockup's run view has one heartbeat line, the
            // page's, so the inlined take's attribution goes here.
            let note = match child.summary.heartbeat.as_ref() {
                Some(beat) if !beat.detail_line.is_empty() => {
                    format!("{note} · {} · {}", beat.badge_label, beat.detail_line)
                }
                Some(beat) => format!("{note} · {}", beat.badge_label),
                None => note,
            };
            gens.push(GenView {
                tag: format!("GEN {} · {short}", child.generation),
                note,
                superseded,
                anchor: format!("execution-{}", child.summary.request_id),
                request_id: child.summary.request_id.clone(),
                fingerprint: child.summary.fingerprint.clone(),
                facts: gen_facts(&child.attempts),
                dur: gen_duration(&child.attempts),
                cost: gen_cost(&child.attempts),
                rows: child.attempts.clone(),
            });
        }
        if !self.attempts.is_empty() {
            gens.push(GenView {
                tag: format!("PLAN · {}", self.summary.request_id_short),
                note: "planning plane".to_owned(),
                superseded: false,
                anchor: format!("plan-{}", self.summary.request_id),
                request_id: self.summary.request_id.clone(),
                fingerprint: self.summary.fingerprint.clone(),
                facts: gen_facts(&self.attempts),
                dur: gen_duration(&self.attempts),
                cost: gen_cost(&self.attempts),
                rows: self.attempts.clone(),
            });
        }
        gens
    }

    /// The flow's planes. The mockup's run view is a two-plane anatomy —
    /// planning plane, `→ dispatch`, execution plane — and it stays a
    /// two-plane anatomy whatever the run did: a plan that has not
    /// dispatched yet renders its execution plane from the declared
    /// stage order with every node pending and nothing claimed. A run
    /// that *is* an execution take has no planning plane of its own to
    /// show, so it renders the execution plane alone.
    fn build_flow(&self) -> Vec<floor::FlowPlane> {
        let own: Vec<SegmentView> = self
            .summary
            .progress
            .as_ref()
            .map(|progress| progress.segments.clone())
            .unwrap_or_default();
        let execution_run = self.summary.workflow_type == "execute";
        if execution_run {
            if own.is_empty() {
                return Vec::new();
            }
            return vec![self.flow_plane(
                "Execution plane",
                present::short_request_id(&self.summary.request_id),
                "",
                &own,
                true,
            )];
        }
        // A program chain runs two phases on one evidence chain: PRD
        // (intake → Gate P) and decomposition (architect → Gate D). The
        // current phase's plane carries the live segments, events, and
        // inspector panels; the other phase renders as plain chips — done
        // when ratification already happened, pending when it hasn't —
        // because the newest envelope holds no facts for it. Distinct key
        // prefixes keep the critique/revise nodes of the two phases apart.
        if self.summary.workflow_type == "program" {
            if own.is_empty() {
                return Vec::new();
            }
            let id = present::short_request_id(&self.summary.request_id);
            if progress::is_decomposition_strip(&own) {
                return vec![
                    plain_flow_plane(
                        "PRD plane",
                        "ratified at Gate P".to_owned(),
                        "",
                        "prd",
                        &progress::ratified_prd_segments(),
                    ),
                    self.flow_plane("Decomposition plane", id, "ratify", &own, false),
                ];
            }
            return vec![
                self.flow_plane("PRD plane", id, "", &own, false),
                plain_flow_plane(
                    "Decomposition plane",
                    "awaiting Gate P".to_owned(),
                    "ratify",
                    "decomp",
                    &progress::pending_decomposition_segments(),
                ),
            ];
        }
        let (plan_segments, exec_segments): (Vec<SegmentView>, Vec<SegmentView>) =
            if self.planes.is_empty() {
                let plan = if own.is_empty() && self.summary.workflow_type == "plan" {
                    progress::unrecorded_planning_segments()
                } else {
                    own
                };
                (plan, progress::undispatched_execution_segments())
            } else {
                (
                    self.planes[0].segments.clone(),
                    self.planes
                        .get(1)
                        .map(|plane| plane.segments.clone())
                        .unwrap_or_default(),
                )
            };
        if plan_segments.is_empty() {
            return Vec::new();
        }
        let newest = self.children.first();
        let execution_id = newest.map_or_else(
            || "not dispatched".to_owned(),
            |child| {
                let id = present::short_request_id(&child.summary.request_id);
                if child.generations > 1 {
                    format!("{id} · gen {} of {}", child.generation, child.generations)
                } else {
                    id
                }
            },
        );
        vec![
            self.flow_plane(
                "Planning plane",
                present::short_request_id(&self.summary.request_id),
                "",
                &plan_segments,
                false,
            ),
            self.flow_plane(
                "Execution plane",
                execution_id,
                "dispatch",
                &exec_segments,
                true,
            ),
        ]
    }

    /// One plane of the flow: its caption, its monospace identity, the
    /// connector drawn before it, and its stage nodes.
    fn flow_plane(
        &self,
        label: &'static str,
        id: String,
        bridge: &'static str,
        segments: &[SegmentView],
        execution: bool,
    ) -> floor::FlowPlane {
        let prefix = if execution { "exec" } else { "plan" };
        let attempts: &[AttemptView] = if execution && !self.children.is_empty() {
            self.children
                .first()
                .map_or(&[], |child| child.attempts.as_slice())
        } else if execution {
            &[]
        } else {
            self.attempts.as_slice()
        };
        let mut previous: Option<&'static str> = None;
        let stages = segments
            .iter()
            .map(|segment| {
                let stage = self.flow_stage(prefix, segment, attempts, execution, previous);
                previous = Some(stage.state);
                stage
            })
            .collect();
        floor::FlowPlane {
            label,
            id,
            bridge,
            stages,
        }
    }

    /// One flow node and its inspector panel.
    fn flow_stage(
        &self,
        prefix: &str,
        segment: &SegmentView,
        attempts: &[AttemptView],
        execution: bool,
        previous: Option<&'static str>,
    ) -> floor::FlowStage {
        let key = format!("{prefix}-{}", segment.name);
        let stage_event = self.stage_event(segment.name, execution);
        let latest = attempts
            .iter()
            .filter(|row| row.stage_name == segment.name)
            .max_by_key(|row| row.attempt);
        let total = attempts
            .iter()
            .filter(|row| row.stage_name == segment.name)
            .count();
        let verdict = stage_event
            .map(|view| view.verdict.clone())
            .or_else(|| latest.map(|row| row.outcome.clone()));
        let state = floor::flow_state(segment, verdict.as_deref());
        let (role, _) = present::stage_role(segment.name);
        let href = segment.link.as_ref().map_or_else(
            || format!("#stage-detail-{key}"),
            |link| {
                format!(
                    "/runs/{}/stages/{}/attempts/{}",
                    url_segment(&link.request_id),
                    url_segment(segment.name),
                    link.attempt
                )
            },
        );
        let panel = self.stage_panel(
            segment,
            stage_event,
            latest,
            total,
            &role,
            verdict.as_deref(),
        );
        floor::FlowStage {
            key,
            name: segment.name.to_owned(),
            state,
            track: floor::track_for(previous),
            sub: if segment.label.is_empty() {
                verdict.unwrap_or_default()
            } else {
                segment.label.clone()
            },
            tip: {
                let mut tip = segment.title.clone();
                if segment.pulse
                    && let Some(progress) = self.summary.progress.as_ref()
                    && !progress.elapsed_text.is_empty()
                {
                    tip.push_str(" · ");
                    tip.push_str(&progress.elapsed_text);
                }
                tip
            },
            href,
            linked: panel.is_some(),
            panel,
        }
    }

    /// The newest recorded stage event for a stage on one plane — the
    /// evidence the inspector renders.
    fn stage_event(&self, name: &str, execution: bool) -> Option<&StageView> {
        self.events
            .iter()
            .filter(|entry| {
                let is_plan = entry.plane.is_empty() || entry.plane == "plan";
                is_plan != execution
            })
            .filter_map(|entry| entry.event.stage.as_ref())
            .find(|stage| stage.name == name)
    }

    /// The inspector payload: stage identity, verdict, attempt
    /// provenance, meta facts, the recorded evidence as real markup, and
    /// the deep links out. `None` when the stage has recorded nothing —
    /// a pending node is not operable.
    fn stage_panel(
        &self,
        segment: &SegmentView,
        stage_event: Option<&StageView>,
        latest: Option<&AttemptView>,
        total: usize,
        role: &str,
        verdict: Option<&str>,
    ) -> Option<floor::StagePanel> {
        if stage_event.is_none() && latest.is_none() {
            return None;
        }
        let mut meta = Vec::new();
        let mut lines = Vec::new();
        let mut links = Vec::new();
        if let Some(row) = latest {
            meta.push(floor::PanelFact {
                name: "cost",
                value: row.cost.clone(),
            });
            meta.push(floor::PanelFact {
                name: "dispatched",
                value: row.dispatched_age.clone(),
            });
            if !row.completed_age.is_empty() {
                meta.push(floor::PanelFact {
                    name: "completed",
                    value: row.completed_age.clone(),
                });
            }
            if row.deterministic {
                lines.push(floor::PanelLine {
                    kind: "fact",
                    tag: "stage".to_owned(),
                    text: "deterministic - no agent runs for this stage".to_owned(),
                });
            }
            links.push(floor::PanelLink {
                label: "stage evidence".to_owned(),
                href: format!(
                    "/runs/{}/stages/{}/attempts/{}",
                    url_segment(&row.request_id),
                    url_segment(&row.stage_name),
                    row.attempt
                ),
            });
        }
        if let Some(view) = stage_event {
            meta.push(floor::PanelFact {
                name: "recorded",
                value: view.ended_age.clone(),
            });
            for defect in &view.defects {
                lines.push(floor::PanelLine {
                    kind: "defect",
                    tag: "defect".to_owned(),
                    text: defect.clone(),
                });
            }
            lines.push(floor::PanelLine {
                kind: "fact",
                tag: "evidence".to_owned(),
                text: view.meta.clone(),
            });
            for artifact in &view.artifacts {
                match artifact.href.as_ref() {
                    Some(href) => links.push(floor::PanelLink {
                        label: format!("artifact {}", artifact.display),
                        href: href.clone(),
                    }),
                    None => lines.push(floor::PanelLine {
                        kind: "fact",
                        tag: "artifact".to_owned(),
                        text: artifact.display.clone(),
                    }),
                }
            }
        }
        for link in self
            .transcripts
            .iter()
            .chain(
                self.children
                    .iter()
                    .flat_map(|child| child.transcripts.iter()),
            )
            .filter(|link| link.stage_name == segment.name)
        {
            links.push(floor::PanelLink {
                label: match link.attempt {
                    Some(attempt) => format!("transcript attempt {attempt}"),
                    None => "transcript".to_owned(),
                },
                href: format!(
                    "/runs/{}/stages/{}/transcript",
                    url_segment(&link.request_id),
                    url_segment(&link.stage_id)
                ),
            });
        }
        // The mockup's inspector foot also carries the disposition the
        // run owes and the superseded generation's history — both are
        // anchors on this page, so the panel never dead-ends.
        if self.summary.banner.family == "waiting"
            && matches!(floor::flow_state(segment, verdict), "current" | "refused")
        {
            links.push(floor::PanelLink {
                label: "disposition options".to_owned(),
                href: "#yourmove-run".to_owned(),
            });
        }
        let superseded = self.children.len().saturating_sub(1);
        for child in self.children.iter().take(superseded) {
            if child
                .attempts
                .iter()
                .any(|row| row.stage_name == segment.name)
            {
                links.push(floor::PanelLink {
                    label: format!("gen {} history", child.generation),
                    href: format!("#execution-{}", child.summary.request_id),
                });
            }
        }
        if lines.is_empty() {
            lines.push(floor::PanelLine {
                kind: "fact",
                tag: "evidence".to_owned(),
                text: "no stage envelope recorded for this attempt yet".to_owned(),
            });
        }
        Some(floor::StagePanel {
            title: format!("{role} - {}", segment.name),
            verdict: verdict.unwrap_or("no verdict").to_owned(),
            verdict_class: verdict.map_or("", present::verdict_class),
            attempt: match (latest, total) {
                (Some(row), count) if count > 1 => format!("attempt {} of {count}", row.attempt),
                (Some(row), _) => format!("attempt {}", row.attempt),
                (None, _) => String::new(),
            },
            meta,
            lines,
            links,
        })
    }

    /// The right rail's spend split and evidence readout.
    fn build_rail(&self) -> RailView {
        let (total, plan, execution, split) = match self.pipeline_spend.as_ref() {
            Some(pipeline) => (
                pipeline.total.cost_usd.clone(),
                pipeline.plan.cost_usd.clone(),
                pipeline.execution.cost_usd.clone(),
                true,
            ),
            None => (
                self.spend.cost_usd.clone(),
                self.spend.cost_usd.clone(),
                String::new(),
                false,
            ),
        };
        let (plan_pct, execution_pct) = self.spend_split();
        let unreadable = self.summary.sub_status == "unreadable";
        RailView {
            total,
            plan,
            execution,
            plan_pct,
            execution_pct,
            split,
            program: self.summary.workflow_type == "program",
            chain_class: if unreadable { "unreadable" } else { "" },
            chain_label: if unreadable {
                "envelope unreadable".to_owned()
            } else {
                "envelopes readable".to_owned()
            },
            records: self.summary.evidence_record_count
                + self
                    .children
                    .iter()
                    .map(|child| child.summary.evidence_record_count)
                    .sum::<i64>(),
        }
    }

    /// The plan/execution share of pipeline spend, as whole percents that
    /// always sum to 100 (presentation only).
    fn spend_split(&self) -> (u8, u8) {
        let Some(pipeline) = self.pipeline_spend.as_ref() else {
            return (100, 0);
        };
        let plan = parse_money(&pipeline.plan.cost_usd);
        let execution = parse_money(&pipeline.execution.cost_usd);
        let total = plan + execution;
        if total <= 0.0 {
            return (100, 0);
        }
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let share = ((plan / total) * 100.0).round() as u8;
        let share = share.min(100);
        (share, 100 - share)
    }
}

/// One plane of the flow with no evidence claims: plain chips carrying
/// only the segment states — the program chain's *other* phase, whose
/// facts the newest envelope no longer (or does not yet) hold. Nothing is
/// linked and no inspector opens: there is no addressable evidence behind
/// these nodes.
fn plain_flow_plane(
    label: &'static str,
    id: String,
    bridge: &'static str,
    prefix: &str,
    segments: &[SegmentView],
) -> floor::FlowPlane {
    let mut previous: Option<&'static str> = None;
    let stages = segments
        .iter()
        .map(|segment| {
            let state = floor::flow_state(segment, None);
            let stage = floor::FlowStage {
                key: format!("{prefix}-{}", segment.name),
                name: segment.name.to_owned(),
                state,
                track: floor::track_for(previous),
                sub: String::new(),
                tip: segment.title.clone(),
                href: format!("#stage-detail-{prefix}-{}", segment.name),
                linked: false,
                panel: None,
            };
            previous = Some(state);
            stage
        })
        .collect();
    floor::FlowPlane {
        label,
        id,
        bridge,
        stages,
    }
}

/// Percent-encodes one URL path segment with the template layer's own
/// `urlencode_strict` filter — the established link-escaping discipline,
/// reused verbatim for the few hrefs the view model builds in Rust.
fn url_segment(value: &str) -> String {
    askama::filters::urlencode_strict(value)
        .map_or_else(|_| value.to_owned(), |encoded| encoded.to_string())
}

/// Re-reads a rendered `cost_usd` cell back into a number for the spend
/// split bar. The cells are produced by [`cost`] (`{:.2}`), so this is
/// exact; anything unparsable contributes zero.
fn parse_money(value: &str) -> f64 {
    value.parse::<f64>().unwrap_or_default()
}

fn transcript_link_views(
    request_id: &str,
    links: &HashMap<String, Vec<TranscriptLink>>,
    stage_lookup: &HashMap<String, (String, u64)>,
    now: DateTime<Utc>,
) -> Vec<TranscriptLinkView> {
    links
        .get(request_id)
        .into_iter()
        .flatten()
        .map(|link| TranscriptLinkView::from_link(request_id, link, stage_lookup, now))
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
    /// `attempt N` when the attempt is known, empty otherwise — the
    /// template renders it verbatim between separators.
    attempt_note: String,
    /// The operation row's attempt — the key that folds a link into its
    /// attempt row. `None` without an operation row (program stages),
    /// which never have attempt rows to fold into.
    attempt: Option<i64>,
    open: bool,
    chunks: i64,
    /// UTC wall clock (`HH:MM`) of the first captured chunk — the rows
    /// render in this order, so the clock makes the order visible.
    started_clock: String,
    /// Full RFC 3339 instant of the first chunk, as the clock's tooltip.
    started_at: String,
    /// Relative age of the newest captured chunk (`output 3s ago`).
    updated_age: String,
    /// Full RFC 3339 instant of the newest chunk, as the age's tooltip.
    updated_at: String,
}

impl TranscriptLinkView {
    /// Labels one link. An operation row names the stage directly
    /// (execution stages). Without one (program-chain stages), the
    /// chain's own stage records resolve the id: a recorded stage
    /// completed with that name and attempt count; an unrecorded one is
    /// still running — never "closed", never an invented attempt 0.
    fn from_link(
        request_id: &str,
        link: &TranscriptLink,
        stage_lookup: &HashMap<String, (String, u64)>,
        now: DateTime<Utc>,
    ) -> Self {
        let (stage_name, attempt_note, open) = match &link.stage_name {
            Some(name) => (
                name.clone(),
                format!("attempt {}", link.attempt.unwrap_or_default()),
                link.open.unwrap_or_default(),
            ),
            None => match stage_lookup.get(&link.stage_id) {
                Some((name, attempts)) => (
                    name.clone(),
                    if *attempts > 0 {
                        format!("attempt {attempts}")
                    } else {
                        String::new()
                    },
                    false,
                ),
                None => ("stage".to_owned(), String::new(), true),
            },
        };
        let (role_label, role_class) = present::stage_role(&stage_name);
        Self {
            request_id: request_id.to_owned(),
            stage_id: link.stage_id.clone(),
            stage_name,
            role_label,
            role_class,
            attempt_note,
            attempt: link.attempt,
            open,
            chunks: link.chunks,
            started_clock: present::clock(link.first_captured_at),
            started_at: link
                .first_captured_at
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            updated_age: present::relative_age(now, link.last_captured_at),
            updated_at: link
                .last_captured_at
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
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
#[derive(Clone)]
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
    // ----- MAMBO-8-01 (the mockup's attempt row) -----
    /// Wall duration between dispatch and completion; `—` while open.
    dur: String,
    /// The verdict exactly as the mockup renders it: the recorded
    /// outcome upper-cased, with the defect count the stage's evidence
    /// records appended (`HOLD · 2 defects`).
    verdict_label: String,
    /// The stage's persisted transcript, when one exists. Empty renders
    /// no button.
    transcript_href: String,
    /// Raw instants and cost, kept so a collapsed generation can be
    /// rolled up without re-parsing its own rendered strings.
    dispatched: Option<DateTime<Utc>>,
    completed: Option<DateTime<Utc>>,
    cost_usd: Option<f64>,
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
            None => "",
        };
        let (role_label, role_class) = present::stage_role(&rollup.stage_name);
        let outcome_label = outcome.to_uppercase();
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
            dur: rollup.completed_at.map_or_else(
                || "—".to_owned(),
                |at| present::duration_short((at - rollup.dispatched_at).num_seconds()),
            ),
            verdict_label: outcome_label,
            transcript_href: String::new(),
            dispatched: Some(rollup.dispatched_at),
            completed: rollup.completed_at,
            cost_usd: rollup.cost_usd,
        }
    }
}

/// A collapsed generation's roll-up facts: one line per attempt,
/// `stage attempt n` → `duration · cost`.
fn gen_facts(rows: &[AttemptView]) -> Vec<GenFact> {
    rows.iter()
        .map(|row| GenFact {
            label: format!("{} attempt {}", row.stage_name, row.attempt),
            value: format!("{} · {}", row.dur, row.cost),
        })
        .collect()
}

/// A generation's wall duration: first dispatch to last completion.
/// `—` when nothing has completed.
fn gen_duration(rows: &[AttemptView]) -> String {
    let first = rows.iter().filter_map(|row| row.dispatched.as_ref()).min();
    let last = rows.iter().filter_map(|row| row.completed.as_ref()).max();
    match (first, last) {
        (Some(first), Some(last)) if last > first => {
            present::duration_short((*last - *first).num_seconds())
        }
        _ => "—".to_owned(),
    }
}

/// A generation's attributed spend — the presentation sum of its
/// attempts' own attributed costs. `—` when none is attributed.
fn gen_cost(rows: &[AttemptView]) -> String {
    let mut total = 0.0;
    let mut any = false;
    for row in rows {
        if let Some(cost) = row.cost_usd {
            total += cost;
            any = true;
        }
    }
    if any {
        present::format_usd(total)
    } else {
        "—".to_owned()
    }
}

fn queue_active(queue: Queue) -> bool {
    matches!(queue, Queue::InFlight | Queue::AwaitingRatification)
}

/// MAMBO-5-12: one plane of the unified pipeline strip — its label and
/// its display-ready segments (execution chips keep their per-stage
/// links from the child run's own progress derivation).
struct PlaneStrip {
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

/// MAMBO-8-01 D2: the newest escalation recorded anywhere in this
/// pipeline — the page run's own evidence or one of its dispatched
/// generations'. Returns `None` when no envelope recorded one.
fn escalation_card(
    detail: &RunDetail,
    children: &[RunDetail],
    now: DateTime<Utc>,
) -> Option<EscalationCardView> {
    std::iter::once(detail)
        .chain(children)
        .flat_map(|run| {
            run.events
                .iter()
                .map(move |event| (run.summary.request_id.as_str(), event))
        })
        .filter_map(|(owner, event)| match event {
            TimelineEvent::Escalation {
                at,
                gate,
                iterations,
                defects,
                disposition,
            } => Some((at, gate, iterations, defects, disposition, owner)),
            _ => None,
        })
        .max_by_key(|(at, ..)| **at)
        .map(
            |(at, gate, iterations, defects, disposition, owner)| EscalationCardView {
                gate: gate.clone(),
                iterations: iterations.to_string(),
                defects: defects.clone(),
                at: ts(at),
                clock: present::clock(*at),
                age: present::relative_age(now, *at),
                // An unanswered escalation is a refusal state and says
                // so in the one word the color discipline allows; the
                // move it owes the operator is the command below.
                ruling: disposition
                    .as_ref()
                    .map_or_else(|| "escalated".to_owned(), |ruled| ruled.ruling.clone()),
                ruling_class: disposition
                    .as_ref()
                    .map_or("escalated", |ruled| floor::decision_class(&ruled.ruling)),
                resolved: disposition.is_some(),
                request_id_short: present::short_request_id(owner),
                command: if disposition.is_some() {
                    String::new()
                } else {
                    progress::escalation_resolve_command(owner)
                },
            },
        )
}

/// MAMBO-8-01 D3: the newest disposition recorded against this
/// pipeline's escalations — the decision, who recorded it, and the
/// rationale artifact it points at. The rationale *text* is attached
/// separately (the artifact body is a second store read); an escalation
/// record that carried its ruling inline supplies it without one.
fn disposition_card(
    detail: &RunDetail,
    children: &[RunDetail],
    now: DateTime<Utc>,
) -> Option<DispositionCardView> {
    let events = || {
        std::iter::once(detail)
            .chain(children)
            .flat_map(|run| run.events.iter())
    };
    let ruled = events()
        .filter_map(|event| match event {
            TimelineEvent::Escalation {
                at,
                disposition: Some(ruled),
                ..
            } => Some((at, ruled)),
            _ => None,
        })
        .max_by_key(|(at, _)| **at)
        .map(|(_, ruled)| ruled);
    let recorded = events()
        .filter_map(|event| match event {
            TimelineEvent::Disposition {
                at,
                artifact_digest,
                author,
                resolves_evidence_seq,
                record_status,
                summary,
                ..
            } => Some((
                at,
                artifact_digest,
                author,
                resolves_evidence_seq,
                record_status,
                summary,
            )),
            _ => None,
        })
        .max_by_key(|(at, ..)| **at);
    let (at, digest, author, seq, record_status, summary) = match (recorded, ruled) {
        (Some(recorded), _) => recorded,
        // A ruling folded into the escalation record itself, with no
        // separate disposition event, is still a recorded decision.
        (None, Some(_)) => return ruled.map(|ruled| inline_disposition(ruled, detail, now)),
        (None, None) => return None,
    };
    // MAMBO-8-01 D6: the ruling is whatever the disposition-bearing
    // record says it is — its own `outcome.status`, or the ruling the
    // escalation record folded in. The run's current queue sub-status
    // is a different fact (a re-armed run reads `execution-dispatched`
    // while its disposition said `accepted`) and is never the decision;
    // a record that states no status renders an honest dash.
    let decision = match ruled {
        Some(ruled) if !ruled.ruling.is_empty() => ruled.ruling.clone(),
        _ if !record_status.is_empty() => record_status.clone(),
        _ => "—".to_owned(),
    };
    let card = DispositionCardView {
        decision_class: floor::decision_class(&decision),
        decision,
        author: author.clone(),
        at: ts(at),
        clock: present::clock(*at),
        age: present::relative_age(now, *at),
        digest: digest.clone(),
        digest_short: present::artifact_display(digest, "evidence-envelope.v1").0,
        href: present::artifact_href(digest).unwrap_or_default(),
        resolves_seq: seq.to_string(),
        // MAMBO-8-03: the reason the ruling itself states. Shown as
        // written — the document below keeps the full accounting.
        summary: summary.clone().unwrap_or_default(),
        rationale: Vec::new(),
        more: String::new(),
    };
    Some(match ruled {
        // The escalation record carried the rationale inline: no
        // artifact read is needed to answer "why".
        Some(ruled) if !ruled.text.is_empty() => card.with_rationale(&ruled.text),
        _ => card,
    })
}

/// A disposition recorded only inside its escalation record: same card,
/// no artifact digest to open.
fn inline_disposition(
    ruled: &EscalationDisposition,
    detail: &RunDetail,
    now: DateTime<Utc>,
) -> DispositionCardView {
    let at = detail.summary.last_activity_at;
    let card = DispositionCardView {
        decision_class: floor::decision_class(&ruled.ruling),
        decision: ruled.ruling.clone(),
        author: ruled.author.clone(),
        at: ts(&at),
        clock: present::clock(at),
        age: present::relative_age(now, at),
        digest: String::new(),
        digest_short: "—".to_owned(),
        href: String::new(),
        resolves_seq: "—".to_owned(),
        // A ruling folded into the escalation record predates v3 and
        // states no summary of its own.
        summary: String::new(),
        rationale: Vec::new(),
        more: String::new(),
    };
    card.with_rationale(&ruled.text)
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
                    stage_verdict_class: stage.map_or("", |s| present::verdict_class(&s.verdict)),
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
    /// The segmented filter buttons with live counts.
    filters: Vec<floor::FilterSeg>,
    /// The KPI band.
    kpis: Vec<floor::KpiCard>,
    /// Evidence-chain readability (the honest stand-in for a chain
    /// verification the read model does not record).
    chain: floor::ChainHealth,
    /// The focal your-move card; `None` renders the nothing-owed state.
    your_move: Option<YourMoveView>,
    /// All-history factory spend, labeled as such.
    factory_spend: String,
    /// How many pipelines the unfiltered snapshot holds — the mockup's
    /// section-head count.
    pipelines: usize,
    rows: Vec<RunRowView>,
}

#[derive(Template)]
#[template(path = "detail.html")]
struct DetailTemplate {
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
            program_activity: None,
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
    fn program_generation_activity_is_operator_readable_in_shared_row_view() {
        let mut run = summary("01900000-0000-7000-8000-000000000001", Queue::InFlight);
        run.workflow_type = "program".to_owned();
        run.sub_status = runs::SubStatus::Planning;
        run.program_activity = Some(runs::ProgramActivity {
            run_key: format!("{}--decomposition-retry-1", run.request_id),
            label: "decomposition rework 1".to_owned(),
            workflow: "program-decomposition".to_owned(),
            status: "in_flight".to_owned(),
            step: "decomposition-running".to_owned(),
            updated_at: run.last_activity_at,
        });

        assert_eq!(
            progress::program_phase(&run, &[]),
            progress::ProgramPhase::Decomposition,
            "active generation chooses the progress phase"
        );
        let view = RunRowView::from_summary(&run, test_now());
        assert_eq!(view.program_phase, "decomposition rework 1");
        assert_eq!(view.program_activity, "in flight · decomposition-running");
        assert_eq!(
            view.state_label, "Working",
            "working treatment is unchanged"
        );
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&row)),
            "all",
            0,
            vec![RunRowView::from_summary(&row, test_now())],
        )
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&row)),
            "all",
            0,
            vec![RunRowView::from_summary(&row, test_now())],
        )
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&row)),
            "all",
            0,
            vec![RunRowView::from_summary(&row, test_now())],
        )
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
            "/runs",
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

    /// Returns the body of the first CSS rule declaring `selector` in
    /// `workbench.css` (the selector and its braces, inclusive).
    fn css_rule<'a>(css: &'a str, selector: &str) -> &'a str {
        let needle = format!("{selector} {{");
        let start = css
            .find(&needle)
            .unwrap_or_else(|| panic!("`{needle}` is missing from workbench.css"));
        let open = start + needle.len() - 1;
        let close = css[open..]
            .find('}')
            .map(|offset| open + offset)
            .expect("CSS rule closes");
        &css[open..=close]
    }

    /// MAMBO-8163-03 (asset-routes): `/assets/workbench.js` and every
    /// `crates/dashboard/assets/js/*.js` module are served by GET-only
    /// `include_str!` routes using the dashboard's existing JavaScript
    /// MIME convention, and reject every write method.
    #[tokio::test]
    async fn every_js_asset_route_serves_embedded_module_bytes_and_rejects_writes() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut assets: Vec<(String, Vec<u8>)> = vec![(
            "/assets/workbench.js".to_owned(),
            std::fs::read(manifest_dir.join("assets/workbench.js"))
                .expect("read assets/workbench.js"),
        )];
        let modules_dir = manifest_dir.join("assets/js");
        if modules_dir.is_dir() {
            let mut modules: Vec<_> = std::fs::read_dir(&modules_dir)
                .expect("read assets/js")
                .map(|entry| entry.expect("directory entry").path())
                .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("js"))
                .collect();
            modules.sort();
            for path in modules {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .expect("module file name")
                    .to_owned();
                assets.push((
                    format!("/assets/js/{name}"),
                    std::fs::read(&path).expect("read JS module"),
                ));
            }
        }

        for (path, bytes) in assets {
            let response = offline_router()
                .oneshot(Request::get(&path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "GET {path} must be routed"
            );
            assert_eq!(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok()),
                Some("text/javascript; charset=utf-8"),
                "GET {path} must use the dashboard JavaScript MIME convention"
            );
            assert_eq!(
                response
                    .headers()
                    .get(header::X_CONTENT_TYPE_OPTIONS)
                    .and_then(|value| value.to_str().ok()),
                Some("nosniff"),
                "GET {path} must disable MIME sniffing"
            );
            assert_eq!(
                response
                    .headers()
                    .get(header::CACHE_CONTROL)
                    .and_then(|value| value.to_str().ok()),
                Some("no-store"),
                "GET {path} must not be cached"
            );
            let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
            assert_eq!(
                body.as_ref(),
                bytes.as_slice(),
                "GET {path} must serve the embedded asset verbatim"
            );

            for method in ["POST", "PUT", "PATCH", "DELETE"] {
                let response = offline_router()
                    .oneshot(
                        Request::builder()
                            .method(method)
                            .uri(&path)
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    response.status(),
                    StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path} must be rejected"
                );
            }
        }
    }

    /// MAMBO-8163-03 (workbench-module-mount): the workbench shell loads
    /// the ES-module entry and keeps the verified mounts and copy.
    #[test]
    fn workbench_template_loads_the_es_module_entry_and_preserves_mounts() {
        let html = include_str!("../templates/workbench.html");
        assert!(
            html.contains("<script type=\"module\" src=\"/assets/workbench.js\"></script>"),
            "workbench.html must load /assets/workbench.js as an ES module"
        );
        assert!(
            !html.contains("<script src=\"/assets/workbench.js\""),
            "the legacy non-module script tag must be gone"
        );
        assert!(
            html.contains("<link rel=\"stylesheet\" href=\"/assets/workbench.css\">"),
            "workbench.html must keep the Cleanroom stylesheet link"
        );
        for mount in [
            "running-now",
            "running-now-empty",
            "running-now-list",
            "paused-items",
            "paused-toggle",
            "paused-list",
            "inspector-rollup",
            "inspector-slices",
            "inspector-detail",
        ] {
            assert!(
                html.contains(&format!("id=\"{mount}\"")),
                "workbench.html must preserve the verified `{mount}` mount"
            );
        }
        for copy in [
            "No active executions right now",
            "Show paused (0)",
            "Loading pipeline hierarchy…",
        ] {
            assert!(
                html.contains(copy),
                "workbench.html must preserve the required copy `{copy}`"
            );
        }
    }

    /// MAMBO-8163-03 (cleanroom-tokens): `workbench.css` carries the
    /// verbatim Blue Note Cleanroom palette/typography and its layout
    /// seams (54px topbar, three bands, console modal, sticky detail
    /// rail, DAG nowrap).
    #[test]
    fn workbench_css_carries_the_cleanroom_tokens_and_layout_seams() {
        let css = include_str!("../assets/workbench.css");
        for token in [
            "#0C0E11", "#07080A", "#13171E", "#1A202A", "#262C36", "#F4F1EA", "#8B949E", "#10B981",
            "#F59E0B", "#E11D48",
        ] {
            assert!(
                css.contains(token),
                "workbench.css must carry the verbatim Cleanroom token {token}"
            );
        }
        for family in ["Space Grotesk", "Inter", "JetBrains Mono"] {
            assert!(
                css.contains(&format!("font-family: \"{family}\"")),
                "workbench.css must self-host {family}"
            );
        }
        assert!(
            css_rule(css, ".mono").contains("font-variant-numeric: tabular-nums"),
            "monospace IDs, spend, durations, and logs must be tabular"
        );

        let topbar = css_rule(css, ".topbar");
        assert!(topbar.contains("height: 54px"), "the topbar is 54px tall");

        let brand = css_rule(css, ".brand");
        assert!(
            brand.contains("rotate(-1.6deg)"),
            "only the MAMBO brand stamp is tilted"
        );
        assert_eq!(
            css.matches("-1.6deg").count(),
            1,
            "no data surface may share the brand stamp tilt"
        );

        let bands = css_rule(css, ".overview-bands");
        assert!(bands.contains("flex-direction: column"));
        assert!(css_rule(css, ".overview-band-needs-move").contains("var(--vermilion)"));
        assert!(css_rule(css, ".overview-band-running-now").contains("var(--amber)"));
        assert!(css_rule(css, ".primary-cta").contains("background: var(--amber)"));

        let modal = css_rule(css, ".console-modal");
        assert!(modal.contains("width: min(1480px, 96vw)"));
        assert!(modal.contains("height: 92dvh"));
        assert!(modal.contains("overscroll-behavior: contain"));
        let open_modal = css_rule(css, ".console-modal[open]");
        assert!(open_modal.contains("display: flex"));
        assert!(open_modal.contains("flex-direction: column"));

        let rail = css_rule(css, ".detail-rail");
        assert!(rail.contains("position: sticky"));
        assert!(rail.contains("overscroll-behavior: contain"));

        assert!(
            css_rule(css, ".dag-node-id").contains("white-space: nowrap"),
            "DAG member ids stay on one line"
        );
        assert!(
            css_rule(css, ".dag-node-foot").contains("white-space: nowrap"),
            "DAG node footers stay on one line"
        );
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
            Request::get("/runs?queue=bogus")
                .body(Body::empty())
                .unwrap(),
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
            "/runs",
            "/runs?queue=terminal",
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
            run: DetailView::from_detail(&detail, &[], &HashMap::new(), &[], test_now()),
        }
        .render()
        .expect("detail template renders")
    }

    /// A mid-decomposition program chain: the timeline tags events PRD
    /// before the Gate-P consumption and DAG after it, the flow card
    /// carries both phase planes (the PRD plane plain and done, the
    /// decomposition plane live), the rail claims no plan/execution
    /// split, and transcript links without operation rows resolve their
    /// labels from the chain's stage records — a recorded stage closes
    /// under its name, an unrecorded one stays live.
    #[test]
    fn program_detail_view_is_phase_aware() {
        let t = |offset: i64| Utc.timestamp_opt(1_766_992_800 + offset, 0).unwrap();
        let mut program = uuid_summary(Queue::InFlight);
        program.workflow_type = "program".to_owned();
        program.sub_status = runs::SubStatus::Planning;
        let stage = |stage_id: &str, name: &str, offset: i64| TimelineEvent::Stage {
            at: t(offset),
            stage_id: stage_id.to_owned(),
            name: name.to_owned(),
            stage_kind: "probabilistic".to_owned(),
            verdict: "report".to_owned(),
            verdict_kind: "report".to_owned(),
            attempts: 1,
            started_at: t(offset - 30),
            ended_at: t(offset),
            execution_plane: None,
            defects: Vec::new(),
            artifacts: Vec::new(),
            model_invocations: Vec::new(),
            spend: None,
            schema_version: "evidence-envelope.v2".to_owned(),
        };
        let events = vec![
            stage("sid-pm", "pm", 10),
            TimelineEvent::Consumption {
                at: t(50),
                approval_id: "appr-1".to_owned(),
                gate: "prd-ratification".to_owned(),
                approved_digest: "sha256:abc".to_owned(),
                consumer_key: "decomposition".to_owned(),
                consumed_at: t(50),
            },
            stage("sid-architect", "architect", 80),
        ];
        let facts = vec![runs::StageFact {
            name: "architect".to_owned(),
            verdict: "report".to_owned(),
            attempts: 1,
            started_at: t(50),
            ended_at: t(80),
        }];
        let progress = progress::run_progress(&program, &facts, &[], None, test_now())
            .expect("program strip exists");
        let progress_of = HashMap::from([(program.request_id.clone(), progress)]);
        let detail = RunDetail {
            summary: program.clone(),
            events,
            spend: RunSpend::zero(),
        };
        let links = HashMap::from([(
            program.request_id.clone(),
            vec![
                TranscriptLink {
                    stage_id: "sid-pm".to_owned(),
                    stage_name: None,
                    attempt: None,
                    open: None,
                    chunks: 12,
                    first_captured_at: t(12),
                    last_captured_at: t(40),
                },
                TranscriptLink {
                    stage_id: "sid-live".to_owned(),
                    stage_name: None,
                    attempt: None,
                    open: None,
                    chunks: 3,
                    first_captured_at: t(85),
                    last_captured_at: t(95),
                },
            ],
        )]);
        let view = DetailView::from_detail(&detail, &[], &progress_of, &facts, test_now())
            .with_transcripts(&links, test_now())
            .with_floor();

        // Timeline phase tags around the Gate-P consumption boundary.
        let tag_of = |needle: &str| {
            view.events
                .iter()
                .find(|entry| {
                    entry
                        .event
                        .stage
                        .as_ref()
                        .is_some_and(|stage| stage.name == needle)
                })
                .expect("stage entry present")
                .plane_tag
        };
        assert_eq!(tag_of("pm"), "PRD");
        assert_eq!(tag_of("architect"), "DAG");

        // Two phase planes: the ratified PRD plane is plain and done,
        // the decomposition plane is the live one.
        assert_eq!(view.flow.len(), 2);
        assert_eq!(view.flow[0].label, "PRD plane");
        assert!(view.flow[0].stages.iter().all(|node| !node.linked));
        assert!(view.flow[0].stages.iter().all(|node| node.state == "done"));
        assert_eq!(view.flow[1].label, "Decomposition plane");
        let architect = view.flow[1]
            .stages
            .iter()
            .find(|node| node.name == "architect")
            .expect("architect node");
        assert_eq!(architect.state, "done");

        // The rail claims no plan/execution split for a program chain.
        assert!(view.rail.program);

        // Transcript labels resolve from the chain's stage records.
        let pm_link = view
            .transcripts
            .iter()
            .find(|link| link.stage_id == "sid-pm")
            .expect("pm transcript link");
        assert_eq!(pm_link.stage_name, "pm");
        assert!(!pm_link.open, "a recorded stage reads as closed");
        let live_link = view
            .transcripts
            .iter()
            .find(|link| link.stage_id == "sid-live")
            .expect("live transcript link");
        assert_eq!(live_link.stage_name, "stage");
        assert!(live_link.open, "an unrecorded stage stays live");
        // Each transcript row states when it started and how fresh its
        // newest output is, so the list's order and recency are visible.
        assert_eq!(pm_link.started_clock, present::clock(t(12)));
        assert_eq!(
            pm_link.updated_age,
            present::relative_age(test_now(), t(40))
        );
        assert_eq!(live_link.started_clock, present::clock(t(85)));
        assert_eq!(
            live_link.updated_age,
            present::relative_age(test_now(), t(95))
        );
    }

    /// AC1 (MAMBO-8-01 re-skin): the index row carries the floor state as
    /// a `data-state` hook plus its allowlisted pill class, and the raw
    /// sub-status word stays on the row beside it.
    #[test]
    fn index_rows_render_state_pills_and_sub_status() {
        for (queue, state) in [
            (Queue::Escalated, "yourmove"),
            (Queue::InFlight, "inflight"),
            (Queue::AwaitingRatification, "yourmove"),
            (Queue::Terminal, "merged"),
        ] {
            let row = uuid_summary(queue);
            let html = IndexTemplate::for_test(
                QueueDepths::tally(std::slice::from_ref(&row)),
                "all",
                0,
                vec![RunRowView::from_summary(&row, test_now())],
            )
            .render()
            .expect("index template renders");
            assert!(
                html.contains(&format!("data-state=\"{state}\"")),
                "{} rows carry the {state} floor state",
                queue.as_str()
            );
            // MAMBO-8-01 (B5): the mockup's row is two lines, so the raw
            // sub-status word rides the state pill's title instead of a
            // third line of prose.
            assert!(html.contains("title=\"completed"));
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
            let html = IndexTemplate::for_test(
                QueueDepths::tally(std::slice::from_ref(&row)),
                "all",
                0,
                vec![RunRowView::from_summary(&row, test_now())],
            )
            .render()
            .expect("index template renders");
            assert!(
                html.contains(&format!("title=\"{label}")),
                "sub-status word renders {label}"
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&row)),
            "all",
            0,
            vec![RunRowView::from_summary(&row, test_now())],
        )
        .render()
        .expect("index template renders");
        assert!(html.contains("href=\"/runs/0193c9e4-7f3a-7000-8000-0123456789ab\""));
        // MAMBO-8-01 (B5): the mockup's row names the pipeline by its
        // ticket id; the full request id stays in `title`.
        // D8: the row names the ticket, which run of it this is and the
        // plan run's short id; the full request id stays in `title`.
        assert!(html.contains(
            "title=\"0193c9e4-7f3a-7000-8000-0123456789ab\">SALSA-3-19 · run — · 0193c9e4</span>"
        ));
        assert!(
            html.contains("title=\"docs/tickets/phase-3/SALSA-3-19-dashboard.md\">"),
            "the full ticket path stays on the row title"
        );
    }

    /// AC3: activity cells show relative ages with the exact RFC 3339
    /// instant preserved in `title`.
    #[test]
    fn index_rows_show_relative_ages_with_iso_titles() {
        let row = uuid_summary(Queue::InFlight);
        let html = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&row)),
            "all",
            0,
            vec![RunRowView::from_summary(&row, test_now())],
        )
        .render()
        .expect("index template renders");
        // MAMBO-8-01 (B5): the mockup's row carries one AGE cell — the
        // pipeline's age. The last-activity instant stays on the run
        // header's `updated` fact.
        assert!(html.contains("title=\"2025-12-29T07:20:00Z\">3m ago<"));
        let detail = render_detail(Vec::new());
        assert!(detail.contains("title=\"2025-12-29T07:21:40Z\">1m ago<"));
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
        assert!(html.contains("<div class=\"tl\">"));
        assert!(html.contains("data-kind=\"stage\""));
        // MAMBO-8-01 (A4): the mockup's entry is an HH:MM gutter, a
        // plane chip, and the bold event phrase; the verdict and its
        // defects live in the drill-down the phrase opens.
        assert!(html.contains("architect <b>pass</b>"));
        assert!(html.contains("<div class=\"ev-detail\">"));
        assert!(html.contains("defect <b>critique: unpinned dependency left-pad</b>"));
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
        assert!(html.contains("data-kind=\"resume\""));
        assert!(html.contains("<b>resume</b>"));
        assert!(html.contains(&basis));
        assert!(html.contains("https://example.invalid/repo.git@1111"));

        let html = render_detail(vec![TimelineEvent::Resume {
            at: Utc.timestamp_opt(1_766_992_810, 0).unwrap(),
            basis,
            pin: None,
        }]);
        assert!(html.contains("data-kind=\"resume\""));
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
                record_status: "accepted".to_owned(),
                summary: Some("the plan matches the ticket and the chain verifies".to_owned()),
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
            "data-kind=\"stage\"",
            "data-kind=\"approval\"",
            "data-kind=\"consumption\"",
            "data-kind=\"escalation\"",
            "data-kind=\"disposition\"",
            "data-kind=\"unreadable-record\"",
            "data-kind=\"unattributed-stage-spend\"",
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

    /// MAMBO-8-01 AC6 (and the standing AC6/AC7 structural guard): every
    /// page is served entirely by this binary — the stylesheet, the
    /// fonts, the interaction layer and the polling client are all
    /// same-origin absolute paths, and no rendered byte names an
    /// external origin.
    #[test]
    fn rendered_pages_reference_no_external_origin() {
        let row = uuid_summary(Queue::InFlight);
        let index = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&row)),
            "all",
            0,
            vec![RunRowView::from_summary(&row, test_now())],
        )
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
            assert!(
                html.contains("<link rel=\"stylesheet\" href=\"/assets/app.css\">"),
                "{page} links the dashboard-served stylesheet"
            );
            // MAMBO-8-01 AC6: zero external origins. No scheme, no
            // protocol-relative URL, no @import anywhere in the page.
            for needle in [
                "http://",
                "https://",
                "//fonts.",
                "src=\"//",
                "href=\"//",
                "url(http",
                "@import",
            ] {
                assert!(
                    !html.contains(needle),
                    "{page} must not reference {needle} — every byte is served by this binary"
                );
            }
        }
        // MAMBO-5-04 / MAMBO-8-01: index and detail carry the theme
        // bootstrap, the interaction layer and the polling client — all
        // same-origin absolute paths, never an external URL. Spend keeps
        // the bootstrap and the interaction layer only.
        for (page, html) in [("index", &index), ("detail", &detail)] {
            assert_eq!(
                html.matches("<script").count(),
                3,
                "{page} has exactly three scripts: bootstrap, floor, live"
            );
            assert!(
                html.contains("<script src=\"/assets/live.js\" defer></script>"),
                "{page} loads only the dashboard-served client"
            );
            assert!(
                html.contains("<script src=\"/assets/floor.js\" defer></script>"),
                "{page} loads the dashboard-served interaction layer"
            );
        }
        assert_eq!(
            spend.matches("<script").count(),
            2,
            "spend carries the bootstrap and the interaction layer only"
        );
        assert!(!spend.contains("live.js"), "spend does not poll");
    }

    /// AC7: every page keeps its frozen empty-state message.
    #[test]
    fn empty_states_are_rendered_on_every_page() {
        let index = IndexTemplate::for_test(QueueDepths::tally(&[]), "all", 0, Vec::new())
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
            "<a class=\"mono\" href=\"/artifacts/{full}\" title=\"{full}\">sha256:aaaaaaaaaaaa</a>"
        )));
        let v0 = render_detail(vec![stage_event(
            "evidence-envelope.v0",
            Vec::new(),
            vec![full.clone()],
        )]);
        assert!(v0.contains(&format!(
            "<a class=\"mono\" href=\"/artifacts/{full}\" title=\"{full}\">{full}</a>"
        )));
        let free = render_detail(vec![stage_event(
            "evidence-envelope.v0",
            Vec::new(),
            vec!["plan converged after 2 iterations".to_owned()],
        )]);
        assert!(!free.contains("/artifacts/plan"));
        assert!(free.contains(
            "<b class=\"mono\" title=\"plan converged after 2 iterations\">plan converged after 2 iterations</b>"
        ));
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
        let active = IndexTemplate::for_test(
            QueueDepths::tally(&[summary("a", Queue::InFlight)]),
            "all",
            0,
            Vec::new(),
        )
        .render()
        .expect("index renders");
        assert!(active.contains(META));
        let stopped = IndexTemplate::for_test(
            QueueDepths::tally(&[
                summary("a", Queue::Terminal),
                summary("b", Queue::Escalated),
            ]),
            "all",
            0,
            Vec::new(),
        )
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
        let index = IndexTemplate::for_test(
            QueueDepths::tally(&[summary("a", Queue::InFlight)]),
            "all",
            0,
            Vec::new(),
        )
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
            run_progress(&row, &facts, &[], None, test_now()).expect("plan strip"),
        );
        let listing = vec![row];
        let html = IndexTemplate::for_test(
            QueueDepths::tally(&listing),
            "all",
            0,
            lineage_rows(&listing, None, test_now(), &progress_of),
        )
        .render()
        .expect("index renders");
        assert!(html.contains("data-request-id=\"0193c9e4-7f3a-7000-8000-0123456789ab\""));
        assert!(html.contains("data-fingerprint=\""));
        assert!(
            html.contains("seg-dot done\""),
            "architect renders a settled dot"
        );
        assert!(
            html.contains("seg-dot refused\""),
            "the held frontier is a refusal dot"
        );
        assert!(
            html.contains("attempt 1 of 5"),
            "attempt counter against budget 5 stays in the dot tooltip"
        );
        assert!(html.contains("1 hold"), "hold count is visible");
        assert!(
            html.contains("seg-dot pending\""),
            "untouched stages are pending"
        );
        // MAMBO-8-01 (B5): the mockup's row is two lines, so the stage
        // note rides the state pill's title instead of a prose line.
        assert!(html.contains("in critique for 1m"), "honest stage note");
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
            run_progress(&row, &facts, &[], None, test_now()).expect("plan strip"),
        );
        let detail = RunDetail {
            summary: row,
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let html = DetailTemplate {
            run: DetailView::from_detail(&detail, &[], &progress_of, &[], test_now()),
        }
        .render()
        .expect("detail renders");
        // MAMBO-8-01 (C1/C4): the mockup's run view states elapsed time
        // as the live stage's sublabel under its flow node and as the
        // header's started/updated facts — never as a bar implying a
        // completion fraction.
        assert!(html.contains("elapsed 1m of 75m stage ceiling"), "{html}");
        assert!(html.contains("started <b"));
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
                run_progress(&row, &[], &[], None, now).expect("plan strip"),
            );
            let listing = vec![row.clone()];
            IndexTemplate::for_test(
                QueueDepths::tally(&listing),
                "all",
                0,
                lineage_rows(&listing, None, now, &progress_of),
            )
            .render()
            .expect("index renders")
        };
        // 1_766_992_900 is the fixture's last activity.
        let fresh = render_at(Utc.timestamp_opt(1_766_993_000, 0).unwrap());
        assert!(!fresh.contains("badge badge-quiet"));
        assert!(!fresh.contains("badge badge-stalled"));
        // MAMBO-8-01 (B5): the mockup's row is two lines, so the
        // liveness wording rides the state pill's title. Exact wording,
        // same thresholds, same mutual exclusion.
        let quiet = render_at(Utc.timestamp_opt(1_766_992_900 + 661, 0).unwrap());
        assert!(quiet.contains("quiet — last signal 11m ago"));
        assert!(!quiet.contains("stalled — exceeds stage timeout"));
        let stalled = render_at(Utc.timestamp_opt(1_766_992_900 + 4561, 0).unwrap());
        assert!(stalled.contains("stalled — exceeds stage timeout"));
        assert!(!stalled.contains("quiet — last signal"));
    }

    // -- 2026-12-06 amendment (gap #94): action banners (AC7). --

    /// Exactly one action banner per run, of the correct family, for
    /// every queue/sub-status combination the AC2 fixtures exercise; the
    /// ratification and escalation banners carry the run's real request
    /// id in the concrete next command.
    ///
    /// MAMBO-8-01 (B5): the mockup's index row carries no status prose,
    /// so the banner's home is the focal your-move card and the run
    /// view — the two surfaces the mockup gives it.
    #[test]
    fn run_views_render_exactly_one_action_banner_of_the_correct_family() {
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
                format!("<code>mambo execute {id}</code>"),
            ),
            (
                Queue::Escalated,
                runs::SubStatus::EscalationGate("review".to_owned()),
                "action-waiting",
                format!(
                    "<code>mambo escalation resolve {id} --decision \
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
            let html = render_detail_for(queue, sub_status.clone(), Vec::new());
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(&listing),
            "all",
            0,
            lineage_rows(&listing, None, test_now(), &HashMap::new()),
        )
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
            run_progress(&working, &facts, &[], None, test_now()).expect("plan strip"),
        );
        // MAMBO-8-01 (B5): the mockup's index row is two lines, so a
        // working pipeline's banner prose lives on its run view — the
        // index row carries the state pill and the progress bar only.
        let detail = RunDetail {
            summary: working,
            events: Vec::new(),
            spend: RunSpend::zero(),
        };
        let html = DetailTemplate {
            run: DetailView::from_detail(&detail, &[], &progress_of, &[], test_now()),
        }
        .render()
        .expect("detail renders");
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(&listing),
            "all",
            owed,
            lineage_rows(&listing, None, test_now(), &progress_of),
        )
        .render()
        .expect("index renders");
        // MAMBO-8-01 (B4/B6): the mockup's nav carries no queue pills —
        // the segmented filter counts the states, so the owed tally is
        // the "Your move" segment's count.
        assert!(
            html.contains("Your move<span class=\"n\">2</span>"),
            "the filter counts the waiting rows: {html}"
        );
        assert_eq!(
            html.matches("data-state=\"yourmove\"").count(),
            2,
            "one your-move row state per waiting row: {html}"
        );
        // The marker sits in the waiting rows only.
        for (id, marked) in [
            ("0193c9e4-7f3a-7000-8000-00000000aaa1", true),
            ("0193c9e4-7f3a-7000-8000-00000000aaa2", true),
            ("0193c9e4-7f3a-7000-8000-00000000aaa3", false),
            ("0193c9e4-7f3a-7000-8000-00000000aaa4", false),
        ] {
            let start = html
                .find(&format!("data-request-id=\"{id}\""))
                .expect("row present");
            let end = html[start..]
                .find("<div class=\"row\"")
                .map_or(html.len(), |offset| start + offset);
            assert_eq!(
                html[start..end].contains("data-state=\"yourmove\""),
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
            run_progress(&escalated, &[], &ops, None, test_now()).expect("exec strip"),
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(&listing),
            "all",
            0,
            lineage_rows(&listing, None, test_now(), &HashMap::new()),
        )
        .render()
        .expect("index renders");
        assert!(
            !html.contains(&format!("data-request-id=\"{EXEC_ID}\"")),
            "the execution run is not its own row"
        );
        // MAMBO-8-01 (B5): the mockup's row is the pipeline, two lines,
        // no child link list — `/runs/<child>` still resolves and
        // redirects to this pipeline's page (AC7), and the run view
        // carries every generation.
        assert!(!html.contains("orphan execution"));

        // Orphan: the parent id is on record but absent from the universe.
        let mut orphan = summary(EXEC_ID, Queue::InFlight);
        orphan.parent_request_id = Some(PLAN_ID.to_owned());
        let listing = [orphan];
        let html = IndexTemplate::for_test(
            QueueDepths::tally(&listing),
            "all",
            0,
            lineage_rows(&listing, None, test_now(), &HashMap::new()),
        )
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
        assert!(
            html.contains(&format!("id=\"execution-{EXEC_ID}\"")),
            "the execution generation keeps its anchor on the one page"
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
            view.events.iter().all(|entry| !entry.plane_tag.is_empty()),
            "merged entries carry a plane badge class"
        );

        // A run with no children keeps its unlabeled timeline.
        let solo = DetailView::from_detail(&plan, &[], &HashMap::new(), &[], test_now());
        assert!(solo.events.iter().all(|entry| entry.plane.is_empty()));
        assert!(
            solo.events.iter().all(|entry| entry.plane_tag == "PLAN"),
            "a single-plane run still chips the plane its events happened on"
        );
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
        let html = DetailTemplate { run: view }
            .render()
            .expect("detail template renders");
        // MAMBO-8-01 (C2): generations are the mockup's gen blocks, in
        // page order newest-first; each keeps the anchor the
        // `/runs/<child>` redirect targets.
        let newest = html
            .find(&format!("id=\"execution-{EXEC2_ID}\""))
            .expect("newest generation anchor");
        let oldest = html
            .find(&format!("id=\"execution-{EXEC_ID}\""))
            .expect("oldest generation anchor");
        assert!(newest < oldest, "the newest generation leads the page");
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
        let html = IndexTemplate::for_test(QueueDepths::tally(&[flight, term]), "all", 0, rows)
            .render()
            .expect("index template renders");
        assert!(html.contains("active 12s ago"), "badge with relative age");
        assert!(html.contains("2 calls · $1.75"), "call count and spend");
        assert_eq!(
            html.matches("active 12s ago").count(),
            1,
            "only the in-flight row reports a heartbeat"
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
        assert_eq!(
            view.badge_class, "",
            "a starting run is neutral, not a state"
        );
        let html = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&flight)),
            "all",
            0,
            rows,
        )
        .render()
        .expect("index template renders");
        assert!(
            html.contains("· starting"),
            "the starting state rides the row's state pill title"
        );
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
        let html = IndexTemplate::for_test(
            QueueDepths::tally(std::slice::from_ref(&flight)),
            "all",
            0,
            rows,
        )
        .render()
        .expect("index template renders");
        // MAMBO-8-01 (B5): one state pill per row — the liveness state
        // rides its title, and the run view keeps the heartbeat line.
        assert!(html.contains("· stalled 17m ago"));
    }

    /// A heartbeat that only counts *completed* model calls reads one
    /// long in-flight call as a stall — but a fresh transcript chunk is
    /// positive proof the agent is producing output, and that observation
    /// outranks the inference.
    #[test]
    fn streaming_transcripts_outrank_a_stalled_heartbeat() {
        let now = test_now();
        let mut flight = summary("flight", Queue::InFlight);
        flight.workflow_type = "plan".to_owned();
        let progress = progress::run_progress(
            &flight,
            &[],
            &[],
            Some(now - chrono::Duration::seconds(3)),
            now,
        )
        .expect("plan strip");
        assert!(progress.streaming);
        let mut rows =
            vec![RunRowView::from_summary(&flight, now).with_progress(&flight, Some(progress))];
        let heartbeats = HashMap::from([(
            "flight".to_owned(),
            vec![test_beat(
                "stage-open",
                3,
                0.38,
                now - chrono::Duration::seconds(840),
            )],
        )]);
        attach_heartbeats(&mut rows, &heartbeats, now);
        let beat = rows[0].heartbeat.as_ref().expect("heartbeat attached");
        assert_eq!(beat.badge_class, "working");
        assert_eq!(beat.badge_label, "streaming — output 3s ago");
        assert!(beat.signature.ends_with(":streaming"));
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
        assert!(html.contains("<span class=\"micro\">Stage attempts</span>"));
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
        // MAMBO-8-01 (C2): the mockup's verdict pill is upper-case.
        assert!(html.contains("pill pass\">PASS"));
        assert!(
            html.contains("pill \">IN PROGRESS"),
            "an open attempt reads as in progress"
        );
        assert!(
            html.contains("cost <b>$12.50</b>"),
            "attributed cost per attempt"
        );
        assert!(
            html.contains("cost <b>-</b>"),
            "no attribution renders as -"
        );
        assert!(html.contains("dispatched <b title="));
        assert!(html.contains("completed <b title="));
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
        // MAMBO-8-01 (C2): the mockup's run view carries one heartbeat
        // line — the page's — so an inlined child's liveness rides the
        // generation banner that introduces its attempts.
        assert!(html.contains("model test-model · 1 call · $0.05"));
        assert!(html.contains("active 5s ago"));
        assert!(html.contains("<details class=\"attempt\""));
        assert!(html.contains(&format!("/runs/{EXEC_ID}/stages/code/attempts/1")));
        assert_eq!(
            html.matches("class=\"heartbeat\"").count(),
            0,
            "the terminal plan run has no heartbeat of its own"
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
                program_activity: None,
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
            run_progress(&summary, &[], &ops, None, test_now()).expect("execution strip")
        };
        let progress = segments("review");
        let fix_history = vec![test_rollup(
            "fix",
            1,
            Some("pass"),
            test_now() - chrono::Duration::seconds(500),
            Some(test_now() - chrono::Duration::seconds(400)),
            Some(0.75),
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
            "next: on go → test gate; on hold → fix (attempt 2, $1.25 remaining)"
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
        let html = DetailTemplate { run: view }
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
        assert!(html.contains("pill hold\">hold"));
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
        assert!(html.contains("pill hold\">HOLD"), "findings verdict");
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

    // ---------------------------------------------------------------
    // MAMBO-8-01 §2.5 — the fidelity harness.
    //
    // Every test here renders a golden fixture through the production
    // templates, asserts the signed-off mockup's component inventory is
    // present, and writes the page to `tests/fixtures-rendered/` as the
    // operator's AC8 side-by-side review artifact. The committed pages
    // are therefore always exactly what the binary serves.
    // ---------------------------------------------------------------
    mod fixtures {
        use super::*;
        use std::io::Write as _;

        const INFLIGHT: &str = "0193c9e4-7f3a-7000-8000-00000000f101";
        const ESCALATED: &str = "0193c9e4-7f3a-7000-8000-00000000f102";
        const AWAITING: &str = "0193c9e4-7f3a-7000-8000-00000000f103";
        const MERGED: &str = "0193c9e4-7f3a-7000-8000-00000000f104";
        const STOPPED: &str = "0193c9e4-7f3a-7000-8000-00000000f105";
        /// A dispatched execution generation: a distinct identity, so
        /// the run header's `plan → exec` pair reads as two runs.
        const EXEC_GEN: &str = "7aec6044-5b21-7000-8000-00000000f106";
        /// D8: a second pipeline of the *same* ticket as `INFLIGHT`, so
        /// the listing carries two rows a bare ticket id could not tell
        /// apart.
        const RERUN: &str = "01a256dc-9c11-7000-8000-00000000f107";
        /// D9: that pipeline's newest execution generation, stopped at a
        /// gate while its plan row still reads in flight.
        const RERUN_GEN: &str = "5f21b8ae-3d42-7000-8000-00000000f108";

        /// Publishes a rendered page under `tests/fixtures-rendered/`.
        /// The write is atomic (temp file + rename) so the lint suite,
        /// which runs as a separate binary against the same directory,
        /// can never observe a half-written page.
        fn write_fixture(name: &str, html: &str) {
            let dir =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures-rendered");
            std::fs::create_dir_all(&dir).expect("fixture directory");
            let temp = dir.join(format!(".{name}.tmp"));
            let mut file = std::fs::File::create(&temp).expect("fixture file");
            file.write_all(html.as_bytes()).expect("fixture body");
            drop(file);
            std::fs::rename(&temp, dir.join(name)).expect("fixture published");
        }

        fn row(
            id: &str,
            queue: Queue,
            sub_status: runs::SubStatus,
            ticket: &str,
            workflow: &str,
        ) -> RunSummary {
            let mut row = summary(id, queue);
            row.sub_status = sub_status;
            row.ticket_path = ticket.to_owned();
            row.workflow_type = workflow.to_owned();
            row
        }

        fn fact(name: &str, verdict: &str, attempts: u64, start: i64, end: i64) -> runs::StageFact {
            runs::StageFact {
                name: name.to_owned(),
                verdict: verdict.to_owned(),
                attempts,
                started_at: Utc.timestamp_opt(start, 0).unwrap(),
                ended_at: Utc.timestamp_opt(end, 0).unwrap(),
            }
        }

        /// The listing every index fixture renders: one row per floor
        /// state (§2.3) — in flight, escalated, awaiting the operator,
        /// merged, and stopped.
        fn listing() -> Vec<RunSummary> {
            vec![
                row(
                    INFLIGHT,
                    Queue::InFlight,
                    runs::SubStatus::Planning,
                    "docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md",
                    "plan",
                ),
                row(
                    ESCALATED,
                    Queue::Escalated,
                    runs::SubStatus::EscalationGate("review".to_owned()),
                    "docs/tickets/phase-8/MAMBO-8-02-evidence-chain-audit.md",
                    "plan",
                ),
                row(
                    AWAITING,
                    Queue::AwaitingRatification,
                    runs::SubStatus::Converged,
                    "docs/tickets/phase-8/MAMBO-8-03-spend-envelope.md",
                    "plan",
                ),
                row(
                    MERGED,
                    Queue::Terminal,
                    runs::SubStatus::Completed,
                    "docs/tickets/phase-7/MAMBO-7-11-transcript-window.md",
                    "feature",
                ),
                row(
                    STOPPED,
                    Queue::Terminal,
                    runs::SubStatus::Abandoned,
                    "docs/tickets/phase-7/MAMBO-7-12-heartbeat-probe.md",
                    "feature",
                ),
                // D8: the same ticket, run again — a later pipeline that
                // must be distinguishable from the first.
                {
                    let mut rerun = row(
                        RERUN,
                        Queue::InFlight,
                        runs::SubStatus::ExecutionDispatched,
                        "docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md",
                        "plan",
                    );
                    rerun.first_activity_at =
                        Utc.timestamp_opt(1_766_992_700, 0).unwrap() + chrono::Duration::hours(1);
                    rerun
                },
                // D9: its newest generation stopped at a gate. The queue
                // still records the plan run as in flight; the row must
                // say what the run page says.
                {
                    let mut generation = row(
                        RERUN_GEN,
                        Queue::Escalated,
                        runs::SubStatus::EscalationGate("fix".to_owned()),
                        "docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md",
                        "execute",
                    );
                    generation.parent_request_id = Some(RERUN.to_owned());
                    generation.first_activity_at =
                        Utc.timestamp_opt(1_766_992_800, 0).unwrap() + chrono::Duration::hours(1);
                    generation
                },
            ]
        }

        /// MAMBO-8-01 D10 — the newest stored envelope's recorded
        /// outcome for the fixture runs that have one: an escalation
        /// with verbatim defects (one of them long enough to clip, and
        /// a third withheld behind the counter), and a rejection with
        /// its author. Runs absent from the map have recorded no
        /// outcome and preview their live progress instead.
        fn fixture_outcomes() -> HashMap<String, runs::LatestOutcome> {
            HashMap::from([
                (
                    ESCALATED.to_owned(),
                    runs::LatestOutcome {
                        status: "escalated".to_owned(),
                        escalation: Some(runs::EscalationFacts {
                            gate: "review".to_owned(),
                            iterations: 2,
                            defects: vec![
                                "evidence-chain (Critique): the audit walks seq 118..147 but \
                                 record 141 names a predecessor hash no stored record carries, \
                                 so the chain cannot be verified end to end from this run alone"
                                    .to_owned(),
                                "scope (Critique): the ticket asks for an audit, the plan adds a \
                                 repair path"
                                    .to_owned(),
                                "budget (Critique): no envelope is stated for the repair path"
                                    .to_owned(),
                            ],
                            ruling: String::new(),
                            ruling_author: String::new(),
                        }),
                        disposition: None,
                    },
                ),
                (
                    RERUN_GEN.to_owned(),
                    runs::LatestOutcome {
                        status: "escalated".to_owned(),
                        escalation: Some(runs::EscalationFacts {
                            gate: "fix".to_owned(),
                            iterations: 1,
                            defects: vec![
                                "stage-failure (Tooling): provision failed: toolchain image is \
                                 not available in the execution sandbox"
                                    .to_owned(),
                                // D11: a defect the recorder left hanging
                                // at its colon — the panel must not read
                                // as a rendering fault.
                                "stage-failure (Tooling): agent exited with 137:".to_owned(),
                            ],
                            ruling: String::new(),
                            ruling_author: String::new(),
                        }),
                        disposition: None,
                    },
                ),
                (
                    STOPPED.to_owned(),
                    runs::LatestOutcome {
                        status: "rejected".to_owned(),
                        escalation: None,
                        disposition: Some(runs::DispositionFacts {
                            author: "mario".to_owned(),
                            artifact_digest: format!("sha256:{}", "b2".repeat(32)),
                            resolves_evidence_seq: 206,
                            // MAMBO-8-03: a PRE-v3 disposition — it
                            // states no reason of its own, so the
                            // document excerpt below is still the only
                            // answer the floor can quote.
                            summary: None,
                            // D11: the stored rationale document, as the
                            // listing's one query brings it back — the
                            // operator reads the ruling's reason without
                            // leaving the floor.
                            // D12/D13: the document as the factory
                            // writes one — hard-wrapped bullets, inline
                            // emphasis, a worktree line full of
                            // identifiers, an H1 and a verdict sentence
                            // that each carry a recorded id in one
                            // clause, and the ruling echoed as a field.
                            rationale: "# Disposition: REJECT — request \
                                 01a255ff-6a34-7625-9317-16137f33acea (MAMBO-8-01 round 3, \
                                 planning take 2)\n\n\
                                 - Worktree: /Users/mario/Work/sf-wt/mambo-8-01 (request\n  \
                                 01a255ff-6a34-7625-9317-16137f33acea, base 858bbf9)\n\
                                 - **Escalation:** review-hold-exhaustion under the extended\n  \
                                 budget\n\
                                 - Approver: operator/mario-guerra\n\
                                 - Resolves evidence seq: 206\n\n\
                                 ## Verdict\n\n\
                                 Reject this run; the plan repairs the evidence chain (base\n\
                                 858bbf9) instead of auditing it.\n\n\
                                 - Decision: reject\n"
                                .to_owned(),
                        }),
                    },
                ),
                (
                    MERGED.to_owned(),
                    runs::LatestOutcome {
                        status: "accepted".to_owned(),
                        escalation: None,
                        // D11: a ruling whose document the store does not
                        // have — the panel owes the honest dash and the
                        // pointer, never a guess at the reason.
                        disposition: Some(runs::DispositionFacts {
                            author: "operator/mario-guerra".to_owned(),
                            artifact_digest: format!("sha256:{}", "c3".repeat(32)),
                            resolves_evidence_seq: 311,
                            rationale: String::new(),
                            summary: None,
                        }),
                    },
                ),
            ])
        }

        fn index_html(rows: &[RunSummary], owed: usize) -> String {
            index_html_with(rows, owed, &fixture_outcomes())
        }

        /// The same listing with a caller-chosen set of recorded
        /// outcomes, so a fixture can put a v3 disposition (one that
        /// states its own reason) and a pre-v3 one (whose reason must
        /// still be excerpted from the document) on one page.
        fn index_html_with(
            rows: &[RunSummary],
            owed: usize,
            outcomes: &HashMap<String, runs::LatestOutcome>,
        ) -> String {
            let now = test_now();
            let facts = [
                fact("architect", "report", 1, 1_766_992_805, 1_766_992_850),
                fact("critique", "hold", 2, 1_766_992_860, 1_766_992_900),
            ];
            let mut progress_of = HashMap::new();
            for summary in rows {
                if summary.queue == Queue::Terminal {
                    continue;
                }
                if let Some(progress) = run_progress(summary, &facts, &[], None, now) {
                    progress_of.insert(summary.request_id.clone(), progress);
                }
            }
            let mut views = lineage_rows(rows, None, now, &progress_of);
            // D10: the recorded outcomes the preview panels explain —
            // exactly the shape the batched envelope read hands the
            // handler, so a fixture row previews what a live row would.
            attach_previews(&mut views, outcomes);
            IndexTemplate::assemble(
                IndexFacts {
                    depths: QueueDepths::tally(rows),
                    filter_label: "all",
                    view: "all",
                    owed,
                    unreadable: 0,
                    records: 1_284,
                    pipelines: rows.len(),
                    first_pass_yield: Some(kpi::FirstPassYield {
                        go_count: 3,
                        first_reviews: 4,
                    }),
                    factory_spend: present::format_usd(412.80),
                },
                views,
            )
            .render()
            .expect("index fixture renders")
        }

        /// AC2: the listing renders all five row states, the MERGED
        /// stamp, the KPI band, the segmented filters and the focal
        /// your-move card — the mockup's whole index inventory.
        #[test]
        fn index_fixture_covers_every_row_state() {
            let rows = listing();
            let html = index_html(&rows, 2);
            for state in ["inflight", "yourmove", "merged", "terminal"] {
                assert!(
                    html.contains(&format!("data-state=\"{state}\"")),
                    "the {state} row state renders: {html}"
                );
            }
            assert_eq!(
                html.matches("<a class=\"row\"").count(),
                6,
                "one row per pipeline — the re-run's generation folds in"
            );
            assert_eq!(
                html.matches("data-state=\"yourmove\"").count(),
                3,
                "the escalated row, the awaiting row and the re-run whose \
                 newest generation stopped all owe the operator"
            );
            // D8: every row names a different pipeline. The two rows of
            // MAMBO-8-01 are told apart by their ordinal and short id.
            let identities: Vec<&str> = html
                .split("<span class=\"id\" title=\"")
                .skip(1)
                .filter_map(|chunk| chunk.split_once("\">"))
                .filter_map(|(_, rest)| rest.split('<').next())
                .collect();
            assert_eq!(identities.len(), 6, "every row renders an identity line");
            let mut unique = identities.clone();
            unique.sort_unstable();
            unique.dedup();
            assert_eq!(
                unique.len(),
                identities.len(),
                "no two rows render the same identity: {identities:?}"
            );
            assert!(identities.contains(&"MAMBO-8-01 · run 1 · 0193c9e4"));
            assert!(identities.contains(&"MAMBO-8-01 · run 2 · 01a256dc"));
            // D9: the re-run's row states its newest generation's stop,
            // not the plan row's in-flight queue state.
            let rerun = html
                .split("<a class=\"row\"")
                .find(|chunk| chunk.contains("run 2 · 01a256dc"))
                .expect("the re-run row renders");
            assert!(
                rerun.contains("data-state=\"yourmove\"") && rerun.contains("Escalated</span>"),
                "the row tells the run page's story: {rerun}"
            );
            // The escalated row is vermilion; the plain your-move row is
            // amber. Both are your-move states, only one is a refusal.
            // The names are the mockup's (AC2/B5).
            assert!(html.contains("class=\"pill escalated\""));
            assert!(html.contains("</span>Escalated</span>"));
            assert!(html.contains("class=\"pill yourmove\""));
            assert!(html.contains("</span>Ratification</span>"));
            assert!(html.contains("class=\"pill working\""));
            assert!(html.contains("</span>Working</span>"));
            assert!(html.contains("class=\"stamp-merged\""));
            assert!(html.contains(">MERGED</span>"));
            assert_eq!(
                html.matches("stamp-merged").count(),
                1,
                "only the merged pipeline has the green stamp"
            );
            assert!(html.contains("class=\"stamp-rejected\""));
            assert!(html.contains(">REJECTED</span>"));
            assert_eq!(
                html.matches("stamp-rejected").count(),
                1,
                "only the rejected pipeline has the vermilion stamp"
            );
            // The KPI band, the segmented filters, the live region.
            // B3: the mockup's four cards, in the mockup's order.
            assert_eq!(html.matches("<div class=\"kpi").count(), 4);
            for (position, label) in [
                "Evidence chain",
                "First-pass yield",
                "Operator time / ticket",
                "Spend today",
            ]
            .into_iter()
            .enumerate()
            {
                let found = html.find(label).expect("every mockup KPI card renders");
                assert!(
                    html[..found].matches("<div class=\"kpi").count() == position + 1,
                    "{label} is KPI card {}",
                    position + 1
                );
            }
            assert_eq!(html.matches("data-filter=\"").count(), 5);
            assert!(html.contains("id=\"filter-status\""));
            // The focal your-move card with its copyable command.
            assert!(html.contains("<section class=\"yourmove\" data-href="));
            assert!(html.contains("Needs your move"));
            assert!(html.contains("class=\"copy\" data-copy="));
            // B2/B6: the owed tally lives on the filter segment, not in
            // a pill inside the focal card.
            // D9: the tab count counts the reconciled states, so it can
            // never contradict the rows it counts.
            assert!(html.contains("Your move<span class=\"n\">3</span>"));
            write_fixture("index.html", &html);
        }

        /// MAMBO-8-03: a floor carrying both histories at once. The
        /// accepted pipeline's record states its own reason, so the
        /// preview shows THAT line verbatim and quotes nothing beneath
        /// it; the rejected pipeline predates v3, so its panel still
        /// leads with the excerpt shaped from the rationale document.
        /// The two paths are visibly different and neither invents a
        /// reason the record did not state.
        #[test]
        fn index_fixture_shows_a_stated_reason_verbatim_and_still_excerpts_pre_v3() {
            const STATED: &str =
                "Accepted: the plan matches the ticket and the evidence chain verifies clean.";
            let mut outcomes = fixture_outcomes();
            let merged = outcomes
                .get_mut(MERGED)
                .expect("the merged pipeline records a disposition");
            let disposition = merged
                .disposition
                .as_mut()
                .expect("the merged pipeline records a disposition");
            disposition.summary = Some(STATED.to_owned());
            let rows = listing();
            let html = index_html_with(&rows, 2, &outcomes);
            // The stated reason stands in the title slot, character for
            // character — no shaping, no clipping, no added label.
            assert!(
                html.contains(&format!("<span class=\"prow-title\">{STATED}</span>")),
                "the v3 preview renders the recorded reason verbatim: {html}"
            );
            // The pre-v3 row still answers from its document.
            assert!(
                html.contains("Reject this run; the plan repairs the evidence chain"),
                "the pre-v3 preview still excerpts the rationale document: {html}"
            );
            // A stated reason answers on its own: the panel neither
            // falls back to the label nor sends the operator away.
            let panel = html
                .split("<div class=\"prow-panel\"")
                .find(|chunk| chunk.contains(STATED))
                .expect("the stated-reason panel renders");
            let panel = panel.split("</details>").next().unwrap_or_default();
            assert!(
                !panel.contains("Recorded decision"),
                "a record that states its reason never falls back to the label: {panel}"
            );
            assert!(
                !panel.contains("open the run for the full rationale"),
                "the question is answered; the operator is not sent away: {panel}"
            );
            write_fixture("index-stated-reason.html", &html);
        }

        /// AC2: with nothing owed, the focal card states so plainly —
        /// the quiet, neutral empty state, never an amber prompt.
        #[test]
        fn index_fixture_renders_the_nothing_owed_state() {
            let rows = vec![
                row(
                    INFLIGHT,
                    Queue::InFlight,
                    runs::SubStatus::Planning,
                    "docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md",
                    "plan",
                ),
                row(
                    MERGED,
                    Queue::Terminal,
                    runs::SubStatus::Completed,
                    "docs/tickets/phase-7/MAMBO-7-11-transcript-window.md",
                    "feature",
                ),
            ];
            let html = index_html(&rows, 0);
            assert!(html.contains("<section class=\"yourmove clear\">"));
            assert!(html.contains("Nothing is waiting on you"));
            assert!(
                !html.contains("class=\"copy\""),
                "no command is offered when none is owed"
            );
            assert!(
                !html.contains("data-state=\"yourmove\""),
                "no row claims the operator's attention"
            );
            write_fixture("index-nothing-owed.html", &html);
        }

        /// The run fixture: a plan pipeline that dispatched execution,
        /// is held at review, and owes the operator a disposition.
        fn run_html() -> String {
            let now = test_now();
            let mut plan = row(
                INFLIGHT,
                Queue::Escalated,
                runs::SubStatus::EscalationGate("review".to_owned()),
                "docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md",
                "plan",
            );
            plan.evidence_record_count = 41;
            let detail = RunDetail {
                summary: plan.clone(),
                events: vec![
                    stage_event(
                        "evidence-envelope.v1",
                        vec!["critique: unpinned dependency left-pad".to_owned()],
                        vec![format!("sha256:{}", "a".repeat(64))],
                    ),
                    TimelineEvent::Escalation {
                        at: Utc.timestamp_opt(1_766_992_880, 0).unwrap(),
                        gate: "review".to_owned(),
                        iterations: 2,
                        defects: vec!["review: boundary unchecked in src/lib.rs".to_owned()],
                        disposition: None,
                    },
                ],
                spend: RunSpend {
                    cost_usd: 4.21,
                    input_tokens: 409_990,
                    cached_input_tokens: 12_000,
                    output_tokens: 8_132,
                    invocations: 19,
                },
            };
            let facts = [
                fact("architect", "report", 1, 1_766_992_805, 1_766_992_850),
                fact("critique", "hold", 2, 1_766_992_860, 1_766_992_900),
            ];
            let mut progress_of = HashMap::new();
            if let Some(progress) = run_progress(&plan, &facts, &[], None, now) {
                progress_of.insert(plan.request_id.clone(), progress);
            }
            let attempts = HashMap::from([(
                plan.request_id.clone(),
                vec![
                    test_rollup(
                        "architect",
                        1,
                        Some("report"),
                        now - chrono::Duration::seconds(195),
                        Some(now - chrono::Duration::seconds(150)),
                        Some(2.11),
                    ),
                    test_rollup(
                        "critique",
                        2,
                        Some("hold"),
                        now - chrono::Duration::seconds(140),
                        Some(now - chrono::Duration::seconds(100)),
                        Some(2.10),
                    ),
                ],
            )]);
            let heartbeats = HashMap::from([(
                plan.request_id.clone(),
                vec![test_beat(
                    "stage-critique-2",
                    6,
                    2.10,
                    now - chrono::Duration::seconds(18),
                )],
            )]);
            // D4/D5: the recorded transcripts and the intake shape
            // advisory, so the review artifact carries the row
            // affordance and the plain-language footnote.
            let transcripts = HashMap::from([(
                plan.request_id.clone(),
                vec![
                    TranscriptLink {
                        stage_id: "stage-critique-2".to_owned(),
                        stage_name: Some("critique".to_owned()),
                        attempt: Some(2),
                        open: Some(false),
                        chunks: 201,
                        first_captured_at: now - chrono::Duration::seconds(400),
                        last_captured_at: now - chrono::Duration::seconds(130),
                    },
                    TranscriptLink {
                        stage_id: "stage-tooling-0".to_owned(),
                        stage_name: Some("tooling".to_owned()),
                        attempt: Some(0),
                        open: Some(false),
                        chunks: 88,
                        first_captured_at: now - chrono::Duration::seconds(900),
                        last_captured_at: now - chrono::Duration::seconds(820),
                    },
                ],
            )]);
            let shape = shape::ShapeAdvisoryView {
                recommendation: "single-pipeline".to_owned(),
                signals: vec!["single-surface".to_owned(), "bounded-scope".to_owned()],
            };
            DetailTemplate {
                run: DetailView::from_detail(&detail, &[], &progress_of, &[], now)
                    .with_live(&heartbeats, now)
                    .with_attempts(&attempts, now)
                    .with_transcripts(&transcripts, now)
                    .with_shape(Some(shape))
                    .with_floor(),
            }
            .render()
            .expect("run fixture renders")
        }

        /// AC3: the run view renders the flow, the stage inspector with
        /// its focus target and controls, the server-rendered evidence
        /// panels behind it, the attempt records and the right rail —
        /// and the three surfaces state the same facts.
        #[test]
        fn run_fixture_covers_the_flow_inspector_and_rail() {
            let html = run_html();
            // C1: the mockup's two-plane anatomy, its inspector and
            // its rail — the element names are the mockup's.
            assert!(html.contains("<div class=\"card flow-card\">"));
            assert!(html.contains("<div class=\"plane-group\">"));
            assert!(html.contains("class=\"plane-label\""));
            assert!(html.contains("class=\"stage linked"));
            assert!(html.contains("data-stage-key=\""));
            assert!(html.contains("aria-controls=\"inspector\""));
            assert!(html.contains("aria-expanded=\"false\""));
            assert!(html.contains("id=\"inspector\""));
            assert!(
                html.contains("tabindex=\"-1\""),
                "the inspector is a focus target"
            );
            assert!(html.contains("class=\"insp-close\""));
            assert!(html.contains("<details class=\"stage-detail\""));
            assert!(html.contains("<details class=\"attempt\""));
            assert!(html.contains("<div class=\"tl\">"));
            assert!(html.contains("<aside class=\"rail\">"));
            assert!(html.contains("class=\"spend-big\""));
            assert!(html.contains("class=\"legend\""));
            // Three-surface consistency: the critique verdict the flow
            // node carries is the verdict the inspector states and the
            // verdict the attempt record shows.
            assert!(
                html.matches("class=\"pill hold\"").count() >= 3,
                "flow panel, evidence list and attempt row agree: {html}"
            );
            // D2: the escalation card, and the your-move link that
            // opens it rather than dumping the operator in the timeline.
            assert!(html.contains("id=\"escalation\""));
            assert!(html.contains("Stopped at gate review"));
            assert!(html.contains("boundary unchecked in src/lib.rs"));
            assert!(
                html.contains("href=\"#escalation\">Open escalation detail →"),
                "the your-move link opens the card, not the timeline"
            );
            // D4: the transcript rows are links and look like links.
            assert!(html.contains("<a class=\"trow\""));
            assert!(html.contains("<span class=\"chev\" aria-hidden=\"true\">›</span>"));
            // D5: the shape advisory reads as a sentence, demoted to a
            // footnote, with the pill kept.
            assert!(html.contains("class=\"card shape-foot\""));
            assert!(html.contains(
                "At intake the classifier suggested this ticket run as a single pipeline."
            ));
            assert!(html.contains("Advisory only"));
            assert!(!html.contains("intake-time recommendation"));
            write_fixture("run.html", &html);
        }

        /// AC5: every surface is complete with scripting off. The
        /// inspector's facts are server-rendered `<details>`, the
        /// filters are real links, the timeline drills down natively,
        /// and the polling fallback is a `<noscript>` meta refresh.
        #[test]
        fn fixtures_are_complete_without_scripting() {
            let index = index_html(&listing(), 2);
            let run = run_html();
            // Polling degrades to a meta refresh — and only inside
            // <noscript>, so the client and the fallback never both
            // drive the page. An escalated run is parked on a human, so
            // it does not refresh at all (the standing rule).
            assert!(index.contains("<noscript><meta http-equiv=\"refresh\" content=\"30\">"));
            assert!(
                !run.contains("http-equiv=\"refresh\""),
                "a run parked on the operator does not poll"
            );
            assert!(index.contains("<script src=\"/assets/live.js\" defer></script>"));
            for segment in ["all", "inflight", "yourmove", "merged", "terminal"] {
                assert!(
                    index.contains(&format!("href=\"/runs?view={segment}\"")),
                    "the {segment} filter degrades to a link"
                );
            }
            assert!(
                run.contains("<details class=\"stage-detail\""),
                "stage evidence needs no script"
            );
            assert!(
                run.contains("<div class=\"ev-detail\">"),
                "the timeline's detail is server-rendered, visible with no script"
            );
            assert!(
                !run.contains("html.js .ev"),
                "the collapse is a stylesheet rule, applied only when js is on"
            );
            assert!(
                run.contains("<details class=\"attempt\""),
                "attempt records drill down natively"
            );
            // Nothing is behind a click handler alone: every stage node
            // that opens the inspector is also a real anchor.
            let mut cursor = 0;
            while let Some(found) = run[cursor..].find("class=\"stage linked") {
                let start = cursor + found;
                let tag_start = run[..start].rfind('<').expect("element start");
                assert!(
                    run[tag_start..start].starts_with("<a "),
                    "an operable stage is an anchor, not a div"
                );
                cursor = start + 1;
            }
        }

        /// MAMBO-8-01 D1/D2 fixture: the live defect the operator
        /// found — a pipeline whose queue row still says
        /// `execution-dispatched` while its newest generation has
        /// escalated and gone silent. One reconciled headline, and the
        /// escalation card that says what the gate actually refused.
        fn run_escalated_html() -> String {
            let now = test_now();
            let mut plan = row(
                INFLIGHT,
                Queue::InFlight,
                runs::SubStatus::ExecutionDispatched,
                "docs/tickets/phase-3/MAMBO-3-46-provision-tooling.md",
                "plan",
            );
            plan.evidence_record_count = 63;
            // The last signal is a day old: the stage is stalled, not
            // quietly working.
            plan.last_activity_at = now - chrono::Duration::hours(26);
            let plan_detail = RunDetail {
                summary: plan.clone(),
                events: vec![stage_event(
                    "evidence-envelope.v1",
                    Vec::new(),
                    vec![format!("sha256:{}", "c".repeat(64))],
                )],
                spend: RunSpend {
                    cost_usd: 6.40,
                    input_tokens: 512_000,
                    cached_input_tokens: 24_000,
                    output_tokens: 9_900,
                    invocations: 27,
                },
            };
            let mut child = row(
                EXEC_GEN,
                Queue::Escalated,
                runs::SubStatus::EscalationGate("code".to_owned()),
                "docs/tickets/phase-3/MAMBO-3-46-provision-tooling.md",
                "execute",
            );
            child.parent_request_id = Some(plan.request_id.clone());
            child.last_activity_at = now - chrono::Duration::hours(26);
            let child_detail = RunDetail {
                summary: child.clone(),
                events: vec![TimelineEvent::Escalation {
                    at: now - chrono::Duration::hours(26),
                    gate: "code".to_owned(),
                    iterations: 1,
                    defects: vec![
                        "stage-failure (Tooling): provision failed: toolchain image \
                         `rust:1.84-slim` is not available in the execution sandbox"
                            .to_owned(),
                    ],
                    disposition: None,
                }],
                spend: RunSpend {
                    cost_usd: 1.90,
                    input_tokens: 88_000,
                    cached_input_tokens: 0,
                    output_tokens: 2_100,
                    invocations: 7,
                },
            };
            // The newest recorded stage ended 26 hours ago: the
            // pipeline is stalled, not quietly working.
            let facts = [fact("architect", "report", 1, 1_766_899_000, 1_766_899_400)];
            let mut progress_of = HashMap::new();
            for summary in [&plan, &child] {
                if let Some(progress) = run_progress(summary, &facts, &[], None, now) {
                    progress_of.insert(summary.request_id.clone(), progress);
                }
            }
            DetailTemplate {
                run: DetailView::from_detail(
                    &plan_detail,
                    std::slice::from_ref(&child_detail),
                    &progress_of,
                    &facts,
                    now,
                )
                .with_floor(),
            }
            .render()
            .expect("escalated run fixture renders")
        }

        /// D1/D2: one reconciled headline — the newest generation's
        /// recorded escalation outranks the queue's in-flight row, the
        /// "no action needed" sentence does not render, and the
        /// escalation card states the gate, the iteration count and the
        /// defect verbatim.
        #[test]
        fn run_fixture_reconciles_a_stopped_generation_and_names_its_defects() {
            let html = run_escalated_html();
            assert!(
                html.contains("Escalated — code</span>"),
                "the header badge reports the stopped generation: {html}"
            );
            assert!(
                !html.contains("no action needed"),
                "a stopped, silent pipeline is never 'working, no action needed'"
            );
            assert_eq!(
                html.matches("class=\"pill working run-state\"").count(),
                0,
                "no second, contradicting status badge"
            );
            assert!(html.contains("has stopped: escalated at gate code."));
            // The dashboard's standing relative-age vocabulary renders
            // 26 hours as "1d"; the badge says the pipeline is stalled
            // and how long it has been silent in that same vocabulary.
            assert!(html.contains("Silent since: stalled, silent 1d."));
            // The escalation card, in the mockup's defect grammar.
            assert!(html.contains("id=\"escalation\""));
            assert!(html.contains("Stopped at gate code"));
            assert!(html.contains("<div class=\"defect\"><span class=\"tag\">D1</span>"));
            assert!(html.contains("toolchain image"));
            // The plan row still reads as working, so the page has no
            // your-move card of its own: the escalation card carries
            // the disposition command for the generation that owes it.
            assert!(html.contains(&format!("mambo escalation resolve {EXEC_GEN}")));
            write_fixture("run-escalated.html", &html);
        }

        /// MAMBO-8-01 D3 fixture: a rejected pipeline — the recorded
        /// decision, its author, the rationale artifact behind it and
        /// the escalation defects the rejection answered.
        fn run_rejected_html(summary: Option<&str>) -> String {
            let now = test_now();
            let mut plan = row(
                STOPPED,
                Queue::Terminal,
                runs::SubStatus::Rejected,
                "docs/tickets/phase-7/MAMBO-7-12-heartbeat-probe.md",
                "plan",
            );
            plan.evidence_record_count = 28;
            let digest = format!("sha256:{}", "b".repeat(64));
            let detail = RunDetail {
                summary: plan.clone(),
                events: vec![
                    TimelineEvent::Escalation {
                        at: Utc.timestamp_opt(1_766_992_860, 0).unwrap(),
                        gate: "review".to_owned(),
                        iterations: 3,
                        defects: vec![
                            "review: the probe writes to the evidence table on a read path"
                                .to_owned(),
                            "review: no bound on the heartbeat batch size".to_owned(),
                        ],
                        disposition: None,
                    },
                    TimelineEvent::Disposition {
                        at: Utc.timestamp_opt(1_766_992_940, 0).unwrap(),
                        artifact_digest: digest,
                        author: "mario".to_owned(),
                        resolves_evidence_seq: 27,
                        resolves_record_hash: format!("sha256:{}", "d".repeat(64)),
                        record_status: "rejected".to_owned(),
                        summary: summary.map(ToOwned::to_owned),
                    },
                ],
                spend: RunSpend {
                    cost_usd: 2.65,
                    input_tokens: 190_000,
                    cached_input_tokens: 4_000,
                    output_tokens: 5_400,
                    invocations: 11,
                },
            };
            let mut run = DetailView::from_detail(&detail, &[], &HashMap::new(), &[], now);
            // The handler reads the rationale artifact by digest; the
            // fixture states the same contract without a database.
            if run.rationale_digest().is_some() {
                run = run.with_rationale(
                    "Rejected: the probe's write path is not acceptable on a read-only \
                     surface.\n\nThe batch bound is a real defect and must be fixed before \
                     this ticket is resubmitted.",
                );
            }
            DetailTemplate { run }
                .render()
                .expect("rejected run fixture renders")
        }

        /// D3: a rejected pipeline says why — decision, author and the
        /// stored rationale — and still shows the defects the rejection
        /// answered.
        #[test]
        fn run_fixture_renders_the_disposition_and_its_rationale() {
            let html = run_rejected_html(None);
            assert!(html.contains("id=\"disposition\""));
            assert!(html.contains("author <b>mario</b>"));
            assert!(html.contains("resolves seq <b>27</b>"));
            assert!(html.contains("write path is not acceptable on a read-only surface."));
            assert!(
                html.contains(&format!("/artifacts/sha256:{}", "b".repeat(64))),
                "the full rationale artifact is one click away"
            );
            // D3: the pre-disposition escalation is still on the page.
            assert!(html.contains("id=\"escalation\""));
            assert!(html.contains("no bound on the heartbeat batch size"));
            // D7: state and sub-status are the same word, so the badge
            // says it once.
            assert!(html.contains("class=\"stamp-rejected\""));
            assert!(html.contains(">REJECTED</span>"));
            assert!(!html.contains("Rejected — rejected"));
            write_fixture("run-rejected.html", &html);
        }

        /// MAMBO-8-03: the run page of a v3 disposition — the ruling's
        /// own one-line reason leads the card, and the full rationale
        /// artifact is still right beneath it. The reason is rendered as
        /// written; the document is not asked to stand in for it.
        #[test]
        fn run_fixture_renders_the_rulings_stated_reason() {
            const STATED: &str =
                "Rejected: the probe writes on a read path and the batch size is unbounded.";
            let html = run_rejected_html(Some(STATED));
            assert!(html.contains("id=\"disposition\""));
            assert!(
                html.contains(&format!("<p class=\"insp-reason\">{STATED}</p>")),
                "the recorded reason renders verbatim: {html}"
            );
            // The document keeps the full accounting; the summary did
            // not replace it.
            assert!(html.contains("write path is not acceptable on a read-only surface."));
            assert!(html.contains(&format!("/artifacts/sha256:{}", "b".repeat(64))));
            write_fixture("run-rejected-stated-reason.html", &html);
        }

        /// MAMBO-8-03: a pre-v3 disposition states no reason of its own,
        /// and the page invents none — the reason line simply is not
        /// there, and the rationale artifact remains the whole answer.
        #[test]
        fn run_fixture_invents_no_reason_for_a_pre_v3_disposition() {
            let html = run_rejected_html(None);
            assert!(html.contains("id=\"disposition\""));
            assert!(
                !html.contains("class=\"insp-reason\""),
                "no reason line is rendered where the record stated none: {html}"
            );
            assert!(html.contains("write path is not acceptable on a read-only surface."));
        }

        /// D6: the re-armed shape the live factory showed — a pipeline
        /// the operator ruled on, re-armed, and now running again. The
        /// decision lives on the record that carried it; the run's
        /// current queue sub-status (`execution-dispatched`) is a
        /// different fact entirely.
        fn run_rearmed_html() -> String {
            let now = test_now();
            let mut plan = row(
                RERUN,
                Queue::InFlight,
                runs::SubStatus::ExecutionDispatched,
                "docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md",
                "plan",
            );
            plan.evidence_record_count = 499;
            let digest = format!("sha256:{}", "e".repeat(64));
            let detail = RunDetail {
                summary: plan.clone(),
                events: vec![
                    TimelineEvent::Escalation {
                        at: Utc.timestamp_opt(1_766_992_820, 0).unwrap(),
                        gate: "code".to_owned(),
                        iterations: 1,
                        defects: vec![
                            "stage-failure (Tooling): provision failed: toolchain image is \
                             not available in the execution sandbox"
                                .to_owned(),
                        ],
                        disposition: None,
                    },
                    TimelineEvent::Disposition {
                        at: Utc.timestamp_opt(1_766_992_900, 0).unwrap(),
                        artifact_digest: digest,
                        author: "mario".to_owned(),
                        resolves_evidence_seq: 499,
                        resolves_record_hash: format!("sha256:{}", "f".repeat(64)),
                        // The ruling as the disposition-bearing record
                        // states it — not the run's live queue row.
                        record_status: "accepted".to_owned(),
                        // A pre-v3 record: it stated no reason of its
                        // own, and none is ever invented for it.
                        summary: None,
                    },
                ],
                spend: RunSpend {
                    cost_usd: 8.10,
                    input_tokens: 640_000,
                    cached_input_tokens: 31_000,
                    output_tokens: 12_200,
                    invocations: 34,
                },
            };
            let mut run = DetailView::from_detail(&detail, &[], &HashMap::new(), &[], now);
            if run.rationale_digest().is_some() {
                run = run.with_rationale(
                    "REJECT (re-arm): the provision failure is an environment defect, not a \
                     plan defect.\n\nRe-arm execution on a sandbox that carries the \
                     toolchain image; the plan stands.",
                );
            }
            run.summary.with_identity(Some(&(2, 2)));
            DetailTemplate { run }
                .render()
                .expect("re-armed run fixture renders")
        }

        /// D6: the disposition pill names the decision the
        /// disposition-bearing record states, never the run's current
        /// queue sub-status; D8: the run page echoes the index ordinal.
        #[test]
        fn run_fixture_names_the_recorded_decision_not_the_queue_row() {
            let html = run_rearmed_html();
            assert!(html.contains("id=\"disposition\""));
            assert!(
                html.contains("Recorded decision"),
                "the disposition card renders"
            );
            assert!(
                html.contains("class=\"pill resolved\">accepted</span>"),
                "the pill states the record's own ruling: {html}"
            );
            assert!(
                !html.contains(">execution-dispatched</span>"),
                "the live queue sub-status is never rendered as a decision"
            );
            // The escalation the ruling answered is settled by it, so the
            // card no longer asks for a move it already got.
            assert!(!html.contains("mambo escalation resolve"));
            // D8: the same identity the index row renders.
            assert!(html.contains("run <b>2 of 2</b>"));
            // D3 still holds: the rationale is on the page.
            assert!(html.contains("the provision failure is an environment defect"));
            write_fixture("run-rearmed.html", &html);
        }

        /// AC9: both themes ship as token sets and the toggle is a real
        /// control with an accessible name on every page.
        #[test]
        fn fixtures_carry_the_theme_toggle_and_bootstrap() {
            for html in [index_html(&listing(), 2), run_html()] {
                assert!(html.contains("data-theme-set=\"dark\""));
                assert!(html.contains("data-theme-set=\"light\""));
                assert!(html.contains("aria-label=\"Color theme\""));
                assert!(
                    html.contains("localStorage.getItem('mambo-theme')"),
                    "the stored choice is applied before first paint"
                );
            }
        }
    }
}
