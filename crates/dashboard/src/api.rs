//! Read-only JSON API for the 3-level drill-down dashboard UI.
//!
//! All endpoints are strictly GET-only and execute against the shared
//! session-read-only PostgreSQL pool (`default_transaction_read_only = on`).
//!
//! Hierarchy:
//!   1. `GET /api/overview.json` — Entry-point Epics (programs) + standalone
//!      tickets (never raw execution slices or program member plans).
//!   2. `GET /api/programs/{program_id}.json` — Full Epic DAG, member tickets,
//!      live stage heartbeats, and every spawned execution slice per member.
//!   3. `GET /api/runs/{request_id}.json` — Deep inspector for any program,
//!      plan, or execution slice: stage timeline, spend, escalations, artifacts,
//!      and transcript links.
//!   4. `GET /api/runs/{request_id}/transcript/{stage_id}.json` — Bounded live
//!      transcript tail for inline drawer inspection.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Component, Path as StdPath, PathBuf};

use artifact_store::ArtifactStore;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use orchestration::execution::closure::EscalationDisposition;
use orchestration::program_dispatch::board::{
    BoardPosition, BoardRow, ProgramBoard, assemble_program_board,
};
use runs::{
    EnvelopeFacts, Queue, RunDetail, RunSummary, RunsFilter, StageFact, StageOperation, SubStatus,
    TimelineEvent, program_generation_label,
};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::DashboardState;
use crate::heartbeat::{self, HeartbeatState, StageHeartbeat};
use crate::present::{relative_age, short_request_id, ticket_stem as ticket_display_name};
use crate::transcript;

/// Staleness threshold matching `board::STUCK_AFTER_SECONDS`.
const STUCK_AFTER_SECONDS: i64 = 1800;

/// Default mounted routing table when `MAMBO_ROUTING_TABLE_PATH` is unset
/// or blank (MAMBO-8163-02).
const DEFAULT_ROUTING_PATH: &str = "config/routing.v2.toml";

/// Ceiling configuration read cap: 64 KiB via `Read::take`. The shipped
/// `config/routing.v2.toml` is 11,641 bytes, leaving ~54 KiB headroom.
const MAX_CEILING_READ_BYTES: u64 = 64 * 1024;

/// Config root env naming the mounted `config/` tree.
const CONFIG_ROOT_ENV: &str = "MAMBO_DASHBOARD_CONFIG_ROOT";

/// Routing table path env, relative to the config root.
const ROUTING_TABLE_PATH_ENV: &str = "MAMBO_ROUTING_TABLE_PATH";

/// Maximum character width of one operator-facing summary line.
const SUMMARY_MAX_CHARS: usize = 140;

/// UTC-midnight-safe daily spend roll-up (MAMBO-8163-02). The date
/// predicate stays in SQL so application-side clock arithmetic can never
/// misattribute spend across midnight; the all-time column sums every
/// day in the ledger.
const DAILY_SPEND_ROLLUP_SQL: &str = "SELECT \
     COALESCE(SUM(attributed_usd) FILTER (WHERE day = (NOW() AT TIME ZONE 'UTC')::date), 0)::float8 AS today_attributed_usd, \
     COALESCE(SUM(reserved_usd) FILTER (WHERE day = (NOW() AT TIME ZONE 'UTC')::date), 0)::float8 AS today_reserved_usd, \
     COALESCE(SUM(attributed_usd), 0)::float8 AS all_time_usd \
     FROM model_gateway_daily_spend";

/// Bounded ticket-document reads from the artifact CAS (MAMBO-8163-02-F2):
/// at most 256 KiB per document leaves the read path when only the
/// operator-facing summary line is ever derived from it.
const MAX_TICKET_SUMMARY_BYTES: i32 = 256 * 1024;

/// Evidence envelopes for a bound run set, newest record first per run:
/// the same batched read harvests stage timestamps (for run durations) and
/// the admission / authority measures that point at CAS ticket documents,
/// so the overview pays one round trip for both.
const OVERVIEW_ENVELOPES_SQL: &str = "SELECT request_id::text AS request_id, envelope \
     FROM evidence_records WHERE request_id = ANY($1::uuid[]) \
     ORDER BY request_id ASC, seq DESC";

/// One batched attribution read for `/api/overview` (NFR-3): per-stage
/// heartbeat roll-ups (with the per-request spend total beside them), the
/// legacy all-time spend total, and the `execution_operations` capability
/// flag, all in a single statement. The `totals` row survives an empty
/// bind set (LEFT JOIN ON TRUE), so the legacy total and capability flag
/// are always known.
const OVERVIEW_ATTRIBUTION_SQL: &str = "WITH stage_rollups AS ( \
     SELECT request_id, stage_id, \
     COUNT(*)::bigint AS calls, \
     SUM(cost_usd)::double precision AS cost_usd, \
     (SUM(SUM(cost_usd)) OVER (PARTITION BY request_id))::double precision AS request_cost_usd, \
     (ARRAY_AGG(model ORDER BY recorded_at DESC, invocation_id DESC))[1] AS model, \
     SUM(input_tokens)::bigint AS input_tokens, \
     SUM(output_tokens)::bigint AS output_tokens, \
     (EXTRACT(epoch FROM MAX(recorded_at)) * 1000000)::bigint AS last_recorded_at_us \
     FROM model_gateway_attribution WHERE request_id = ANY($1) \
     GROUP BY request_id, stage_id), \
     totals AS ( \
     SELECT COALESCE(SUM(cost_usd), 0)::double precision AS total_cost_usd, \
     (pg_catalog.to_regclass('public.execution_operations') IS NOT NULL) AS has_execution_operations \
     FROM model_gateway_attribution) \
     SELECT g.request_id, g.stage_id, g.calls, g.cost_usd, g.request_cost_usd, \
     g.model, g.input_tokens, g.output_tokens, g.last_recorded_at_us, \
     t.total_cost_usd, t.has_execution_operations \
     FROM totals AS t LEFT JOIN stage_rollups AS g ON TRUE \
     ORDER BY g.request_id ASC, g.stage_id ASC";

/// Durable per-stage operation rows for the live id set (SALSA-2-11), the
/// same batched projection `RunsStore::stage_operations` issues. Bound only
/// after [`OVERVIEW_ATTRIBUTION_SQL`] confirmed `execution_operations`
/// exists, so old schemas never parse-fail and the handler pays no second
/// capability probe.
const STAGE_OPERATIONS_SQL: &str = "SELECT request_id::text AS request_id, \
     stage_name, attempt::bigint AS attempt, state, stage_verdict, \
     (extract(epoch FROM created_at) * 1000000)::bigint AS dispatched_at_us, \
     (extract(epoch FROM completed_at) * 1000000)::bigint AS completed_at_us \
     FROM execution_operations WHERE request_id = ANY($1::uuid[]) \
     ORDER BY created_at ASC, request_id ASC, stage_name ASC, attempt ASC";

/// Bounded CAS document read: `substr` caps every returned document at
/// the bound; rows are fetched in one batched query, never per run.
const BOUNDED_ARTIFACTS_SQL: &str = "SELECT digest, substr(content, 1, $2) AS content \
     FROM artifacts WHERE digest = ANY($1)";

/// Default and ceiling for the `/api/overview` page size (Step-1 D-5
/// convention: default 50, clamp 1..=200).
const OVERVIEW_DEFAULT_LIMIT: usize = 50;
const OVERVIEW_MAX_LIMIT: usize = 200;

/// `scope=recent` is the default 24-hour window.
const OVERVIEW_RECENT_WINDOW_SECS: i64 = 24 * 60 * 60;

/// Transcript/container runtime for planning (engine) stages.
const ENGINE_CONTAINER_NAME: &str = transcript::ENGINE_CONTAINER_NAME;
const SANDBOX_RUNTIME: &str = "sandbox";

/// Batched newest evidence instant per chain.
const EVIDENCE_NEWEST_SQL: &str = "SELECT request_id::text AS request_id, \
     (extract(epoch FROM max(inserted_at)) * 1000000)::bigint AS newest_us \
     FROM evidence_records WHERE request_id = ANY($1::uuid[]) GROUP BY request_id";

/// Batched spend per request id.
const SPEND_SQL: &str = "SELECT request_id, COALESCE(SUM(cost_usd), 0)::double precision AS cost_usd \
     FROM model_gateway_attribution WHERE request_id = ANY($1) GROUP BY request_id";

/// Program-family planning generations for one program.
const PLANNING_SQL: &str = "SELECT run_key, workflow, status, step, \
     (extract(epoch FROM updated_at) * 1000000)::bigint AS updated_us \
     FROM run_state \
     WHERE split_part(run_key, '--', 1) = $1 \
       AND workflow IN ('program', 'program-decomposition') \
     ORDER BY enqueued_at ASC, run_key ASC";

// ---------------------------------------------------------------------------
// Wire DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub(crate) struct OverviewResponse {
    generated_at: String,
    counts: OverviewCounts,
    total_spend_usd: f64,
    spend: OverviewSpendDto,
    running_now: Vec<RunningNowDto>,
    needs_move: Vec<ActionItemDto>,
    paused_items: Vec<ActionItemDto>,
    /// Additive alias of `paused_items` (MAMBO-8163-02-F2 payload shape).
    paused: Vec<ActionItemDto>,
    /// Additive paginated run rows (programs + standalone attempts).
    runs: Vec<RunRowDto>,
    /// Pre-pagination, post-dedupe count of the rows matching the query.
    total_matching: usize,
    /// `offset + runs.len() < total_matching`.
    has_more: bool,
    programs: Vec<ProgramEntryDto>,
    standalone: Vec<StandaloneEntryDto>,
}

/// `?scope=recent|all` (MAMBO-8163-02-F2): `recent` is the default
/// 24-hour window; `all` covers full history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OverviewScope {
    Recent,
    All,
}

/// Parsed `/api/overview` query bounds (MAMBO-8163-02-F2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OverviewQuery {
    pub(crate) scope: OverviewScope,
    pub(crate) limit: usize,
    pub(crate) offset: usize,
}

/// One paginated run row in the additive `runs` array. Supersession and
/// duration are computed from the read model, never stored.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RunRowDto {
    request_id: String,
    workflow_type: String,
    ticket_name: String,
    ticket_path: String,
    epic: Option<String>,
    program_id: Option<String>,
    status: String,
    status_label: String,
    superseded: bool,
    prior_attempts: usize,
    ticket_summary: Option<String>,
    duration: Option<i64>,
    created_at: String,
    last_activity_at: String,
    spent_usd: f64,
}

/// The daily-spend fields of `/api/overview` (MAMBO-8163-02). Database
/// spend fields are `null` when the daily-spend ledger is unavailable,
/// never fabricated as `0`; the ceiling is parsed independently from the
/// mounted routing table, so a missing table never hides it.
#[derive(Debug, Serialize)]
pub(crate) struct OverviewSpendDto {
    today_attributed_usd: Option<f64>,
    today_reserved_usd: Option<f64>,
    all_time_usd: Option<f64>,
    daily_ceiling_usd: Option<f64>,
}

#[derive(Debug, Serialize)]
struct OverviewCounts {
    total_entry_points: usize,
    active: usize,
    running_now: usize,
    needs_move: usize,
    paused: usize,
    completed: usize,
    failed: usize,
    active_lanes: usize,
}

#[derive(Debug, Clone, Serialize)]
struct ActionItemDto {
    kind: String,
    title: String,
    subtitle: String,
    program_id: Option<String>,
    request_id: String,
    member_id: Option<String>,
    command: String,
    age: String,
}

#[derive(Debug, Clone, Serialize)]
struct ActiveMemberPillDto {
    member_id: String,
    position: String,
    live_stage: Option<String>,
    calls: i64,
    model: Option<String>,
}

/// One genuinely executing run — the overview's Running-now rail
/// (MAMBO-4755-01). Only runs in flight with a live stage signal (an open
/// stage operation or a fresh heartbeat) are ever emitted, newest
/// activity first.
#[derive(Debug, Serialize)]
pub(crate) struct RunningNowDto {
    request_id: String,
    parent_request_id: Option<String>,
    ticket_name: String,
    slice_id: Option<String>,
    slice_title: Option<String>,
    slice_index: Option<usize>,
    slice_total: Option<usize>,
    stage_name: Option<String>,
    stage_id: Option<String>,
    runtime: String,
    container_name: Option<String>,
    proxy_container_name: Option<String>,
    latest_activity: Option<String>,
    attempt: Option<i64>,
    duration: String,
    heartbeat_state: Option<String>,
    last_beat_age: Option<String>,
    calls: i64,
    cost_usd: f64,
    transcript_url: Option<String>,
    detail_url: String,
}

#[derive(Debug, Clone, Serialize)]
struct ProgramEntryDto {
    program_id: String,
    ticket_name: String,
    ticket_path: String,
    superseded: bool,
    prior_attempts: usize,
    ticket_summary: Option<String>,
    duration: Option<i64>,
    purpose: String,
    status: String,
    status_label: String,
    member_total: usize,
    member_merged: usize,
    member_active: usize,
    member_escalated: usize,
    member_queued: usize,
    paused: bool,
    spent_usd: f64,
    total_spend_usd: f64,
    slice_progress: SliceProgressDto,
    envelope_budget_usd: f64,
    age: String,
    last_activity_at: String,
    active_members: Vec<ActiveMemberPillDto>,
    board_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
struct StandaloneEntryDto {
    request_id: String,
    short_id: String,
    ticket_name: String,
    ticket_path: String,
    superseded: bool,
    prior_attempts: usize,
    ticket_summary: Option<String>,
    duration: Option<i64>,
    risk_tier: String,
    queue: String,
    sub_status: String,
    status: String,
    status_label: String,
    live_stage: Option<String>,
    live_calls: i64,
    live: Option<LiveStageDto>,
    child_count: usize,
    spent_usd: f64,
    total_spend_usd: f64,
    slices: Vec<PlanSliceDto>,
    slice_progress: SliceProgressDto,
    age: String,
    last_activity_at: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct ProgramDetailResponse {
    generated_at: String,
    program_id: String,
    ticket_name: String,
    purpose: String,
    status: String,
    status_label: String,
    paused: bool,
    spent_usd: f64,
    envelope_budget_usd: f64,
    edges: Vec<DagEdgeDto>,
    planning_generations: Vec<PlanningGenDto>,
    members: Vec<MemberDetailDto>,
    board_error: Option<String>,
}

#[derive(Debug, Serialize)]
struct DagEdgeDto {
    from: String,
    to: String,
}

#[derive(Debug, Serialize)]
struct PlanningGenDto {
    run_key: String,
    label: String,
    workflow: String,
    status: String,
    step: String,
    age: String,
}

#[derive(Debug, Clone, Serialize)]
struct LiveStageDto {
    stage_name: String,
    stage_id: Option<String>,
    attempt: i64,
    calls: i64,
    cost_usd: f64,
    model: Option<String>,
    state: String,
    last_beat_age: String,
    elapsed: String,
}

#[derive(Debug, Serialize)]
struct StagePillDto {
    name: String,
    status: String,
    attempts: u64,
    duration_s: i64,
}

#[derive(Debug, Serialize)]
struct SliceSummaryDto {
    index: usize,
    request_id: String,
    short_id: String,
    queue: String,
    sub_status: String,
    outcome_status: String,
    stages: Vec<StagePillDto>,
    live_stage: Option<LiveStageDto>,
    spent_usd: f64,
    age: String,
}

#[derive(Debug, Serialize)]
struct PriorTakeDto {
    attempt: u32,
    planning_request_id: String,
    short_id: String,
    state: String,
}

/// One ordered plan slice (MAMBO-4755-01): a `# <MEMBER-ID>: <title>`
/// member heading from the plan's `tickets` stage artifact, linked to the
/// child execution that ran it. A slice with no child yet reads `pending`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct PlanSliceDto {
    index: usize,
    slice_id: String,
    title: String,
    status: String,
    request_id: Option<String>,
    short_id: Option<String>,
    stage: Option<String>,
    heartbeat_state: Option<String>,
    heartbeat_age: Option<String>,
    duration: String,
    spent_usd: f64,
    transcript_url: Option<String>,
}

/// Rolled-up progress over a plan's ordered slices: how many finished, how
/// many are planned, and which slice is executing right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct SliceProgressDto {
    completed: usize,
    total: usize,
    current_slice_id: Option<String>,
    current_stage: Option<String>,
    current_duration: Option<String>,
    current_heartbeat_age: Option<String>,
}

impl SliceProgressDto {
    fn empty() -> Self {
        Self {
            completed: 0,
            total: 0,
            current_slice_id: None,
            current_stage: None,
            current_duration: None,
            current_heartbeat_age: None,
        }
    }
}

#[derive(Debug, Serialize)]
struct MemberDetailDto {
    member_id: String,
    title: String,
    position: String,
    position_label: String,
    status_tone: String,
    stuck: bool,
    attempt: Option<u32>,
    planning_request_id: Option<String>,
    execution_request_id: Option<String>,
    blocked_on: Vec<String>,
    depends_on: Vec<String>,
    budget_usd: f64,
    spent_usd: f64,
    last_activity_age: String,
    waiting_kind: String,
    waiting_text: String,
    waiting_action: Option<String>,
    live_stage: Option<LiveStageDto>,
    slices: Vec<SliceSummaryDto>,
    prior_takes: Vec<PriorTakeDto>,
}

#[derive(Debug, Serialize)]
pub(crate) struct RunInspectorResponse {
    generated_at: String,
    request_id: String,
    short_id: String,
    workflow_type: String,
    ticket_name: String,
    ticket_path: String,
    risk_tier: String,
    queue: String,
    sub_status: String,
    parent_request_id: Option<String>,
    slice_id: Option<String>,
    slice_index: Option<usize>,
    slice_total: Option<usize>,
    age: String,
    duration: String,
    spend: RunSpendDto,
    total_spend_usd: f64,
    slices: Vec<PlanSliceDto>,
    slice_progress: SliceProgressDto,
    stages: Vec<InspectorStageDto>,
    escalation: Option<EscalationDto>,
    children: Vec<SliceSummaryDto>,
    artifacts: Vec<ArtifactLinkDto>,
    events: Vec<TimelineEventDto>,
    detail_url: String,
}

#[derive(Debug, Serialize)]
struct RunSpendDto {
    cost_usd: f64,
    input_tokens: i64,
    cached_input_tokens: i64,
    output_tokens: i64,
    invocations: i64,
}

#[derive(Debug, Serialize)]
struct InspectorStageDto {
    stage_name: String,
    stage_id: Option<String>,
    attempt: i64,
    status: String,
    verdict: Option<String>,
    duration: String,
    calls: i64,
    cost_usd: f64,
    model: Option<String>,
    heartbeat_state: Option<String>,
    last_beat_age: Option<String>,
    transcript_url: Option<String>,
    transcript_chunks: i64,
    defects: Vec<String>,
}

#[derive(Debug, Serialize)]
struct EscalationDto {
    gate: String,
    iterations: u32,
    defects: Vec<String>,
    ruling: Option<String>,
    resolve_command: String,
}

#[derive(Debug, Serialize)]
struct ArtifactLinkDto {
    label: String,
    digest: String,
    short_digest: String,
    url: String,
}

#[derive(Debug, Serialize)]
struct TimelineEventDto {
    kind: String,
    recorded_at: String,
    age: String,
    summary: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct TranscriptTailResponse {
    request_id: String,
    stage_id: String,
    stage_name: String,
    attempt: i64,
    open: bool,
    /// MAMBO-8163-02-F3: the stage's terminal marker (`stage_closed`), and
    /// the cursor the next request polls with (`next_seq`).
    stage_closed: bool,
    total_chunks: i64,
    next_seq: Option<i64>,
    /// MAMBO-8163-02-F3: `"engine"` for planning stages, `"sandbox"` for
    /// execution stages, with the deterministic container identity
    /// derived from `crates/sandbox/src/names.rs`.
    runtime: String,
    container_name: String,
    proxy_container_name: Option<String>,
    chunks: Vec<TranscriptChunkDto>,
    /// The same chunks pre-classified for display, so the client toggles
    /// clean/raw without re-parsing JSONL.
    lines: Vec<TranscriptLineDto>,
    full_url: String,
}

#[derive(Debug, Serialize)]
struct TranscriptChunkDto {
    seq: i64,
    content: String,
}

#[derive(Debug, Serialize)]
struct TranscriptLineDto {
    seq: i64,
    kind: String,
    text: String,
}

/// The transcript route's optional cursor (`?after_seq=<i64>`). The raw
/// value is parsed before any database access so a malformed cursor is a
/// 400, never an absent cursor.
#[derive(Debug, Deserialize)]
pub(crate) struct TranscriptQuery {
    after_seq: Option<String>,
}

#[derive(Debug, Serialize)]
struct ApiError {
    error: String,
}

fn json_error(status: StatusCode, message: impl Into<String>) -> Response {
    (
        status,
        Json(ApiError {
            error: message.into(),
        }),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

async fn fetch_evidence_newest(
    pool: &PgPool,
    ids: &[String],
) -> Result<HashMap<String, DateTime<Utc>>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(EVIDENCE_NEWEST_SQL)
        .bind(ids)
        .fetch_all(pool)
        .await?;
    let mut map = HashMap::new();
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let us: i64 = row.try_get("newest_us")?;
        if let Some(at) = DateTime::from_timestamp_micros(us) {
            map.insert(request_id, at);
        }
    }
    Ok(map)
}

async fn fetch_spend(pool: &PgPool, ids: &[String]) -> Result<HashMap<String, f64>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(SPEND_SQL).bind(ids).fetch_all(pool).await?;
    let mut map = HashMap::new();
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let cost_usd: f64 = row.try_get("cost_usd")?;
        map.insert(request_id, cost_usd);
    }
    Ok(map)
}

async fn fetch_planning_generations(
    pool: &PgPool,
    program_id: &str,
    now: DateTime<Utc>,
) -> Result<Vec<PlanningGenDto>, sqlx::Error> {
    let rows = sqlx::query(PLANNING_SQL)
        .bind(program_id)
        .fetch_all(pool)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let run_key: String = row.try_get("run_key")?;
        let workflow: String = row.try_get("workflow")?;
        let status: String = row.try_get("status")?;
        let step: String = row.try_get("step")?;
        let us: i64 = row.try_get("updated_us")?;
        let age = DateTime::from_timestamp_micros(us)
            .map_or_else(String::new, |at| relative_age(now, at));
        out.push(PlanningGenDto {
            label: program_generation_label(&run_key, program_id),
            run_key,
            workflow,
            status,
            step,
            age,
        });
    }
    Ok(out)
}

fn format_duration_secs(secs: i64) -> String {
    let s = secs.max(0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    }
}

fn position_tone(position: &BoardPosition, stuck: bool) -> &'static str {
    if stuck {
        return "danger";
    }
    match position {
        BoardPosition::Merged { .. } => "done",
        BoardPosition::Building { .. }
        | BoardPosition::Planning
        | BoardPosition::Dispatched
        | BoardPosition::ExecutionQueued { .. }
        | BoardPosition::RetryQueued { .. } => "active",
        BoardPosition::PlanApproval
        | BoardPosition::AwaitingPublish { .. }
        | BoardPosition::GateHeld { .. }
        | BoardPosition::AwaitingMerge { .. } => "attention",
        BoardPosition::Escalated { .. } | BoardPosition::RetryExhausted { .. } => "danger",
        BoardPosition::Queued { .. } => "muted",
    }
}

fn waiting_details(
    row: &BoardRow,
    paused: bool,
    program_id: Uuid,
) -> (String, String, Option<String>) {
    let planning = row
        .planning_request_id
        .map_or_else(|| "<planning-id>".to_owned(), |id| id.to_string());
    let execution = row
        .execution_request_id
        .map_or_else(|| "<execution-id>".to_owned(), |id| id.to_string());

    if paused
        && (row.position.is_machine_running()
            || matches!(row.position, BoardPosition::Queued { .. }))
    {
        return (
            "human".to_owned(),
            "Program paused".to_owned(),
            Some(format!("mambo program resume {program_id}")),
        );
    }

    match &row.position {
        BoardPosition::Queued { ready: true } => (
            "machine".to_owned(),
            "Ready — awaiting next open worker lane".to_owned(),
            None,
        ),
        BoardPosition::Queued { ready: false } => (
            "machine".to_owned(),
            format!("Blocked on {}", row.blocked_on.join(", ")),
            None,
        ),
        BoardPosition::Dispatched => (
            "machine".to_owned(),
            "Submitting member plan".to_owned(),
            None,
        ),
        BoardPosition::Planning => (
            "machine".to_owned(),
            "Planning agent decomposing ticket".to_owned(),
            None,
        ),
        BoardPosition::PlanApproval => (
            "human".to_owned(),
            "Awaiting human plan approval".to_owned(),
            Some(format!(
                "mambo approve plan {planning} --approver operator/mario-guerra"
            )),
        ),
        BoardPosition::ExecutionQueued { next_ticket, .. } => (
            "machine".to_owned(),
            format!("Dispatching {next_ticket}"),
            None,
        ),
        BoardPosition::Building {
            execution_request_id,
        } => (
            "machine".to_owned(),
            format!(
                "Executing slice {}",
                short_request_id(&execution_request_id.to_string())
            ),
            None,
        ),
        BoardPosition::Escalated {
            gate,
            disposition,
            resolve_request_id,
        } => match disposition {
            EscalationDisposition::Unresolved => (
                "human".to_owned(),
                format!("Escalated at {gate}"),
                Some(format!(
                    "mambo escalation resolve {resolve_request_id} --decision accept|reject --author operator/mario-guerra --reason \"...\""
                )),
            ),
            EscalationDisposition::Accepted => (
                "human".to_owned(),
                format!("Escalation accepted ({gate}) — approve plan"),
                Some(format!(
                    "mambo approve plan {planning} --approver operator/mario-guerra --resolve-escalation"
                )),
            ),
            EscalationDisposition::Rejected => (
                "human".to_owned(),
                format!("Escalation rejected ({gate}) — retry execution"),
                Some(format!("mambo execute {planning} --retry")),
            ),
        },
        BoardPosition::AwaitingPublish {
            execution_request_id,
        } => (
            "human".to_owned(),
            "Accepted — awaiting publication".to_owned(),
            Some(format!(
                "MAMBO_LOCAL_PUBLISH_REPO=\"$PWD\" mambo publish {execution_request_id}"
            )),
        ),
        BoardPosition::GateHeld { gate, .. } => (
            "human".to_owned(),
            format!("Published — held at gate {gate}"),
            Some(format!(
                "mambo approve gate {planning} --approver operator/mario-guerra"
            )),
        ),
        BoardPosition::AwaitingMerge { .. } => (
            "human".to_owned(),
            "Published — awaiting merge".to_owned(),
            Some(format!(
                "MAMBO_LOCAL_PUBLISH_REPO=\"$PWD\" mambo merge {execution}"
            )),
        ),
        BoardPosition::RetryQueued { next_attempt } => (
            "machine".to_owned(),
            format!("Retry queued (attempt {next_attempt})"),
            None,
        ),
        BoardPosition::RetryExhausted { attempts } => (
            "human".to_owned(),
            format!("Retry budget exhausted ({attempts} attempts)"),
            Some(format!(
                "mambo escalation resolve {program_id} --decision reject --author operator/mario-guerra --reason \"...\""
            )),
        ),
        BoardPosition::Merged { commit } => {
            let text = match commit {
                Some(sha) => format!("Merged ({})", &sha[..sha.len().min(7)]),
                None => "Merged".to_owned(),
            };
            ("done".to_owned(), text, None)
        }
    }
}

/// Reads the orphan threshold from the environment; the pure parser and
/// default live in `heartbeat` so the handler layer carries only this thin
/// `std::env::var` wrapper.
fn orphan_threshold_secs() -> u64 {
    let raw = std::env::var(heartbeat::ORPHAN_THRESHOLD_ENV).ok();
    heartbeat::orphan_threshold_secs(raw.as_deref())
}

/// The newest heartbeat row for a run, by `last_recorded_at`.
fn newest_heartbeat(beats: Option<&Vec<StageHeartbeat>>) -> Option<&StageHeartbeat> {
    beats.and_then(|list| list.iter().max_by_key(|beat| beat.last_recorded_at))
}

/// The newest still-open stage operation for a run.
fn unclosed_operation(ops: Option<&Vec<StageOperation>>) -> Option<&StageOperation> {
    ops.and_then(|list| list.iter().rev().find(|op| !op.completed))
}

/// Classifies one unclosed stage through the pure liveness seam:
/// `last_signal = max(dispatched_at, newest_beat.last_recorded_at)`, live
/// iff `now - last_signal <= orphan_threshold_secs`. Zero-call `Starting`
/// stages stay live through `dispatched_at`.
fn classify_open_stage(
    op: &StageOperation,
    newest_beat: Option<&StageHeartbeat>,
    now: DateTime<Utc>,
    orphan_threshold_secs: u64,
) -> heartbeat::Liveness {
    let last_signal = heartbeat::compute_last_signal(
        Some(op.dispatched_at),
        newest_beat.map(|beat| beat.last_recorded_at),
    );
    heartbeat::classify_liveness(last_signal, now, orphan_threshold_secs)
}

/// Liveness classification for a run's unclosed stage (if any): `None`
/// when no stage operation is open.
fn open_stage_liveness(
    ops: Option<&Vec<StageOperation>>,
    beats: Option<&Vec<StageHeartbeat>>,
    now: DateTime<Utc>,
    orphan_threshold_secs: u64,
) -> Option<heartbeat::Liveness> {
    unclosed_operation(ops)
        .map(|op| classify_open_stage(op, newest_heartbeat(beats), now, orphan_threshold_secs))
}

/// The newest liveness signal for a run: `max(dispatched_at, newest
/// heartbeat)` when a stage operation is open, else the newest heartbeat
/// instant, else `None` (never a fabricated signal).
fn live_last_signal(
    ops: Option<&Vec<StageOperation>>,
    beats: Option<&Vec<StageHeartbeat>>,
) -> Option<DateTime<Utc>> {
    let newest_beat = newest_heartbeat(beats).map(|beat| beat.last_recorded_at);
    match unclosed_operation(ops) {
        Some(op) => heartbeat::compute_last_signal(Some(op.dispatched_at), newest_beat),
        None => newest_beat,
    }
}

fn build_live_stage(
    ops: Option<&Vec<StageOperation>>,
    beats: Option<&Vec<StageHeartbeat>>,
    now: DateTime<Utc>,
    orphan_threshold_secs: u64,
) -> Option<LiveStageDto> {
    // Prefer an open stage operation; otherwise fall back to the newest heartbeat
    // if it occurred recently (within 15 minutes).
    let open_op = unclosed_operation(ops);
    let newest_beat = newest_heartbeat(beats);

    if let Some(op) = open_op {
        if classify_open_stage(op, newest_beat, now, orphan_threshold_secs)
            == heartbeat::Liveness::Orphaned
        {
            return None;
        }
        let elapsed_s = (now - op.dispatched_at).num_seconds().max(0);
        let beat = newest_beat;
        let state = match heartbeat::classify(now, beat.map(|b| b.last_recorded_at)) {
            HeartbeatState::Starting => "starting",
            HeartbeatState::Active => "active",
            HeartbeatState::Stalled => "stalled",
        };
        return Some(LiveStageDto {
            stage_name: op.stage_name.clone(),
            stage_id: beat.map(|b| b.stage_id.clone()),
            attempt: op.attempt,
            calls: beat.map_or(0, |b| b.calls),
            cost_usd: beat.map_or(0.0, |b| b.cost_usd),
            model: beat.map(|b| b.model.clone()),
            state: state.to_owned(),
            last_beat_age: beat.map_or_else(
                || "starting".to_owned(),
                |b| relative_age(now, b.last_recorded_at),
            ),
            elapsed: format_duration_secs(elapsed_s),
        });
    }

    if let Some(beat) = newest_beat
        && (now - beat.last_recorded_at).num_seconds() < 900
    {
        let state = match heartbeat::classify(now, Some(beat.last_recorded_at)) {
            HeartbeatState::Starting => "starting",
            HeartbeatState::Active => "active",
            HeartbeatState::Stalled => "stalled",
        };
        return Some(LiveStageDto {
            stage_name: "agent".to_owned(),
            stage_id: Some(beat.stage_id.clone()),
            attempt: 1,
            calls: beat.calls,
            cost_usd: beat.cost_usd,
            model: Some(beat.model.clone()),
            state: state.to_owned(),
            last_beat_age: relative_age(now, beat.last_recorded_at),
            elapsed: relative_age(now, beat.last_recorded_at),
        });
    }

    None
}

// ---------------------------------------------------------------------------
// MAMBO-8163-02 pure helper seams (ceiling, summary, duration, spend probe)
// ---------------------------------------------------------------------------

/// Collapses arbitrary text to one line of at most
/// [`SUMMARY_MAX_CHARS`] characters, truncated on a UTF-8 character
/// boundary. Used for operator-facing one-line summaries.
fn truncate_summary(s: &str) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let truncated: String = collapsed.chars().take(SUMMARY_MAX_CHARS).collect();
    truncated.trim_end().to_owned()
}

/// The four fixed raw-prompt boilerplate prefixes that may precede an
/// operator-facing title (MAMBO-8163-02-F2). Longest-first so the
/// `for epic` variants win over their shorter ancestors.
const BOILERPLATE_PREFIXES: [&str; 4] = [
    "Produce a Product Requirements Document for epic",
    "Produce a Product Requirements Document",
    "Produce a PRD for epic",
    "Produce a PRD",
];

/// Strips one of the four fixed boilerplate prefixes ONLY when it is
/// immediately followed by `:` or an em dash (`—`), returning the remainder;
/// a prefix not followed by one of those separators is left intact.
fn strip_boilerplate_prefix(text: &str) -> &str {
    let trimmed = text.trim_start();
    for prefix in BOILERPLATE_PREFIXES {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let rest = rest.trim_start();
            if let Some(after) = rest.strip_prefix(':').or_else(|| rest.strip_prefix('—')) {
                return after.trim_start();
            }
        }
    }
    trimmed
}

/// The first `**Summary:** <text>` line's text, when present and non-empty.
fn summary_marker_line(doc: &str) -> Option<&str> {
    for line in doc.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("**Summary:**") {
            let candidate = rest.trim();
            if !candidate.is_empty() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The title suffix of an H1 `# <ID> — <title>` line, when present.
fn h1_title_suffix(doc: &str) -> Option<&str> {
    for line in doc.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("# ") {
            return rest
                .split_once('—')
                .map(|(_, title)| title.trim())
                .filter(|title| !title.is_empty());
        }
    }
    None
}

/// Splits a paragraph into sentences on `.`/`!`/`?` followed by whitespace
/// or end of text; the terminal punctuation stays on the sentence.
fn split_sentences(text: &str) -> Vec<&str> {
    let trimmed = text.trim();
    let mut sentences = Vec::new();
    let mut start = 0usize;
    let mut chars = trimmed.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        if matches!(ch, '.' | '!' | '?') {
            let next = chars.peek().map(|(_, next)| *next);
            if next.is_none_or(char::is_whitespace) {
                let end = index + ch.len_utf8();
                let sentence = trimmed[start..end].trim();
                if !sentence.is_empty() {
                    sentences.push(sentence);
                }
                start = end;
            }
        }
    }
    let tail = trimmed[start..].trim();
    if !tail.is_empty() {
        sentences.push(tail);
    }
    sentences
}

/// The first sentence of the `## 1. Why` section that still carries text
/// after stripping a boilerplate prefix.
fn first_why_sentence(doc: &str) -> Option<String> {
    let mut lines = doc.lines();
    let mut found = false;
    let mut paragraph = String::new();
    for line in lines.by_ref() {
        let trimmed = line.trim();
        let is_why_heading = trimmed.strip_prefix("## 1. Why").is_some_and(|rest| {
            rest.is_empty()
                || rest.starts_with(char::is_whitespace)
                || rest.starts_with(':')
                || rest.starts_with('—')
        });
        if is_why_heading {
            found = true;
            break;
        }
    }
    if !found {
        return None;
    }
    for line in lines {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            break;
        }
        if !trimmed.is_empty() {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(trimmed);
        }
    }
    for sentence in split_sentences(&paragraph) {
        let stripped = strip_boilerplate_prefix(sentence).trim();
        if !stripped.is_empty() {
            return Some(stripped.to_owned());
        }
    }
    None
}

/// Normalizes one candidate summary: strips only a followed boilerplate
/// prefix, collapses to one line, and caps at 140 characters.
fn finish_summary_candidate(text: &str) -> Option<String> {
    let summary = truncate_summary(strip_boilerplate_prefix(text));
    (!summary.is_empty()).then_some(summary)
}

/// Extracts an operator-facing ticket summary from CAS document text,
/// with the ratified manifest title as the tier-2 fallback
/// (MAMBO-8163-02-F2):
/// `**Summary:**` → H1 suffix / manifest title → first non-boilerplate
/// sentence of `## 1. Why` → `None`.
fn ticket_summary_from_doc(doc: Option<&str>, manifest_title: Option<&str>) -> Option<String> {
    if let Some(doc) = doc {
        if let Some(line) = summary_marker_line(doc)
            && let Some(summary) = finish_summary_candidate(line)
        {
            return Some(summary);
        }
        if let Some(h1) = h1_title_suffix(doc)
            && let Some(summary) = finish_summary_candidate(h1)
        {
            return Some(summary);
        }
    }
    if let Some(title) = manifest_title
        && let Some(summary) = finish_summary_candidate(title)
    {
        return Some(summary);
    }
    if let Some(doc) = doc
        && let Some(sentence) = first_why_sentence(doc)
        && let Some(summary) = finish_summary_candidate(&sentence)
    {
        return Some(summary);
    }
    None
}

/// The runtime vocabulary for a live stage: execution stages run in the
/// sandbox (`sandbox`), every planning stage in the engine (`engine`).
/// The stage-name classification is the transcript module's single
/// vocabulary (`transcript::runtime_for_stage`, MAMBO-8163-02-F3).
fn stage_runtime(workflow_type: &str, stage_name: &str) -> &'static str {
    if workflow_type == "execute" {
        transcript::StageRuntime::Sandbox.as_str()
    } else {
        transcript::runtime_for_stage(stage_name).as_str()
    }
}

/// Deterministic container identity mirroring
/// `crates/sandbox/src/names.rs` (MAMBO-8163-02-F2): sandbox stages carry
/// `mambo-plane-a-{request_id}-{stage_id}` plus the proxy twin; engine
/// stages report the model-gateway container and no proxy.
fn container_identity(
    request_id: &str,
    stage_id: Option<&str>,
    runtime: &str,
) -> (Option<String>, Option<String>) {
    if runtime == SANDBOX_RUNTIME {
        match stage_id.filter(|stage_id| !stage_id.is_empty()) {
            Some(stage_id) => {
                let suffix = format!("{request_id}-{stage_id}");
                (
                    Some(format!("mambo-plane-a-{suffix}")),
                    Some(format!("mambo-plane-a-proxy-{suffix}")),
                )
            }
            None => (None, None),
        }
    } else {
        (Some(ENGINE_CONTAINER_NAME.to_owned()), None)
    }
}

/// Total run duration in whole seconds from its ordered stage facts,
/// summing each stage's F1 [`stage_duration`]. No known positive interval
/// (including all-equal timestamps with no positive successor) ⇒ `None`.
fn run_duration(facts: &[StageFact]) -> Option<i64> {
    let mut total = 0i64;
    let mut known = false;
    for (index, fact) in facts.iter().enumerate() {
        let next_started_at = facts.get(index + 1).map(|next| next.started_at);
        if let Some(seconds) = stage_duration(fact.started_at, fact.ended_at, next_started_at) {
            total += seconds;
            known = true;
        }
    }
    known.then_some(total)
}

/// One overview attempt's identity inputs for the batched CAS summary read.
#[derive(Debug, Clone)]
struct SummaryTarget {
    request_id: String,
    ticket_path: String,
    ticket_name: String,
}

/// The newest evidence envelope per run, for the whole listing in one
/// batched query (never per run). Every record's bytes are kept newest
/// first so the same rows feed run durations (newest envelope's stages)
/// and the admission / authority measures that point at CAS documents.
/// Any read failure degrades to no envelopes, never an overview failure.
async fn load_overview_envelopes(
    pool: &PgPool,
    request_ids: &[String],
) -> HashMap<String, Vec<Vec<u8>>> {
    let mut envelopes: HashMap<String, Vec<Vec<u8>>> = HashMap::new();
    if request_ids.is_empty() {
        return envelopes;
    }
    let rows = match sqlx::query(OVERVIEW_ENVELOPES_SQL)
        .bind(request_ids)
        .fetch_all(pool)
        .await
    {
        Ok(rows) => rows,
        Err(_) => return envelopes,
    };
    for row in &rows {
        let Ok(request_id) = row.try_get::<String, _>("request_id") else {
            continue;
        };
        let Ok(envelope) = row.try_get::<Vec<u8>, _>("envelope") else {
            continue;
        };
        envelopes.entry(request_id).or_default().push(envelope);
    }
    envelopes
}

/// One overview run's duration from its newest stored envelope (the first
/// column of the batched envelope read). Runs with no envelope are absent
/// here and render `null`.
fn run_durations_from_envelopes(
    envelopes: &HashMap<String, Vec<Vec<u8>>>,
) -> HashMap<String, Option<i64>> {
    envelopes
        .iter()
        .filter_map(|(request_id, records)| {
            let newest = records.first()?;
            Some((
                request_id.clone(),
                run_duration(&stage_facts_from_envelope(newest)),
            ))
        })
        .collect()
}

/// Tolerant stage-fact decode mirroring the `runs` listing reader: a plain
/// JSON walk over `stages[]` so every schema generation contributes facts,
/// skipping entries missing a name, verdict, or timestamp pair. Lives here
/// because the overview's single envelope read also harvests the
/// admission / authority measures (one round trip instead of two).
fn stage_facts_from_envelope(bytes: &[u8]) -> Vec<StageFact> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    let Some(stages) = value.get("stages").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    stages
        .iter()
        .filter_map(|stage| {
            let name = stage.get("name")?.as_str()?.to_owned();
            let verdict = stage.get("verdict")?.as_str()?.to_owned();
            let attempts = stage
                .get("attempts")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1);
            let started_at = parse_stage_timestamp(stage.get("started_at")?)?;
            let ended_at = parse_stage_timestamp(stage.get("ended_at")?)?;
            Some(StageFact {
                name,
                verdict,
                attempts,
                started_at,
                ended_at,
            })
        })
        .collect()
}

/// RFC 3339 → UTC, or `None` on any malformation (tolerance, not error).
fn parse_stage_timestamp(value: &serde_json::Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|parsed| parsed.with_timezone(&Utc))
}

/// Batched ticket summaries from CAS documents (≤ 256 KiB per read) plus
/// ratified program-authority manifest titles. The admission / authority
/// measures are harvested from the already-fetched envelopes, so the only
/// possible read here is the one batched, bounded artifact query. Never
/// reads the ticket tree on container disk. Any read failure degrades to
/// `None` summaries, never an overview failure.
async fn load_ticket_summaries(
    pool: &PgPool,
    targets: &[SummaryTarget],
    envelopes: &HashMap<String, Vec<Vec<u8>>>,
) -> HashMap<String, Option<String>> {
    let mut summaries = HashMap::new();
    if targets.is_empty() {
        return summaries;
    }
    let mut ticket_digests: HashMap<String, String> = HashMap::new();
    let mut authority_digests: HashMap<String, String> = HashMap::new();
    for target in targets {
        let Some(records) = envelopes.get(&target.request_id) else {
            continue;
        };
        for envelope in records {
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(envelope) else {
                continue;
            };
            let Some(measures) = value
                .get("outcome")
                .and_then(|outcome| outcome.get("measures"))
                .and_then(serde_json::Value::as_array)
            else {
                continue;
            };
            for measure in measures {
                let Some(text) = measure.as_str() else {
                    continue;
                };
                if let Some(digest) = text.strip_prefix("admission.ticket_digest=")
                    && is_artifact_digest(digest)
                {
                    ticket_digests
                        .entry(target.request_id.clone())
                        .or_insert_with(|| digest.to_owned());
                }
                if let Some(digest) = text.strip_prefix(
                    orchestration::program_authority::PROGRAM_AUTHORITY_MEASURE_PREFIX,
                ) && is_artifact_digest(digest)
                {
                    authority_digests
                        .entry(target.request_id.clone())
                        .or_insert_with(|| digest.to_owned());
                }
            }
        }
    }

    let mut digests: Vec<String> = ticket_digests.values().cloned().collect();
    digests.extend(authority_digests.values().cloned());
    digests.sort();
    digests.dedup();
    let mut documents: HashMap<String, String> = HashMap::new();
    if !digests.is_empty()
        && let Ok(rows) = sqlx::query(BOUNDED_ARTIFACTS_SQL)
            .bind(&digests)
            .bind(MAX_TICKET_SUMMARY_BYTES)
            .fetch_all(pool)
            .await
    {
        for row in &rows {
            let Ok(digest) = row.try_get::<String, _>("digest") else {
                continue;
            };
            let Ok(content) = row.try_get::<Vec<u8>, _>("content") else {
                continue;
            };
            if let Ok(text) = String::from_utf8(content) {
                documents.insert(digest, text);
            }
        }
    }

    let mut manifest_titles: HashMap<String, String> = HashMap::new();
    for digest in authority_digests.values() {
        let Some(text) = documents.get(digest) else {
            continue;
        };
        let Ok(authority) =
            serde_json::from_str::<orchestration::program_authority::ProgramAuthority>(text)
        else {
            continue;
        };
        for member in &authority.members {
            let title = truncate_summary(&member.title);
            if title.is_empty() {
                continue;
            }
            manifest_titles.insert(member.path.clone(), title.clone());
            manifest_titles.insert(member.id.clone(), title.clone());
            if let Some(stem) = StdPath::new(&member.path)
                .file_stem()
                .and_then(|stem| stem.to_str())
            {
                manifest_titles.insert(stem.to_owned(), title);
            }
        }
    }

    for target in targets {
        let doc = ticket_digests
            .get(&target.request_id)
            .and_then(|digest| documents.get(digest))
            .map(String::as_str);
        let stem = StdPath::new(&target.ticket_path)
            .file_stem()
            .and_then(|stem| stem.to_str());
        let manifest_title = manifest_titles
            .get(&target.ticket_path)
            .or_else(|| manifest_titles.get(&target.ticket_name))
            .or_else(|| stem.and_then(|stem| manifest_titles.get(stem)))
            .map(String::as_str);
        summaries.insert(
            target.request_id.clone(),
            ticket_summary_from_doc(doc, manifest_title),
        );
    }
    summaries
}

/// Strips a TOML trailing `#` comment outside quoted strings.
fn strip_toml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (index, ch) in line.char_indices() {
        match ch {
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_single && !in_double => return &line[..index],
            _ => {}
        }
    }
    line
}

/// Strips one pair of matching optional TOML quotes from a value.
fn unquote_toml_value(value: &str) -> &str {
    let trimmed = value.trim();
    for quote in ['"', '\''] {
        if trimmed.len() >= 2 && trimmed.starts_with(quote) && trimmed.ends_with(quote) {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}

/// Whether a comment-stripped, trimmed TOML line opens the
/// `[daily_ceiling]` table.
fn is_daily_ceiling_header(line: &str) -> bool {
    line.strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .is_some_and(|inner| inner.trim() == "daily_ceiling")
}

/// Parses `[daily_ceiling]` → first `usd = <value>` before the next `[`
/// table with a zero-dependency stdlib reader (MAMBO-8163-02). Trailing
/// comments and optional quotes are stripped; non-finite and negative
/// values are rejected, while `usd = 0` is `Some(0.0)` (distinct from an
/// absent or malformed value).
fn parse_daily_ceiling_usd(toml_text: &str) -> Option<f64> {
    let mut in_section = false;
    for raw_line in toml_text.lines() {
        let line = strip_toml_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            if in_section {
                return None;
            }
            in_section = is_daily_ceiling_header(line);
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim() != "usd" {
            continue;
        }
        let parsed = unquote_toml_value(value).parse::<f64>().ok()?;
        if !parsed.is_finite() || parsed < 0.0 {
            return None;
        }
        return Some(if parsed == 0.0 { 0.0 } else { parsed });
    }
    None
}

/// Resolves `MAMBO_ROUTING_TABLE_PATH`: blank or unset falls back to
/// `config/routing.v2.toml`; the returned path is never empty.
fn resolve_routing_path(raw: Option<&str>) -> String {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map_or_else(|| DEFAULT_ROUTING_PATH.to_owned(), str::to_owned)
}

/// Reads `[daily_ceiling].usd` from `<root>/<routing_path>` with a
/// bounded 64 KiB `Read::take`, requiring UTF-8. Rejects absolute paths
/// and `..` components; any I/O, UTF-8, or parse failure degrades to
/// `None`.
fn load_daily_ceiling(root: &StdPath, routing_path: &str) -> Option<f64> {
    let relative = StdPath::new(routing_path);
    if relative.as_os_str().is_empty()
        || relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    let file = std::fs::File::open(root.join(relative)).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_CEILING_READ_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    let text = String::from_utf8(bytes).ok()?;
    parse_daily_ceiling_usd(&text)
}

/// Thin handler-layer env wrapper for the configured ceiling.
fn configured_daily_ceiling() -> Option<f64> {
    let root: PathBuf = std::env::var(CONFIG_ROOT_ENV)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    let routing_raw = std::env::var(ROUTING_TABLE_PATH_ENV).ok();
    let routing_path = resolve_routing_path(routing_raw.as_deref());
    load_daily_ceiling(&root, &routing_path)
}

/// Stage duration in whole seconds (MAMBO-8163-02). A positive direct
/// delta wins; historical records whose `ended_at == started_at` fall
/// back to the positive inter-stage delta to `next_started_at`; anything
/// else (equal with no positive successor, negative, absent) is `None`
/// and never negative.
fn stage_duration(
    started_at: DateTime<Utc>,
    ended_at: DateTime<Utc>,
    next_started_at: Option<DateTime<Utc>>,
) -> Option<i64> {
    let direct = (ended_at - started_at).num_seconds();
    if direct > 0 {
        return Some(direct);
    }
    if ended_at != started_at {
        return None;
    }
    let next = next_started_at?;
    let inter = (next - ended_at).num_seconds();
    (inter > 0).then_some(inter)
}

/// The daily-spend probe result (MAMBO-8163-02): `Available` carries the
/// UTC-day attributed/reserved sums and the all-time total; `Unavailable`
/// means the ledger table is absent, unreadable, or the query failed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SpendProbe {
    Available {
        today_attributed_usd: f64,
        today_reserved_usd: f64,
        all_time_usd: f64,
    },
    Unavailable,
}

/// Capability-gated daily-spend probe (MAMBO-8163-02-F2): one read-only
/// statement over `model_gateway_daily_spend` reading today's UTC-day
/// roll-up plus the all-time sum. A missing table (`42P01`), a privilege
/// error (`42501`), or any other `sqlx::Error` degrades to
/// [`SpendProbe::Unavailable`], never a 500. The pool already enforces
/// `default_transaction_read_only = on`, so the probe needs no explicit
/// transaction (one round trip instead of four).
async fn probe_daily_spend(pool: &PgPool) -> SpendProbe {
    let row = match sqlx::query(DAILY_SPEND_ROLLUP_SQL).fetch_one(pool).await {
        Ok(row) => row,
        Err(_) => return SpendProbe::Unavailable,
    };
    let decoded = (
        row.try_get::<f64, _>("today_attributed_usd"),
        row.try_get::<f64, _>("today_reserved_usd"),
        row.try_get::<f64, _>("all_time_usd"),
    );
    match decoded {
        (Ok(today_attributed_usd), Ok(today_reserved_usd), Ok(all_time_usd)) => {
            SpendProbe::Available {
                today_attributed_usd,
                today_reserved_usd,
                all_time_usd,
            }
        }
        _ => SpendProbe::Unavailable,
    }
}

/// The one batched attribution read behind the overview's per-request
/// spend, live-stage heartbeats, legacy all-time spend, and the
/// `execution_operations` capability flag.
struct OverviewAttribution {
    spend_by_request: HashMap<String, f64>,
    total_spend_usd: f64,
    heartbeats: HashMap<String, Vec<StageHeartbeat>>,
    has_execution_operations: bool,
}

/// Loads [`OverviewAttribution`] in a single statement. Any query failure
/// degrades to the previous per-read defaults (zero total, empty maps, no
/// execution-plane reads), never an overview failure.
async fn load_overview_attribution(
    pool: &PgPool,
    ids: &[String],
    live_ids: &[String],
) -> OverviewAttribution {
    let mut out = OverviewAttribution {
        spend_by_request: HashMap::new(),
        total_spend_usd: 0.0,
        heartbeats: HashMap::new(),
        has_execution_operations: false,
    };
    let rows = match sqlx::query(OVERVIEW_ATTRIBUTION_SQL)
        .bind(ids)
        .fetch_all(pool)
        .await
    {
        Ok(rows) => rows,
        Err(_) => return out,
    };
    let live: HashSet<&str> = live_ids.iter().map(String::as_str).collect();
    for row in &rows {
        if let Ok(total_cost_usd) = row.try_get::<f64, _>("total_cost_usd") {
            out.total_spend_usd = total_cost_usd;
        }
        if let Ok(has_execution_operations) = row.try_get::<bool, _>("has_execution_operations") {
            out.has_execution_operations = has_execution_operations;
        }
        // The totals row carries a NULL request id when no attribution
        // row matched the bind set.
        let Ok(request_id) = row.try_get::<String, _>("request_id") else {
            continue;
        };
        if let Ok(request_cost_usd) = row.try_get::<f64, _>("request_cost_usd") {
            out.spend_by_request
                .entry(request_id.clone())
                .or_insert(request_cost_usd);
        }
        if !live.contains(request_id.as_str()) {
            continue;
        }
        let decoded = (
            row.try_get::<String, _>("stage_id"),
            row.try_get::<i64, _>("calls"),
            row.try_get::<f64, _>("cost_usd"),
            row.try_get::<String, _>("model"),
            row.try_get::<i64, _>("input_tokens"),
            row.try_get::<i64, _>("output_tokens"),
            row.try_get::<i64, _>("last_recorded_at_us"),
        );
        let (
            Ok(stage_id),
            Ok(calls),
            Ok(cost_usd),
            Ok(model),
            Ok(input_tokens),
            Ok(output_tokens),
            Ok(last_recorded_at_us),
        ) = decoded
        else {
            continue;
        };
        let Some(last_recorded_at) = DateTime::from_timestamp_micros(last_recorded_at_us) else {
            continue;
        };
        out.heartbeats
            .entry(request_id)
            .or_default()
            .push(StageHeartbeat {
                stage_id,
                model,
                calls,
                cost_usd,
                input_tokens,
                output_tokens,
                last_recorded_at,
            });
    }
    out
}

/// Durable per-stage operation rows for the live id set, in one batched
/// query, decoded like `RunsStore::stage_operations`. Any read failure
/// degrades to an empty map, never an overview failure.
async fn load_stage_operations(
    pool: &PgPool,
    ids: &[String],
) -> HashMap<String, Vec<StageOperation>> {
    let mut grouped: HashMap<String, Vec<StageOperation>> = HashMap::new();
    if ids.is_empty() {
        return grouped;
    }
    let rows = match sqlx::query(STAGE_OPERATIONS_SQL)
        .bind(ids)
        .fetch_all(pool)
        .await
    {
        Ok(rows) => rows,
        Err(_) => return grouped,
    };
    for row in &rows {
        let decoded = (
            row.try_get::<String, _>("request_id"),
            row.try_get::<String, _>("stage_name"),
            row.try_get::<i64, _>("attempt"),
            row.try_get::<String, _>("state"),
            row.try_get::<Option<String>, _>("stage_verdict"),
            row.try_get::<i64, _>("dispatched_at_us"),
            row.try_get::<Option<i64>, _>("completed_at_us"),
        );
        let (
            Ok(request_id),
            Ok(stage_name),
            Ok(attempt),
            Ok(state),
            Ok(stage_verdict),
            Ok(dispatched_at_us),
            Ok(completed_at_us),
        ) = decoded
        else {
            continue;
        };
        let Some(dispatched_at) = DateTime::from_timestamp_micros(dispatched_at_us) else {
            continue;
        };
        let completed_at = match completed_at_us {
            Some(micros) => match DateTime::from_timestamp_micros(micros) {
                Some(at) => Some(at),
                None => continue,
            },
            None => None,
        };
        grouped.entry(request_id).or_default().push(StageOperation {
            stage_name,
            attempt,
            completed: state == "completed",
            stage_verdict,
            dispatched_at,
            completed_at,
        });
    }
    grouped
}

/// Maps a [`SpendProbe`] onto the wire DTO; unavailable DB values stay
/// `null` while the independently parsed ceiling is always reported.
fn spend_dto(probe: SpendProbe, daily_ceiling_usd: Option<f64>) -> OverviewSpendDto {
    match probe {
        SpendProbe::Available {
            today_attributed_usd,
            today_reserved_usd,
            all_time_usd,
        } => OverviewSpendDto {
            today_attributed_usd: Some(today_attributed_usd),
            today_reserved_usd: Some(today_reserved_usd),
            all_time_usd: Some(all_time_usd),
            daily_ceiling_usd,
        },
        SpendProbe::Unavailable => OverviewSpendDto {
            today_attributed_usd: None,
            today_reserved_usd: None,
            all_time_usd: None,
            daily_ceiling_usd,
        },
    }
}

/// The live run-status vocabulary the overview reasons over (MAMBO-8163-02
/// seams: bound to the source literals, never free-string comparisons).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunStatus {
    Merged,
    Completed,
    Escalated,
    Abandoned,
    InFlight,
}

impl RunStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Merged => "merged",
            Self::Completed => "completed",
            Self::Escalated => "escalated",
            Self::Abandoned => "abandoned",
            Self::InFlight => "in_flight",
        }
    }

    const fn is_terminal_success(self) -> bool {
        matches!(self, Self::Merged | Self::Completed)
    }

    const fn is_prior_failure(self) -> bool {
        matches!(self, Self::Escalated | Self::Abandoned)
    }
}

/// Maps one overview entry's classified status and run summary onto the
/// live run-status vocabulary. `None` means the run is neither a prior
/// failure nor a terminal success nor in flight (e.g. awaiting ratification).
fn classify_run_status(
    summary: &RunSummary,
    overview_status: &str,
    all_members_merged: bool,
) -> Option<RunStatus> {
    if all_members_merged || overview_status == RunStatus::Merged.as_str() {
        return Some(RunStatus::Merged);
    }
    if overview_status == RunStatus::Completed.as_str() {
        return Some(RunStatus::Completed);
    }
    match summary.queue {
        Queue::Escalated => Some(RunStatus::Escalated),
        Queue::Terminal if summary.sub_status == SubStatus::Abandoned => Some(RunStatus::Abandoned),
        Queue::InFlight => Some(RunStatus::InFlight),
        _ => None,
    }
}

/// One entry-point attempt in the overview post-processing set.
#[derive(Debug, Clone)]
struct AttemptMeta {
    request_id: String,
    ticket_path: String,
    /// The epic this attempt belongs to: a program's own ticket path for
    /// programs, the parent plan's ticket path for member executions,
    /// `None` for standalone tickets.
    epic: Option<String>,
    first_activity_at: DateTime<Utc>,
    last_activity_at: DateTime<Utc>,
    workflow_type: String,
    ticket_name: String,
    program_id: Option<String>,
    status: String,
    status_label: String,
    spent_usd: f64,
    run_status: Option<RunStatus>,
    duration: Option<i64>,
    ticket_summary: Option<String>,
}

/// What post-processing decides for one attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AttemptResolution {
    /// The latest attempt per `(ticket_path, epic)` is the one kept in the
    /// default lists.
    kept: bool,
    /// An older escalated/abandoned attempt superseded by a newer terminal
    /// success; excluded from `needs_move` and `paused_items`.
    superseded: bool,
    /// `total_attempts - 1` for the kept attempt, zero otherwise.
    prior_attempts: usize,
}

/// The exact-ticket key an attempt is superseded under. Unknown paths
/// isolate by request id so unrelated unknowns never supersede each other;
/// `request_id` never participates in the `(ticket_path, epic)` dedupe key.
fn attempt_path_key(ticket_path: &str, request_id: &str) -> String {
    if ticket_path.is_empty() || ticket_path == runs::UNKNOWN {
        format!("unknown:{request_id}")
    } else {
        ticket_path.to_owned()
    }
}

/// Resolves supersession and deduplication (MAMBO-8163-02-F2):
/// deduplication groups by `(ticket_path, epic)` with `request_id` only
/// as the in-group recency tiebreaker; supersession groups by exact
/// `ticket_path`. Attempts are ordered oldest-first by
/// `(first_activity_at, request_id)`; only a newer `merged`/`completed`
/// attempt supersedes an older `escalated`/`abandoned` one, and only
/// prior failures can be marked superseded. An in-flight retry never
/// supersedes.
fn resolve_attempts(attempts: &[AttemptMeta]) -> HashMap<String, AttemptResolution> {
    let mut dedupe_groups: HashMap<(String, Option<String>), Vec<&AttemptMeta>> = HashMap::new();
    let mut supersession_groups: HashMap<String, Vec<&AttemptMeta>> = HashMap::new();
    for attempt in attempts {
        let path_key = attempt_path_key(&attempt.ticket_path, &attempt.request_id);
        let epic = attempt
            .epic
            .clone()
            .filter(|epic| !epic.is_empty() && epic != runs::UNKNOWN);
        dedupe_groups
            .entry((path_key.clone(), epic))
            .or_default()
            .push(attempt);
        supersession_groups
            .entry(path_key)
            .or_default()
            .push(attempt);
    }

    let oldest_first = |left: &&AttemptMeta, right: &&AttemptMeta| {
        (left.first_activity_at, &left.request_id)
            .cmp(&(right.first_activity_at, &right.request_id))
    };

    let mut superseded_by_id: HashMap<String, bool> = HashMap::new();
    for mut group in supersession_groups.into_values() {
        group.sort_by(oldest_first);
        for (index, attempt) in group.iter().enumerate() {
            let newer_success = group[index + 1..]
                .iter()
                .any(|other| other.run_status.is_some_and(RunStatus::is_terminal_success));
            let superseded =
                attempt.run_status.is_some_and(RunStatus::is_prior_failure) && newer_success;
            superseded_by_id.insert(attempt.request_id.clone(), superseded);
        }
    }

    let mut resolutions = HashMap::new();
    for mut group in dedupe_groups.into_values() {
        group.sort_by(oldest_first);
        let len = group.len();
        for (index, attempt) in group.iter().enumerate() {
            let kept = index + 1 == len;
            resolutions.insert(
                attempt.request_id.clone(),
                AttemptResolution {
                    kept,
                    superseded: superseded_by_id
                        .get(&attempt.request_id)
                        .copied()
                        .unwrap_or(false),
                    prior_attempts: if kept { len - 1 } else { 0 },
                },
            );
        }
    }
    resolutions
}

/// Parses `/api/overview` query parameters (MAMBO-8163-02-F2): `scope`
/// defaults to `recent` (`recent`/`all` only), `limit` defaults to 50 and
/// clamps to `1..=200` (explicit `limit=0` clamps to 1, Step-1 D-5),
/// `offset` defaults to 0. Malformed or unknown values fail before any
/// database access (the `?queue=` precedent).
fn parse_overview_query(
    scope: Option<&str>,
    limit: Option<&str>,
    offset: Option<&str>,
) -> Result<OverviewQuery, String> {
    let scope = match scope.map(str::trim) {
        None | Some("") | Some("recent") => OverviewScope::Recent,
        Some("all") => OverviewScope::All,
        Some(other) => {
            return Err(format!(
                "invalid overview scope {other:?}: expected recent or all"
            ));
        }
    };
    let limit = match limit.map(str::trim) {
        None | Some("") => OVERVIEW_DEFAULT_LIMIT,
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| format!("invalid overview limit {raw:?}: expected an integer"))?
            .clamp(
                1,
                i64::try_from(OVERVIEW_MAX_LIMIT).expect("limit bound fits i64"),
            ) as usize,
    };
    let offset = match offset.map(str::trim) {
        None | Some("") => 0,
        Some(raw) => raw
            .parse::<i64>()
            .map_err(|_| format!("invalid overview offset {raw:?}: expected an integer"))?
            .max(0)
            .try_into()
            .map_err(|_| format!("invalid overview offset {raw:?}: out of range"))?,
    };
    Ok(OverviewQuery {
        scope,
        limit,
        offset,
    })
}

fn build_stage_pills(
    facts: Option<&Vec<StageFact>>,
    ops: Option<&Vec<StageOperation>>,
    now: DateTime<Utc>,
) -> Vec<StagePillDto> {
    let mut pills = Vec::new();
    let mut seen = HashSet::new();

    if let Some(stage_list) = facts {
        for (index, fact) in stage_list.iter().enumerate() {
            let status = match fact.verdict.to_lowercase().as_str() {
                "pass" | "accepted" | "clean" | "ok" | "go" => "pass",
                "fail" | "rejected" | "escalated" | "no_go" | "blocked" => "fail",
                _ => "pass",
            };
            let next_started_at = stage_list.get(index + 1).map(|next| next.started_at);
            let dur = stage_duration(fact.started_at, fact.ended_at, next_started_at).unwrap_or(0);
            seen.insert(fact.name.clone());
            pills.push(StagePillDto {
                name: fact.name.clone(),
                status: status.to_owned(),
                attempts: fact.attempts,
                duration_s: dur,
            });
        }
    }

    if let Some(op_list) = ops {
        for op in op_list {
            if !op.completed {
                let dur = (now - op.dispatched_at).num_seconds().max(0);
                if let Some(existing) = pills.iter_mut().find(|p| p.name == op.stage_name) {
                    existing.status = "active".to_owned();
                    existing.duration_s = dur;
                } else {
                    pills.push(StagePillDto {
                        name: op.stage_name.clone(),
                        status: "active".to_owned(),
                        attempts: op.attempt.max(1).cast_unsigned(),
                        duration_s: dur,
                    });
                }
            } else if !seen.contains(&op.stage_name) {
                let dur = op
                    .completed_at
                    .map_or(0, |end| (end - op.dispatched_at).num_seconds().max(0));
                let status = match op.stage_verdict.as_deref().unwrap_or("pass") {
                    "fail" | "rejected" | "escalated" => "fail",
                    _ => "pass",
                };
                seen.insert(op.stage_name.clone());
                pills.push(StagePillDto {
                    name: op.stage_name.clone(),
                    status: status.to_owned(),
                    attempts: op.attempt.max(1).cast_unsigned(),
                    duration_s: dur,
                });
            }
        }
    }

    pills
}

fn board_row_target_id(row: &BoardRow) -> Option<String> {
    row.execution_request_id
        .or(row.planning_request_id)
        .map(|id| id.to_string())
}

fn classify_program_status(
    summary: &RunSummary,
    board: Option<&ProgramBoard>,
) -> (String, String, usize, usize, usize, usize, usize) {
    classify_program_status_excluding(summary, board, &HashSet::new())
}

/// [`classify_program_status`] with the runs whose only unclosed stage is
/// past the orphan threshold excluded from the active-lane tally.
fn classify_program_status_excluding(
    summary: &RunSummary,
    board: Option<&ProgramBoard>,
    orphaned_ids: &HashSet<String>,
) -> (String, String, usize, usize, usize, usize, usize) {
    if let Some(b) = board {
        let total = b.rows.len();
        let merged = b
            .rows
            .iter()
            .filter(|r| matches!(r.position, BoardPosition::Merged { .. }))
            .count();
        let orphaned = b
            .rows
            .iter()
            .filter(|r| {
                r.position.is_machine_running()
                    && board_row_target_id(r).is_some_and(|id| orphaned_ids.contains(&id))
            })
            .count();
        let active = b
            .rows
            .iter()
            .filter(|r| {
                r.position.is_machine_running()
                    && !board_row_target_id(r).is_some_and(|id| orphaned_ids.contains(&id))
            })
            .count();
        let escalated = b
            .rows
            .iter()
            .filter(|r| {
                matches!(
                    r.position,
                    BoardPosition::Escalated { .. }
                        | BoardPosition::RetryExhausted { .. }
                        | BoardPosition::PlanApproval
                        | BoardPosition::AwaitingPublish { .. }
                        | BoardPosition::GateHeld { .. }
                        | BoardPosition::AwaitingMerge { .. }
                )
            })
            .count();
        let queued = b
            .rows
            .iter()
            .filter(|r| matches!(r.position, BoardPosition::Queued { .. }))
            .count();

        if total > 0 && merged == total {
            return (
                "completed".to_owned(),
                format!("Complete · {merged}/{total} merged"),
                total,
                merged,
                active,
                escalated,
                queued,
            );
        }
        if b.paused {
            return (
                "paused".to_owned(),
                format!("Paused · {merged}/{total} merged"),
                total,
                merged,
                active,
                escalated,
                queued,
            );
        }
        if escalated > 0 {
            return (
                "needs-move".to_owned(),
                if active > 0 {
                    format!("{active} active · {escalated} needs move")
                } else {
                    format!("{escalated} needs move")
                },
                total,
                merged,
                active,
                escalated,
                queued,
            );
        }
        if active > 0 {
            let label = if active == 1 {
                format!("1 lane active · {merged}/{total} merged")
            } else {
                format!("{active} lanes active · {merged}/{total} merged")
            };
            return (
                "active".to_owned(),
                label,
                total,
                merged,
                active,
                escalated,
                queued,
            );
        }
        if orphaned > 0 {
            return (
                "failed".to_owned(),
                format!("{orphaned} orphaned · {merged}/{total} merged"),
                total,
                merged,
                active,
                escalated,
                queued,
            );
        }
        return (
            "active".to_owned(),
            format!("Queued · {merged}/{total} merged"),
            total,
            merged,
            active,
            escalated,
            queued,
        );
    }

    // Program without ratified authority yet (still in Gate P / Gate D / planning).
    match summary.queue {
        Queue::AwaitingRatification => (
            "needs-move".to_owned(),
            match summary.sub_status {
                SubStatus::AwaitingPrdRatification => "Awaiting Gate P (PRD)".to_owned(),
                _ => "Awaiting Gate D (DAG)".to_owned(),
            },
            0,
            0,
            0,
            0,
            0,
        ),
        Queue::Escalated => (
            "needs-move".to_owned(),
            format!("Escalated ({})", summary.sub_status.label()),
            0,
            0,
            0,
            0,
            0,
        ),
        Queue::InFlight if orphaned_ids.contains(&summary.request_id) => {
            ("failed".to_owned(), "Orphaned".to_owned(), 0, 0, 0, 0, 0)
        }
        Queue::InFlight => (
            "planning".to_owned(),
            "Planning / Decomposing".to_owned(),
            0,
            0,
            1,
            0,
            0,
        ),
        Queue::Terminal => match summary.sub_status {
            SubStatus::Completed => (
                "completed".to_owned(),
                "Completed".to_owned(),
                0,
                0,
                0,
                0,
                0,
            ),
            SubStatus::Abandoned => ("failed".to_owned(), "Abandoned".to_owned(), 0, 0, 0, 0, 0),
            SubStatus::Rejected => ("failed".to_owned(), "Rejected".to_owned(), 0, 0, 0, 0, 0),
            _ => (
                "completed".to_owned(),
                summary.sub_status.label().to_owned(),
                0,
                0,
                0,
                0,
                0,
            ),
        },
    }
}

fn classify_standalone_status(summary: &RunSummary) -> (&'static str, String) {
    match summary.queue {
        Queue::InFlight => ("active", summary.sub_status.label().to_owned()),
        Queue::AwaitingRatification => ("needs-move", "Awaiting ratification".to_owned()),
        Queue::Escalated => (
            "needs-move",
            format!("Escalated ({})", summary.sub_status.label()),
        ),
        Queue::Terminal => match summary.sub_status {
            SubStatus::Completed => ("completed", "Completed".to_owned()),
            SubStatus::Rejected => ("failed", "Rejected".to_owned()),
            SubStatus::Abandoned => ("failed", "Abandoned".to_owned()),
            _ => ("completed", summary.sub_status.label().to_owned()),
        },
    }
}

// ---------------------------------------------------------------------------
// MAMBO-4755-01 — live-status projections.
//
// Everything in this block is pure in its arguments (explicit `now`, no
// I/O): the handlers below gather the batched reads and hand them to
// these functions, and the unit tests at the foot of the file drive the
// exact same functions with deterministic fixtures.
// ---------------------------------------------------------------------------

/// A day without activity is history, not live work: `needs_move` keeps
/// the operator's live queue and anything older collapses into
/// `paused_items` behind the UI toggle.
const STALE_ACTION_SECONDS: i64 = 86_400;

/// The planning stage whose artifact declares a plan's execution slices.
const TICKETS_STAGE: &str = "tickets";

/// One `# <MEMBER-ID>: <title>` member heading from a plan's `tickets`
/// stage artifact — one planned execution slice, in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlanSliceSpec {
    id: String,
    title: String,
}

/// Why a `tickets` artifact yields no slices. Every variant degrades to
/// `slices: []` (plan-only rollup) at the projection boundary: a display
/// read never invents slices from an artifact it cannot read.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SliceParseError {
    NotUtf8,
    NoPreamble,
    NoMembers,
    DuplicateMember(String),
}

/// Parses the ordered member headings of a `tickets` stage artifact.
///
/// Grammar (the one `orchestration::execution::tickets` enforces): the
/// first level-one heading `# <PARENT>: <title>` is the preamble naming
/// the parent ticket; every later level-one heading whose identifier
/// extends it as `<PARENT>-<ASCII alphanumerics>` declares one member
/// slice, in document order. A decomposition quotes ticket headings as
/// examples, so headings inside fenced code blocks are skipped — the
/// orchestration parser is dispatch-oriented and takes them at face
/// value, which is wrong for a read-only display. A duplicate member
/// identifier makes the artifact ambiguous and fails closed, exactly as
/// the orchestration parser does.
fn parse_plan_slices(artifact: &[u8]) -> Result<Vec<PlanSliceSpec>, SliceParseError> {
    let text = std::str::from_utf8(artifact).map_err(|_| SliceParseError::NotUtf8)?;
    let mut fence: Option<(char, usize)> = None;
    let mut parent: Option<String> = None;
    let mut members: Vec<PlanSliceSpec> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for raw in text.lines() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some((marker, width)) = fence {
            if closes_fence(line, marker, width) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = opens_fence(line) {
            fence = Some(open);
            continue;
        }
        let Some(heading) = line.strip_prefix("# ") else {
            continue;
        };
        let Some((id, title)) = heading.split_once(": ") else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() || id.chars().any(char::is_whitespace) {
            continue;
        }
        let Some(parent) = parent.as_deref() else {
            parent = Some(id.to_owned());
            continue;
        };
        let prefix = format!("{parent}-");
        let Some(suffix) = id.strip_prefix(&prefix) else {
            continue;
        };
        if suffix.is_empty() || !suffix.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            continue;
        }
        if !seen.insert(id.to_owned()) {
            return Err(SliceParseError::DuplicateMember(id.to_owned()));
        }
        members.push(PlanSliceSpec {
            id: id.to_owned(),
            title: title.trim().to_owned(),
        });
    }

    if parent.is_none() {
        return Err(SliceParseError::NoPreamble);
    }
    if members.is_empty() {
        return Err(SliceParseError::NoMembers);
    }
    Ok(members)
}

/// A CommonMark code fence opening on this line: up to three leading
/// spaces then three or more backticks or tildes.
fn opens_fence(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let marker = trimmed.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let width = trimmed.chars().take_while(|ch| *ch == marker).count();
    (width >= 3).then_some((marker, width))
}

/// Closes a fence opened with `marker` × `width`: the same character
/// repeated at least `width` times, followed only by whitespace.
fn closes_fence(line: &str, marker: char, width: usize) -> bool {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return false;
    }
    let count = trimmed.chars().take_while(|ch| *ch == marker).count();
    count >= width && trimmed.chars().skip(count).all(char::is_whitespace)
}

/// One child execution the slice mapping links a member heading to: its
/// request id plus the ticket name that identifies it in the plan's
/// decomposition (the dispatched member ticket's stem).
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlanSliceChild {
    request_id: String,
    ticket_name: String,
}

/// Links each ordered artifact slice to the child execution that ran it.
///
/// A child whose ticket name equals the slice identifier is that slice —
/// the dispatch carries the member ticket path. Slices still unmatched
/// take the remaining children in dispatch order, so an artifact whose
/// members were dispatched under unrecognised ticket names still maps
/// one-to-one instead of losing the link. A slice left with no child is
/// pending. The returned vector is aligned with `specs`.
fn map_plan_slices(specs: &[PlanSliceSpec], children: &[PlanSliceChild]) -> Vec<Option<usize>> {
    let mut assigned: Vec<Option<usize>> = vec![None; specs.len()];
    let mut used = vec![false; children.len()];

    for (slot_index, spec) in specs.iter().enumerate() {
        if let Some(child_index) = children.iter().enumerate().position(|(index, child)| {
            !used[index] && child.ticket_name.eq_ignore_ascii_case(&spec.id)
        }) {
            used[child_index] = true;
            assigned[slot_index] = Some(child_index);
        }
    }

    for slot in &mut assigned {
        if slot.is_some() {
            continue;
        }
        let straggler = children.iter().enumerate().position(|(index, child)| {
            !used[index]
                && !specs
                    .iter()
                    .any(|spec| child.ticket_name.eq_ignore_ascii_case(&spec.id))
        });
        let Some(child_index) = straggler else {
            break;
        };
        used[child_index] = true;
        *slot = Some(child_index);
    }

    assigned
}

/// What one child execution contributes to its slice row.
#[derive(Debug, Clone, PartialEq)]
struct SliceChildFacts {
    request_id: String,
    ticket_name: String,
    status: String,
    stage: Option<String>,
    heartbeat_state: Option<String>,
    heartbeat_age: Option<String>,
    duration: String,
    spent_usd: f64,
    transcript_url: Option<String>,
    /// An open stage or fresh heartbeat — this child is executing now.
    live: bool,
    /// Terminal and completed: this slice is done.
    completed: bool,
}

/// Builds one child's slice facts from its run summary, live stage
/// signal, spend and transcript link. `live` wins over the queue state:
/// a run with an open stage is executing whatever its evidence chain last
/// narrated.
fn slice_child_facts(
    summary: &RunSummary,
    live: Option<&LiveStageDto>,
    spent_usd: f64,
    transcript_url: Option<String>,
) -> SliceChildFacts {
    let completed = summary.queue == Queue::Terminal && summary.sub_status == SubStatus::Completed;
    let status = if live.is_some() {
        "running".to_owned()
    } else {
        match summary.queue {
            Queue::InFlight => "queued".to_owned(),
            _ => summary.sub_status.label().to_owned(),
        }
    };
    let duration_seconds = (summary.last_activity_at - summary.first_activity_at)
        .num_seconds()
        .max(0);
    SliceChildFacts {
        request_id: summary.request_id.clone(),
        ticket_name: ticket_display_name(&summary.ticket_path),
        status,
        stage: live.map(|stage| stage.stage_name.clone()),
        heartbeat_state: live.map(|stage| stage.state.clone()),
        heartbeat_age: live.map(|stage| stage.last_beat_age.clone()),
        duration: live.map_or_else(
            || format_duration_secs(duration_seconds),
            |stage| stage.elapsed.clone(),
        ),
        spent_usd,
        transcript_url,
        live: live.is_some(),
        completed,
    }
}

/// The ordered slice rows plus the rolled-up progress of one plan.
#[derive(Debug, Clone, PartialEq)]
struct PlanSliceProjection {
    slices: Vec<PlanSliceDto>,
    progress: SliceProgressDto,
}

/// Projects a plan's ordered slices: each artifact member heading in
/// document order, linked to its child execution when one exists, with
/// the rolled-up progress (`completed`/`total` and the slice executing
/// right now). An empty `specs` list is the documented degradation for a
/// missing or malformed artifact: no slices, zeroed progress.
fn project_plan_slices(
    specs: &[PlanSliceSpec],
    children: &[SliceChildFacts],
) -> PlanSliceProjection {
    let slice_children: Vec<PlanSliceChild> = children
        .iter()
        .map(|child| PlanSliceChild {
            request_id: child.request_id.clone(),
            ticket_name: child.ticket_name.clone(),
        })
        .collect();
    let mapping = map_plan_slices(specs, &slice_children);

    let mut slices = Vec::with_capacity(specs.len());
    let mut completed = 0usize;
    let mut current: Option<(String, Option<String>, String, Option<String>)> = None;

    for (position, spec) in specs.iter().enumerate() {
        let child = mapping
            .get(position)
            .copied()
            .flatten()
            .and_then(|index| children.get(index));
        let Some(child) = child else {
            slices.push(PlanSliceDto {
                index: position + 1,
                slice_id: spec.id.clone(),
                title: spec.title.clone(),
                status: "pending".to_owned(),
                request_id: None,
                short_id: None,
                stage: None,
                heartbeat_state: None,
                heartbeat_age: None,
                duration: "—".to_owned(),
                spent_usd: 0.0,
                transcript_url: None,
            });
            continue;
        };
        if child.completed {
            completed += 1;
        }
        if child.live && current.is_none() {
            current = Some((
                spec.id.clone(),
                child.stage.clone(),
                child.duration.clone(),
                child.heartbeat_age.clone(),
            ));
        }
        slices.push(PlanSliceDto {
            index: position + 1,
            slice_id: spec.id.clone(),
            title: spec.title.clone(),
            status: child.status.clone(),
            request_id: Some(child.request_id.clone()),
            short_id: Some(short_request_id(&child.request_id)),
            stage: child.stage.clone(),
            heartbeat_state: child.heartbeat_state.clone(),
            heartbeat_age: child.heartbeat_age.clone(),
            duration: child.duration.clone(),
            spent_usd: child.spent_usd,
            transcript_url: child.transcript_url.clone(),
        });
    }

    let progress = match current {
        Some((slice_id, stage, duration, heartbeat_age)) => SliceProgressDto {
            completed,
            total: slices.len(),
            current_slice_id: Some(slice_id),
            current_stage: stage,
            current_duration: Some(duration),
            current_heartbeat_age: heartbeat_age,
        },
        None => SliceProgressDto {
            completed,
            total: slices.len(),
            ..SliceProgressDto::empty()
        },
    };
    PlanSliceProjection { slices, progress }
}

/// How a `plan` entry point's liveness is read from the run universe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanLiveness {
    /// Its own live stage or a live child: genuinely active.
    Active,
    /// Its own queue already says it is not in flight; the queue-derived
    /// classification stands untouched.
    NotInFlight,
    /// In flight only by a historical narration (`execution-dispatched`)
    /// whose child executions are all terminal. Never active.
    Historical { all_slices_completed: bool },
    /// Its only unclosed stage is past the orphan threshold. Never active.
    Orphaned,
}

/// Classifies a plan's liveness (MAMBO-4755-01 bar 1). A plan is active
/// only from its own live state (an open stage or fresh heartbeat) or a
/// live child. The historical `execution-dispatched` narration is the one
/// in-flight state that can outlive its work: once its planned slices are
/// done (every child terminal and completed, none left pending) it is
/// history — or, when they are not, a historical failure. Every other
/// in-flight state (planning, ratified, resolution-accepted) is genuinely
/// queued work even before its first heartbeat lands.
fn classify_plan_liveness(
    queue: Queue,
    sub_status: &SubStatus,
    own_live: bool,
    own_orphaned: bool,
    any_child_live: bool,
    all_slices_completed: bool,
) -> PlanLiveness {
    if queue != Queue::InFlight {
        return PlanLiveness::NotInFlight;
    }
    if own_live || any_child_live {
        return PlanLiveness::Active;
    }
    if matches!(sub_status, SubStatus::ExecutionDispatched) {
        return PlanLiveness::Historical {
            all_slices_completed,
        };
    }
    if own_orphaned {
        return if all_slices_completed {
            PlanLiveness::Historical {
                all_slices_completed: true,
            }
        } else {
            PlanLiveness::Orphaned
        };
    }
    PlanLiveness::Active
}

/// The overview status for a standalone `plan` entry given its liveness
/// and slice counts: a zombie plan reads `completed` when every planned
/// slice finished, `failed` (historical) when they did not — never
/// `active`.
fn classify_standalone_liveness_status(
    summary: &RunSummary,
    liveness: PlanLiveness,
    slices_total: usize,
    slices_completed: usize,
) -> (String, String) {
    match liveness {
        PlanLiveness::Active | PlanLiveness::NotInFlight => {
            let (status, label) = classify_standalone_status(summary);
            (status.to_owned(), label)
        }
        PlanLiveness::Historical {
            all_slices_completed: true,
        } => (
            "completed".to_owned(),
            match slices_total {
                0 => "Completed".to_owned(),
                total => format!("Completed · {slices_completed}/{total} slices"),
            },
        ),
        PlanLiveness::Historical {
            all_slices_completed: false,
        } => (
            "failed".to_owned(),
            match slices_total {
                0 => "Historical".to_owned(),
                total => format!("Historical · {slices_completed}/{total} slices"),
            },
        ),
        PlanLiveness::Orphaned => (
            "failed".to_owned(),
            match slices_total {
                0 => "Orphaned".to_owned(),
                total => format!("Orphaned · {slices_completed}/{total} slices"),
            },
        ),
    }
}

/// Whether a run is genuinely executing right now: in flight and carrying
/// a live stage signal (an open stage operation or a fresh heartbeat). A
/// historical narration with no live stage is not work in progress.
fn is_executing_now(queue: Queue, live: Option<&LiveStageDto>) -> bool {
    queue == Queue::InFlight && live.is_some()
}

/// A running-now candidate plus the instant it is ordered by.
struct RunningNowCandidate {
    last_activity: DateTime<Utc>,
    item: RunningNowDto,
}

/// Orders the Running-now rail newest activity first, request id
/// ascending as the deterministic tie-break.
fn order_running_now(candidates: Vec<RunningNowCandidate>) -> Vec<RunningNowDto> {
    let mut ordered = candidates;
    ordered.sort_by(|left, right| {
        right
            .last_activity
            .cmp(&left.last_activity)
            .then_with(|| left.item.request_id.cmp(&right.item.request_id))
    });
    ordered
        .into_iter()
        .map(|candidate| candidate.item)
        .collect()
}

/// Where an operator-facing action item belongs: the live strip, or the
/// collapsed paused list when it is paused, already ruled (resolved and
/// parked), or older than [`STALE_ACTION_SECONDS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActionBucket {
    Live,
    Paused,
}

/// Buckets one `needs_move` candidate. Paused programs and resolved-parked
/// escalations are never live work; a stale entry loses its claim on the
/// live strip too.
fn classify_action_bucket(paused: bool, resolved_parked: bool, age_seconds: i64) -> ActionBucket {
    if paused || resolved_parked || age_seconds >= STALE_ACTION_SECONDS {
        ActionBucket::Paused
    } else {
        ActionBucket::Live
    }
}

/// A `needs_move` candidate before bucketing. `source_entry_id` is the
/// overview entry (program or standalone run) the item came from, so
/// superseded entries can be excluded from the action lists.
struct ActionCandidate {
    source_entry_id: String,
    item: ActionItemDto,
    bucket: ActionBucket,
}

/// Splits candidates into the live `needs_move` strip and the additive
/// `paused_items` list, preserving the order each was gathered in.
fn partition_action_items(
    candidates: Vec<ActionCandidate>,
) -> (Vec<ActionItemDto>, Vec<ActionItemDto>) {
    let mut needs_move = Vec::new();
    let mut paused_items = Vec::new();
    for candidate in candidates {
        match candidate.bucket {
            ActionBucket::Live => needs_move.push(candidate.item),
            ActionBucket::Paused => paused_items.push(candidate.item),
        }
    }
    (needs_move, paused_items)
}

/// The `/api/overview` post-processing read model (MAMBO-8163-02):
/// supersession, deduplication, and 1:1 counters all derive from this one
/// in-memory result set — the same arrays the response serializes, never
/// an independent counter query.
pub(crate) struct OverviewReadModel {
    running_now: Vec<RunningNowDto>,
    needs_move: Vec<ActionItemDto>,
    paused_items: Vec<ActionItemDto>,
    programs: Vec<ProgramEntryDto>,
    standalone: Vec<StandaloneEntryDto>,
    runs: Vec<RunRowDto>,
    total_matching: usize,
    has_more: bool,
    counts: OverviewCounts,
}

impl OverviewReadModel {
    fn assemble(
        running_now: Vec<RunningNowDto>,
        programs: Vec<(ProgramEntryDto, AttemptMeta)>,
        standalone: Vec<(StandaloneEntryDto, AttemptMeta)>,
        run_metas: Vec<AttemptMeta>,
        action_candidates: Vec<ActionCandidate>,
        query: OverviewQuery,
        now: DateTime<Utc>,
    ) -> Self {
        let mut all_metas: Vec<AttemptMeta> =
            programs.iter().map(|(_, meta)| meta.clone()).collect();
        all_metas.extend(standalone.iter().map(|(_, meta)| meta.clone()));
        let resolutions = resolve_attempts(&all_metas);

        let mut resolved_programs = Vec::with_capacity(programs.len());
        for (mut dto, meta) in programs {
            let Some(resolution) = resolutions.get(&meta.request_id) else {
                continue;
            };
            if !resolution.kept {
                continue;
            }
            dto.superseded = resolution.superseded;
            dto.prior_attempts = resolution.prior_attempts;
            dto.ticket_summary = meta.ticket_summary.clone();
            dto.duration = meta.duration;
            resolved_programs.push(dto);
        }

        let mut resolved_standalone = Vec::with_capacity(standalone.len());
        for (mut dto, meta) in standalone {
            let Some(resolution) = resolutions.get(&meta.request_id) else {
                continue;
            };
            if !resolution.kept {
                continue;
            }
            dto.superseded = resolution.superseded;
            dto.prior_attempts = resolution.prior_attempts;
            dto.ticket_summary = meta.ticket_summary.clone();
            dto.duration = meta.duration;
            resolved_standalone.push(dto);
        }

        let is_superseded =
            |request_id: &str| resolutions.get(request_id).is_some_and(|r| r.superseded);
        let live_candidates: Vec<ActionCandidate> = action_candidates
            .into_iter()
            .filter(|candidate| !is_superseded(&candidate.source_entry_id))
            .collect();
        let (needs_move, paused_items) = partition_action_items(live_candidates);

        let mut active = 0usize;
        let mut completed = 0usize;
        let mut failed = 0usize;
        let mut active_lanes = 0usize;
        for program in &resolved_programs {
            match program.status.as_str() {
                "active" | "planning" => active += 1,
                "completed" => completed += 1,
                "needs-move" | "paused" => {}
                _ => failed += 1,
            }
            active_lanes += program.member_active;
        }
        for entry in &resolved_standalone {
            match entry.status.as_str() {
                "active" => {
                    active += 1;
                    active_lanes += 1;
                }
                "completed" => completed += 1,
                "needs-move" => {}
                _ => failed += 1,
            }
        }

        let running_ids: HashSet<String> = running_now
            .iter()
            .map(|item| item.request_id.clone())
            .collect();
        let recent_cutoff = now - chrono::Duration::seconds(OVERVIEW_RECENT_WINDOW_SECS);
        let run_resolutions = resolve_attempts(&run_metas);
        let mut run_rows: Vec<(DateTime<Utc>, String, RunRowDto)> = Vec::new();
        for meta in &run_metas {
            let Some(resolution) = run_resolutions.get(&meta.request_id) else {
                continue;
            };
            if query.scope == OverviewScope::Recent {
                let recent = meta.first_activity_at >= recent_cutoff
                    || meta.last_activity_at >= recent_cutoff
                    || running_ids.contains(&meta.request_id);
                if !recent || !resolution.kept {
                    continue;
                }
            }
            run_rows.push((
                meta.first_activity_at,
                meta.request_id.clone(),
                RunRowDto {
                    request_id: meta.request_id.clone(),
                    workflow_type: meta.workflow_type.clone(),
                    ticket_name: meta.ticket_name.clone(),
                    ticket_path: meta.ticket_path.clone(),
                    epic: meta.epic.clone(),
                    program_id: meta.program_id.clone(),
                    status: meta.status.clone(),
                    status_label: meta.status_label.clone(),
                    superseded: resolution.superseded,
                    prior_attempts: resolution.prior_attempts,
                    ticket_summary: meta.ticket_summary.clone(),
                    duration: meta.duration,
                    created_at: meta
                        .first_activity_at
                        .to_rfc3339_opts(SecondsFormat::Secs, true),
                    last_activity_at: meta
                        .last_activity_at
                        .to_rfc3339_opts(SecondsFormat::Secs, true),
                    spent_usd: meta.spent_usd,
                },
            ));
        }
        // Total order: `(created_at DESC, request_id DESC)`.
        run_rows.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| right.1.cmp(&left.1)));
        let total_matching = run_rows.len();
        let runs: Vec<RunRowDto> = run_rows
            .into_iter()
            .skip(query.offset)
            .take(query.limit)
            .map(|(_, _, dto)| dto)
            .collect();
        let has_more = query.offset + runs.len() < total_matching;

        let counts = OverviewCounts {
            total_entry_points: resolved_programs.len() + resolved_standalone.len(),
            active,
            running_now: running_now.len(),
            needs_move: needs_move.len(),
            paused: paused_items.len(),
            completed,
            failed,
            active_lanes,
        };
        Self {
            running_now,
            needs_move,
            paused_items,
            programs: resolved_programs,
            standalone: resolved_standalone,
            runs,
            total_matching,
            has_more,
            counts,
        }
    }
}

/// The newest transcript link served for one run, as the stage transcript
/// URL the slice rows link to.
fn transcript_url_for(
    links: &HashMap<String, Vec<transcript::TranscriptLink>>,
    request_id: &str,
) -> Option<String> {
    let link = links.get(request_id)?.last()?;
    Some(format!(
        "/runs/{request_id}/stages/{}/transcript",
        link.stage_id
    ))
}

/// Whether `value` is exactly `sha256:` plus 64 lowercase hex digits — the
/// only shape the CAS read accepts, checked before the query.
fn is_artifact_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// The digest of the newest `tickets` stage artifact recorded by these
/// timeline events, when there is one.
fn tickets_artifact_digest(events: &[TimelineEvent]) -> Option<String> {
    events.iter().rev().find_map(|event| match event {
        TimelineEvent::Stage {
            name, artifacts, ..
        } if name == TICKETS_STAGE => artifacts
            .iter()
            .rev()
            .find(|digest| is_artifact_digest(digest))
            .cloned(),
        _ => None,
    })
}

/// Reads and parses the ordered slices a plan's `tickets` stage artifact
/// declares. Missing detail, a missing artifact, an unreadable CAS row and
/// a malformed artifact all degrade to an empty slice list — never an
/// error: the projection falls back to a plan-only rollup.
async fn plan_slice_specs_from_detail(
    state: &DashboardState,
    detail: &RunDetail,
) -> Vec<PlanSliceSpec> {
    let Some(digest) = tickets_artifact_digest(&detail.events) else {
        return Vec::new();
    };
    match state.store.artifact(&digest).await {
        Ok(Some(blob)) => parse_plan_slices(&blob.content).unwrap_or_default(),
        Ok(None) | Err(_) => Vec::new(),
    }
}

/// [`plan_slice_specs_from_detail`] for a run known only by id: the
/// existing single-run read supplies the stage artifact digests.
async fn plan_slice_specs(state: &DashboardState, plan_id: &str) -> Vec<PlanSliceSpec> {
    match state.store.show(plan_id).await {
        Ok(Some(detail)) => plan_slice_specs_from_detail(state, &detail).await,
        Ok(None) | Err(_) => Vec::new(),
    }
}

/// One plan's child executions in the same total order every projection
/// uses: `(first activity, request id)` ascending, i.e. dispatch order.
fn ordered_children<'a>(
    children_by_parent: &HashMap<String, Vec<&'a RunSummary>>,
    parent: &str,
) -> Vec<&'a RunSummary> {
    let mut children = children_by_parent
        .get(parent)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .to_vec();
    children.sort_by(|left, right| {
        (left.first_activity_at, &left.request_id)
            .cmp(&(right.first_activity_at, &right.request_id))
    });
    children
}

// ---------------------------------------------------------------------------
// Route 1: GET /api/overview.json
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub(crate) struct OverviewParams {
    scope: Option<String>,
    limit: Option<String>,
    offset: Option<String>,
}

pub(crate) async fn overview_json(
    State(state): State<DashboardState>,
    Query(params): Query<OverviewParams>,
) -> Response {
    let query = match parse_overview_query(
        params.scope.as_deref(),
        params.limit.as_deref(),
        params.offset.as_deref(),
    ) {
        Ok(query) => query,
        Err(message) => return json_error(StatusCode::BAD_REQUEST, message),
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(list) => list,
        Err(error) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to list runs: {error:?}"),
            );
        }
    };
    let now = Utc::now();
    let orphan_threshold = orphan_threshold_secs();
    let artifacts = ArtifactStore::new(state.pool.clone());

    let mut summary_by_id: HashMap<String, &RunSummary> = HashMap::new();
    let mut children_by_parent: HashMap<String, Vec<&RunSummary>> = HashMap::new();
    for s in &summaries {
        summary_by_id.insert(s.request_id.clone(), s);
        if let Some(parent) = &s.parent_request_id {
            children_by_parent
                .entry(parent.clone())
                .or_default()
                .push(s);
        }
    }

    // Assemble boards for every program run.
    let program_summaries: Vec<&RunSummary> = summaries
        .iter()
        .filter(|s| s.workflow_type == "program")
        .collect();

    let mut boards: HashMap<String, ProgramBoard> = HashMap::new();
    let mut board_errors: HashMap<String, String> = HashMap::new();
    let mut program_member_plan_ids: HashSet<String> = HashSet::new();
    let mut program_member_ids: HashSet<String> = HashSet::new();
    let mut active_exec_ids: Vec<String> = Vec::new();
    let mut spend_query_ids: Vec<String> = Vec::new();

    for prog in &program_summaries {
        spend_query_ids.push(prog.request_id.clone());
        if let Ok(uuid) = Uuid::parse_str(&prog.request_id) {
            match assemble_program_board(&state.pool, &artifacts, uuid).await {
                Ok(board) => {
                    for row in &board.rows {
                        program_member_ids.insert(row.member_id.clone());
                        if let Some(plan_id) = row.planning_request_id {
                            program_member_plan_ids.insert(plan_id.to_string());
                        }
                        for prior in &row.prior_takes {
                            program_member_plan_ids.insert(prior.planning_request_id.to_string());
                        }
                        if let Some(exec_id) = row.execution_request_id
                            && row.position.is_machine_running()
                        {
                            active_exec_ids.push(exec_id.to_string());
                        } else if let Some(plan_id) = row.planning_request_id
                            && row.position.is_machine_running()
                        {
                            active_exec_ids.push(plan_id.to_string());
                        }
                    }
                    boards.insert(prog.request_id.clone(), board);
                }
                Err(err) => {
                    // Programs still in Gate P / Gate D naturally have no
                    // ratified program-authority record yet; only surface
                    // unexpected failures.
                    if !err.contains("no ratified program-authority")
                        && !err.contains("no program record")
                    {
                        board_errors.insert(prog.request_id.clone(), err);
                    }
                }
            }
        }
    }

    // Standalone top-level tickets: `plan` runs NOT belonging to any program.
    let standalone_summaries: Vec<&RunSummary> = summaries
        .iter()
        .filter(|s| {
            s.workflow_type == "plan"
                && s.parent_request_id.is_none()
                && !program_member_plan_ids.contains(&s.request_id)
                && !program_member_ids.contains(&ticket_display_name(&s.ticket_path))
        })
        .collect();

    // Standalone plan children in the one total order the slice mapping
    // and the spend/transcript batches share.
    let mut standalone_children: HashMap<String, Vec<&RunSummary>> = HashMap::new();
    let mut slice_child_ids: Vec<String> = Vec::new();
    for s in &standalone_summaries {
        spend_query_ids.push(s.request_id.clone());
        let children = ordered_children(&children_by_parent, &s.request_id);
        for child in &children {
            spend_query_ids.push(child.request_id.clone());
            slice_child_ids.push(child.request_id.clone());
        }
        standalone_children.insert(s.request_id.clone(), children);
    }

    // Every run row carries its own spend, so the batched spend read binds
    // every summary id once.
    for s in &summaries {
        spend_query_ids.push(s.request_id.clone());
    }

    // Every in-flight run may carry a live stage signal; the program member
    // rows add the plan/exec ids they point at (deduplicated: each id is
    // bound once).
    for s in &summaries {
        if s.queue == Queue::InFlight {
            active_exec_ids.push(s.request_id.clone());
        }
    }
    let mut live_ids: Vec<String> = Vec::new();
    let mut seen_live: HashSet<String> = HashSet::new();
    for id in &active_exec_ids {
        if seen_live.insert(id.clone()) {
            live_ids.push(id.clone());
        }
    }

    // One batched attribution read serves per-request spend, live-stage
    // heartbeats, the legacy all-time total, and the execution-plane
    // capability flag; one batched envelope read serves run durations and
    // ticket summaries (NFR-3: at most 8 SQL round trips per request).
    let mut attribution_ids: Vec<String> = Vec::new();
    let mut seen_attribution: HashSet<String> = HashSet::new();
    for id in spend_query_ids.iter().chain(live_ids.iter()) {
        if seen_attribution.insert(id.clone()) {
            attribution_ids.push(id.clone());
        }
    }
    let attribution = load_overview_attribution(&state.pool, &attribution_ids, &live_ids).await;
    let heartbeats = attribution.heartbeats;
    let spend_map = attribution.spend_by_request;
    let total_spend_usd = attribution.total_spend_usd;
    let stage_ops = if attribution.has_execution_operations {
        load_stage_operations(&state.pool, &live_ids).await
    } else {
        HashMap::new()
    };
    let mut orphaned_ids: HashSet<String> = HashSet::new();
    for (id, ops) in &stage_ops {
        if open_stage_liveness(Some(ops), heartbeats.get(id), now, orphan_threshold)
            == Some(heartbeat::Liveness::Orphaned)
        {
            orphaned_ids.insert(id.clone());
        }
    }
    let daily_ceiling_usd = configured_daily_ceiling();
    let spend_probe = probe_daily_spend(&state.pool).await;

    // Batched per-run durations (the newest envelope's stage facts) and
    // ticket summaries (CAS documents + ratified manifest titles) from the
    // one envelope read; never per-run queries.
    let attempt_ids: Vec<String> = summaries.iter().map(|s| s.request_id.clone()).collect();
    let envelopes = load_overview_envelopes(&state.pool, &attempt_ids).await;
    let run_durations = run_durations_from_envelopes(&envelopes);
    let summary_targets: Vec<SummaryTarget> = summaries
        .iter()
        .map(|s| SummaryTarget {
            request_id: s.request_id.clone(),
            ticket_path: s.ticket_path.clone(),
            ticket_name: ticket_display_name(&s.ticket_path),
        })
        .collect();
    let ticket_summaries = load_ticket_summaries(&state.pool, &summary_targets, &envelopes).await;

    // MAMBO-4755-01: each standalone plan's ordered slices, read once from
    // its `tickets` stage artifact through the existing read-only CAS path
    // (`show` for the stage digests, `artifact` for the bytes — the only
    // reads that expose stage artifacts; no per-slice query is issued). A
    // plan with no evidence cannot have one, so it is not read at all.
    let mut plan_specs: HashMap<String, Vec<PlanSliceSpec>> = HashMap::new();
    for s in &standalone_summaries {
        if s.evidence_record_count == 0 {
            continue;
        }
        let specs = plan_slice_specs(&state, &s.request_id).await;
        // Cache the negative answer too: a plan with no usable artifact is
        // not read a second time when a live child asks for its slices.
        plan_specs.insert(s.request_id.clone(), specs);
    }
    let slice_transcripts = transcript::transcript_links(&state.pool, &slice_child_ids)
        .await
        .unwrap_or_default();

    // Running now: only runs genuinely executing (in flight with a live
    // stage signal), newest activity first.
    let mut running_candidates: Vec<RunningNowCandidate> = Vec::new();
    for s in &summaries {
        let live = build_live_stage(
            stage_ops.get(&s.request_id),
            heartbeats.get(&s.request_id),
            now,
            orphan_threshold,
        );
        if !is_executing_now(s.queue, live.as_ref()) {
            continue;
        }
        let Some(live) = live else {
            continue;
        };
        let parent = s
            .parent_request_id
            .as_deref()
            .and_then(|id| summary_by_id.get(id).copied());
        let ticket_name = parent.map_or_else(
            || ticket_display_name(&s.ticket_path),
            |plan| ticket_display_name(&plan.ticket_path),
        );
        let mut slice_id = None;
        let mut slice_title = None;
        let mut slice_index = None;
        let mut slice_total = None;
        if let (Some(parent_id), Some(plan)) = (s.parent_request_id.as_deref(), parent)
            && plan.workflow_type == "plan"
        {
            if !plan_specs.contains_key(parent_id) {
                let specs = plan_slice_specs(&state, parent_id).await;
                plan_specs.insert(parent_id.to_owned(), specs);
            }
            let specs = plan_specs.get(parent_id).map_or(&[][..], Vec::as_slice);
            if !specs.is_empty() {
                let siblings = ordered_children(&children_by_parent, parent_id);
                let sibling_names: Vec<PlanSliceChild> = siblings
                    .iter()
                    .map(|child| PlanSliceChild {
                        request_id: child.request_id.clone(),
                        ticket_name: ticket_display_name(&child.ticket_path),
                    })
                    .collect();
                let mapping = map_plan_slices(specs, &sibling_names);
                if let Some(position) = siblings
                    .iter()
                    .position(|child| child.request_id == s.request_id)
                    && let Some(index) = mapping.iter().position(|slot| *slot == Some(position))
                    && let Some(spec) = specs.get(index)
                {
                    slice_id = Some(spec.id.clone());
                    slice_title = Some(spec.title.clone());
                    slice_index = Some(index + 1);
                    slice_total = Some(specs.len());
                }
            }
        }
        let transcript_url = live
            .stage_id
            .as_deref()
            .map(|stage_id| format!("/runs/{}/stages/{stage_id}/transcript", s.request_id));
        let stage_id = live.stage_id.clone();
        let runtime = stage_runtime(&s.workflow_type, &live.stage_name);
        let (container_name, proxy_container_name) =
            container_identity(&s.request_id, stage_id.as_deref(), runtime);
        let latest_activity =
            live_last_signal(stage_ops.get(&s.request_id), heartbeats.get(&s.request_id))
                .map(|at| at.to_rfc3339_opts(SecondsFormat::Secs, true));
        running_candidates.push(RunningNowCandidate {
            last_activity: s.last_activity_at,
            item: RunningNowDto {
                request_id: s.request_id.clone(),
                parent_request_id: s.parent_request_id.clone(),
                ticket_name,
                slice_id,
                slice_title,
                slice_index,
                slice_total,
                stage_name: Some(live.stage_name),
                stage_id,
                runtime: runtime.to_owned(),
                container_name,
                proxy_container_name,
                latest_activity,
                attempt: Some(live.attempt),
                duration: live.elapsed,
                heartbeat_state: Some(live.state),
                last_beat_age: Some(live.last_beat_age),
                calls: live.calls,
                cost_usd: live.cost_usd,
                transcript_url,
                detail_url: format!("/runs/{}", s.request_id),
            },
        });
    }
    let running_now = order_running_now(running_candidates);

    let mut action_candidates: Vec<ActionCandidate> = Vec::new();
    let mut program_attempts: Vec<(ProgramEntryDto, AttemptMeta)> =
        Vec::with_capacity(program_summaries.len());

    for prog in &program_summaries {
        let board = boards.get(&prog.request_id);
        let (status, status_label, total, merged, active, escalated, queued) =
            classify_program_status_excluding(prog, board, &orphaned_ids);

        let mut active_members = Vec::new();
        let mut program_current: Option<(String, String, String, String)> = None;
        let mut prog_spent = spend_map.get(&prog.request_id).copied().unwrap_or(0.0);
        let mut envelope_budget = 0.0;
        let mut paused = false;
        let mut purpose = String::new();

        if let Some(b) = board {
            prog_spent = b.spent_usd;
            envelope_budget = b.envelope_budget_usd;
            paused = b.paused;
            purpose = truncate_summary(&b.purpose);

            for row in &b.rows {
                let live = if row.position.is_machine_running() {
                    let target_id = board_row_target_id(row);
                    let orphaned = target_id
                        .as_deref()
                        .is_some_and(|id| orphaned_ids.contains(id));
                    if orphaned {
                        None
                    } else {
                        let live = target_id.as_deref().and_then(|id| {
                            build_live_stage(
                                stage_ops.get(id),
                                heartbeats.get(id),
                                now,
                                orphan_threshold,
                            )
                        });
                        active_members.push(ActiveMemberPillDto {
                            member_id: row.member_id.clone(),
                            position: row.position.as_str().to_owned(),
                            live_stage: live.as_ref().map(|l| l.stage_name.clone()),
                            calls: live.as_ref().map_or(0, |l| l.calls),
                            model: live.as_ref().and_then(|l| l.model.clone()),
                        });
                        live
                    }
                } else {
                    None
                };
                if program_current.is_none()
                    && let Some(stage) = live
                {
                    program_current = Some((
                        row.member_id.clone(),
                        stage.stage_name,
                        stage.elapsed,
                        stage.last_beat_age,
                    ));
                }

                let (wait_kind, wait_text, wait_cmd) = waiting_details(row, b.paused, b.program_id);
                if wait_kind == "human"
                    && let Some(cmd) = wait_cmd
                {
                    let req_id = row
                        .execution_request_id
                        .or(row.planning_request_id)
                        .map_or_else(|| prog.request_id.clone(), |u| u.to_string());
                    let row_paused = b.paused
                        && (row.position.is_machine_running()
                            || matches!(row.position, BoardPosition::Queued { .. }));
                    let resolved_parked = matches!(
                        row.position,
                        BoardPosition::Escalated {
                            disposition: EscalationDisposition::Accepted
                                | EscalationDisposition::Rejected,
                            ..
                        }
                    );
                    let age_seconds = (now - prog.last_activity_at).num_seconds();
                    action_candidates.push(ActionCandidate {
                        source_entry_id: prog.request_id.clone(),
                        bucket: classify_action_bucket(row_paused, resolved_parked, age_seconds),
                        item: ActionItemDto {
                            kind: "member".to_owned(),
                            title: format!(
                                "{} · {}",
                                ticket_display_name(&prog.ticket_path),
                                row.member_id
                            ),
                            subtitle: wait_text,
                            program_id: Some(prog.request_id.clone()),
                            request_id: req_id,
                            member_id: Some(row.member_id.clone()),
                            command: cmd,
                            age: relative_age(now, prog.last_activity_at),
                        },
                    });
                }
            }
        } else if prog.queue == Queue::AwaitingRatification {
            let cmd = match prog.sub_status {
                SubStatus::AwaitingPrdRatification => format!(
                    "mambo approve prd {} --approver operator/mario-guerra",
                    prog.request_id
                ),
                _ => format!(
                    "MAMBO_LOCAL_PUBLISH_REPO=\"$PWD\" mambo approve dag {} --approver operator/mario-guerra",
                    prog.request_id
                ),
            };
            let age_seconds = (now - prog.last_activity_at).num_seconds();
            action_candidates.push(ActionCandidate {
                source_entry_id: prog.request_id.clone(),
                bucket: classify_action_bucket(false, false, age_seconds),
                item: ActionItemDto {
                    kind: "program".to_owned(),
                    title: ticket_display_name(&prog.ticket_path),
                    subtitle: status_label.clone(),
                    program_id: Some(prog.request_id.clone()),
                    request_id: prog.request_id.clone(),
                    member_id: None,
                    command: cmd,
                    age: relative_age(now, prog.last_activity_at),
                },
            });
        }

        let slice_progress = match program_current {
            Some((member_id, stage, duration, heartbeat_age)) => SliceProgressDto {
                completed: merged,
                total,
                current_slice_id: Some(member_id),
                current_stage: Some(stage),
                current_duration: Some(duration),
                current_heartbeat_age: Some(heartbeat_age),
            },
            None => SliceProgressDto {
                completed: merged,
                total,
                ..SliceProgressDto::empty()
            },
        };

        let all_members_merged = board.is_some_and(|b| {
            !b.rows.is_empty()
                && b.rows
                    .iter()
                    .all(|row| matches!(row.position, BoardPosition::Merged { .. }))
        });
        let run_status = classify_run_status(prog, &status, all_members_merged);
        let ticket_name = ticket_display_name(&prog.ticket_path);
        let ticket_summary = ticket_summaries.get(&prog.request_id).cloned().flatten();
        let duration = run_durations.get(&prog.request_id).copied().flatten();
        program_attempts.push((
            ProgramEntryDto {
                program_id: prog.request_id.clone(),
                ticket_name: ticket_name.clone(),
                ticket_path: prog.ticket_path.clone(),
                superseded: false,
                prior_attempts: 0,
                ticket_summary: ticket_summary.clone(),
                duration,
                purpose,
                status: status.clone(),
                status_label: status_label.clone(),
                member_total: total,
                member_merged: merged,
                member_active: active,
                member_escalated: escalated,
                member_queued: queued,
                paused,
                spent_usd: prog_spent,
                total_spend_usd: prog_spent,
                slice_progress,
                envelope_budget_usd: envelope_budget,
                age: relative_age(now, prog.last_activity_at),
                last_activity_at: prog
                    .last_activity_at
                    .to_rfc3339_opts(SecondsFormat::Secs, true),
                active_members,
                board_error: board_errors.remove(&prog.request_id),
            },
            AttemptMeta {
                request_id: prog.request_id.clone(),
                ticket_path: prog.ticket_path.clone(),
                epic: Some(prog.ticket_path.clone()),
                first_activity_at: prog.first_activity_at,
                last_activity_at: prog.last_activity_at,
                workflow_type: prog.workflow_type.clone(),
                ticket_name,
                program_id: Some(prog.request_id.clone()),
                status,
                status_label,
                spent_usd: prog_spent,
                run_status,
                duration,
                ticket_summary,
            },
        ));
    }

    let mut standalone_attempts: Vec<(StandaloneEntryDto, AttemptMeta)> =
        Vec::with_capacity(standalone_summaries.len());
    for s in standalone_summaries {
        let children = standalone_children
            .get(&s.request_id)
            .map_or(&[][..], Vec::as_slice);
        let specs = plan_specs.get(&s.request_id).map_or(&[][..], Vec::as_slice);

        let plan_spend = spend_map.get(&s.request_id).copied().unwrap_or(0.0);
        let children_spend: f64 = children
            .iter()
            .map(|child| spend_map.get(&child.request_id).copied().unwrap_or(0.0))
            .sum();

        // Liveness: the plan's own open stage or a live child keeps it
        // active; a historical `execution-dispatched` narration whose
        // children are all terminal is never active.
        let plan_live_stage = build_live_stage(
            stage_ops.get(&s.request_id),
            heartbeats.get(&s.request_id),
            now,
            orphan_threshold,
        );
        let plan_orphaned = open_stage_liveness(
            stage_ops.get(&s.request_id),
            heartbeats.get(&s.request_id),
            now,
            orphan_threshold,
        ) == Some(heartbeat::Liveness::Orphaned);
        let mut live_stage = plan_live_stage.clone();
        let mut any_child_live = false;
        let child_facts: Vec<SliceChildFacts> = children
            .iter()
            .map(|child| {
                let live = build_live_stage(
                    stage_ops.get(&child.request_id),
                    heartbeats.get(&child.request_id),
                    now,
                    orphan_threshold,
                );
                let child_orphaned = open_stage_liveness(
                    stage_ops.get(&child.request_id),
                    heartbeats.get(&child.request_id),
                    now,
                    orphan_threshold,
                ) == Some(heartbeat::Liveness::Orphaned);
                any_child_live = any_child_live
                    || (child.queue == Queue::InFlight && !child_orphaned)
                    || live.is_some();
                if live_stage.is_none() {
                    live_stage = live.clone();
                }
                slice_child_facts(
                    child,
                    live.as_ref(),
                    spend_map.get(&child.request_id).copied().unwrap_or(0.0),
                    transcript_url_for(&slice_transcripts, &child.request_id),
                )
            })
            .collect();
        let slices_completed = child_facts.iter().filter(|child| child.completed).count();
        let slices_total = specs.len().max(children.len());
        let all_slices_completed = !children.is_empty()
            && slices_completed == slices_total
            && children.iter().all(|child| {
                child.queue == Queue::Terminal && child.sub_status == SubStatus::Completed
            });
        let liveness = classify_plan_liveness(
            s.queue,
            &s.sub_status,
            plan_live_stage.is_some(),
            plan_orphaned,
            any_child_live,
            all_slices_completed,
        );
        let (status, status_label) =
            classify_standalone_liveness_status(s, liveness, slices_total, slices_completed);
        let projection = project_plan_slices(specs, &child_facts);

        let spent = plan_spend + children_spend;
        if status == "needs-move" {
            let cmd = if s.queue == Queue::AwaitingRatification {
                format!(
                    "mambo approve plan {} --approver operator/mario-guerra",
                    s.request_id
                )
            } else {
                format!(
                    "mambo escalation resolve {} --decision accept|reject --author operator/mario-guerra --reason \"...\"",
                    s.request_id
                )
            };
            let age_seconds = (now - s.last_activity_at).num_seconds();
            // A standalone plan's escalation is neither a paused program
            // nor a resolved-parked ruling; age alone decides whether it
            // still reads as live work.
            action_candidates.push(ActionCandidate {
                source_entry_id: s.request_id.clone(),
                bucket: classify_action_bucket(
                    s.sub_status == SubStatus::Paused,
                    false,
                    age_seconds,
                ),
                item: ActionItemDto {
                    kind: "standalone".to_owned(),
                    title: ticket_display_name(&s.ticket_path),
                    subtitle: status_label.clone(),
                    program_id: None,
                    request_id: s.request_id.clone(),
                    member_id: None,
                    command: cmd,
                    age: relative_age(now, s.last_activity_at),
                },
            });
        }

        let run_status = classify_run_status(s, &status, false);
        let ticket_name = ticket_display_name(&s.ticket_path);
        let ticket_summary = ticket_summaries.get(&s.request_id).cloned().flatten();
        let duration = run_durations.get(&s.request_id).copied().flatten();
        standalone_attempts.push((
            StandaloneEntryDto {
                short_id: short_request_id(&s.request_id),
                request_id: s.request_id.clone(),
                ticket_name: ticket_name.clone(),
                ticket_path: s.ticket_path.clone(),
                superseded: false,
                prior_attempts: 0,
                ticket_summary: ticket_summary.clone(),
                duration,
                risk_tier: s.risk_tier.clone(),
                queue: s.queue.to_string(),
                sub_status: s.sub_status.label().to_owned(),
                status: status.clone(),
                status_label: status_label.clone(),
                live_stage: live_stage.as_ref().map(|l| l.stage_name.clone()),
                live_calls: live_stage.as_ref().map_or(0, |l| l.calls),
                live: live_stage,
                child_count: children.len(),
                spent_usd: spent,
                total_spend_usd: spent,
                slices: projection.slices,
                slice_progress: projection.progress,
                age: relative_age(now, s.last_activity_at),
                last_activity_at: s
                    .last_activity_at
                    .to_rfc3339_opts(SecondsFormat::Secs, true),
            },
            AttemptMeta {
                request_id: s.request_id.clone(),
                ticket_path: s.ticket_path.clone(),
                epic: None,
                first_activity_at: s.first_activity_at,
                last_activity_at: s.last_activity_at,
                workflow_type: s.workflow_type.clone(),
                ticket_name,
                program_id: None,
                status,
                status_label,
                spent_usd: spent,
                run_status,
                duration,
                ticket_summary,
            },
        ));
    }

    let mut entry_metas: HashMap<String, AttemptMeta> = program_attempts
        .iter()
        .map(|(_, meta)| meta)
        .chain(standalone_attempts.iter().map(|(_, meta)| meta))
        .map(|meta| (meta.request_id.clone(), meta.clone()))
        .collect();
    let run_metas: Vec<AttemptMeta> = summaries
        .iter()
        .map(|s| {
            if let Some(meta) = entry_metas.remove(&s.request_id) {
                return meta;
            }
            let epic = s
                .parent_request_id
                .as_deref()
                .and_then(|parent| summary_by_id.get(parent))
                .map(|parent| parent.ticket_path.clone());
            let (status, status_label) = if orphaned_ids.contains(&s.request_id) {
                ("failed".to_owned(), "Orphaned".to_owned())
            } else {
                let (status, label) = classify_standalone_status(s);
                (status.to_owned(), label)
            };
            let run_status = classify_run_status(s, &status, false);
            AttemptMeta {
                request_id: s.request_id.clone(),
                ticket_path: s.ticket_path.clone(),
                epic,
                first_activity_at: s.first_activity_at,
                last_activity_at: s.last_activity_at,
                workflow_type: s.workflow_type.clone(),
                ticket_name: ticket_display_name(&s.ticket_path),
                program_id: None,
                status,
                status_label,
                spent_usd: spend_map.get(&s.request_id).copied().unwrap_or(0.0),
                run_status,
                duration: run_durations.get(&s.request_id).copied().flatten(),
                ticket_summary: ticket_summaries.get(&s.request_id).cloned().flatten(),
            }
        })
        .collect();
    let model = OverviewReadModel::assemble(
        running_now,
        program_attempts,
        standalone_attempts,
        run_metas,
        action_candidates,
        query,
        now,
    );

    Json(OverviewResponse {
        generated_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
        counts: model.counts,
        total_spend_usd,
        spend: spend_dto(spend_probe, daily_ceiling_usd),
        running_now: model.running_now,
        needs_move: model.needs_move,
        paused_items: model.paused_items.clone(),
        paused: model.paused_items,
        runs: model.runs,
        total_matching: model.total_matching,
        has_more: model.has_more,
        programs: model.programs,
        standalone: model.standalone,
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Route 2: GET /api/programs/{program_id}.json
// ---------------------------------------------------------------------------

pub(crate) async fn program_detail_json(
    State(state): State<DashboardState>,
    Path(program_id): Path<String>,
) -> Response {
    let Ok(uuid) = Uuid::parse_str(&program_id) else {
        return json_error(StatusCode::BAD_REQUEST, "invalid program_id UUID");
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(list) => list,
        Err(error) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to list runs: {error:?}"),
            );
        }
    };
    let Some(prog_summary) = summaries.iter().find(|s| s.request_id == program_id) else {
        return json_error(StatusCode::NOT_FOUND, "program not found");
    };

    let now = Utc::now();
    let orphan_threshold = orphan_threshold_secs();
    let artifacts = ArtifactStore::new(state.pool.clone());
    let planning_generations = fetch_planning_generations(&state.pool, &program_id, now)
        .await
        .unwrap_or_default();

    let (board_opt, board_error) = match assemble_program_board(&state.pool, &artifacts, uuid).await
    {
        Ok(b) => (Some(b), None),
        Err(err) => {
            let visible_err = if err.contains("no ratified program-authority") {
                None
            } else {
                Some(err)
            };
            (None, visible_err)
        }
    };

    let (status, status_label, _, _, _, _, _) =
        classify_program_status(prog_summary, board_opt.as_ref());

    let Some(board) = board_opt else {
        let spent_map = fetch_spend(&state.pool, std::slice::from_ref(&program_id))
            .await
            .unwrap_or_default();
        return Json(ProgramDetailResponse {
            generated_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
            program_id: program_id.clone(),
            ticket_name: ticket_display_name(&prog_summary.ticket_path),
            purpose: String::new(),
            status,
            status_label,
            paused: false,
            spent_usd: spent_map.get(&program_id).copied().unwrap_or(0.0),
            envelope_budget_usd: 0.0,
            edges: Vec::new(),
            planning_generations,
            members: Vec::new(),
            board_error,
        })
        .into_response();
    };

    // Index summaries by id and parent for instant slice assembly.
    let mut summary_by_id: HashMap<String, &RunSummary> = HashMap::new();
    let mut children_by_parent: HashMap<String, Vec<&RunSummary>> = HashMap::new();
    for s in &summaries {
        summary_by_id.insert(s.request_id.clone(), s);
        if let Some(parent) = &s.parent_request_id {
            children_by_parent
                .entry(parent.clone())
                .or_default()
                .push(s);
        }
    }

    // Collect every chain id across all members for batched queries.
    let mut all_chain_ids: Vec<String> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut push_id = |id: String| {
        if seen_ids.insert(id.clone()) {
            all_chain_ids.push(id);
        }
    };

    for row in &board.rows {
        for id in &row.evidence_request_ids {
            push_id(id.to_string());
        }
        if let Some(plan_id) = row.planning_request_id {
            let pid = plan_id.to_string();
            push_id(pid.clone());
            if let Some(kids) = children_by_parent.get(&pid) {
                for kid in kids {
                    push_id(kid.request_id.clone());
                }
            }
        }
    }

    let newest_ev = fetch_evidence_newest(&state.pool, &all_chain_ids)
        .await
        .unwrap_or_default();
    let spend_map = fetch_spend(&state.pool, &all_chain_ids)
        .await
        .unwrap_or_default();
    let heartbeats = heartbeat::stage_heartbeats(&state.pool, &all_chain_ids)
        .await
        .unwrap_or_default();
    let stage_ops = state
        .store
        .stage_operations(&all_chain_ids)
        .await
        .unwrap_or_default();
    let envelope_facts = state
        .store
        .latest_envelope_facts(&all_chain_ids)
        .await
        .unwrap_or_default();

    let mut members = Vec::with_capacity(board.rows.len());
    for row in &board.rows {
        let plan_id_str = row.planning_request_id.map(|u| u.to_string());
        let exec_id_str = row.execution_request_id.map(|u| u.to_string());

        // Gather all spawned execution slice ids for this member's live take.
        let mut slice_ids: Vec<String> = Vec::new();
        let mut slice_seen: HashSet<String> = HashSet::new();
        for ev_id in &row.evidence_request_ids {
            let s = ev_id.to_string();
            if Some(&s) != plan_id_str.as_ref() && slice_seen.insert(s.clone()) {
                slice_ids.push(s);
            }
        }
        if let Some(pid) = &plan_id_str
            && let Some(kids) = children_by_parent.get(pid)
        {
            // Sort children oldest-first so Slice 1, Slice 2, Slice 3 are chronological.
            let mut sorted_kids = kids.clone();
            sorted_kids.sort_by_key(|k| k.first_activity_at);
            for kid in sorted_kids {
                if slice_seen.insert(kid.request_id.clone()) {
                    slice_ids.push(kid.request_id.clone());
                }
            }
        }

        // Compute member total spend + newest activity timestamp.
        let mut member_spent = 0.0;
        let mut last_activity: Option<DateTime<Utc>> = None;
        let mut bump_activity = |at: DateTime<Utc>| {
            last_activity = Some(match last_activity {
                Some(prev) => prev.max(at),
                None => at,
            });
        };

        let mut member_chain_ids: Vec<String> = Vec::new();
        if let Some(pid) = &plan_id_str {
            member_chain_ids.push(pid.clone());
        }
        member_chain_ids.extend(slice_ids.iter().cloned());

        for cid in &member_chain_ids {
            member_spent += spend_map.get(cid).copied().unwrap_or(0.0);
            if let Some(at) = newest_ev.get(cid) {
                bump_activity(*at);
            }
            if let Some(beats) = heartbeats.get(cid)
                && let Some(last_beat) = beats.last()
            {
                bump_activity(last_beat.last_recorded_at);
            }
        }

        let stuck = row.position.is_machine_running()
            && last_activity.is_some_and(|at| (now - at).num_seconds() >= STUCK_AFTER_SECONDS);

        let live_target = exec_id_str.as_deref().or(plan_id_str.as_deref());
        let member_live_stage = live_target.and_then(|id| {
            build_live_stage(stage_ops.get(id), heartbeats.get(id), now, orphan_threshold)
        });

        let mut slices = Vec::with_capacity(slice_ids.len());
        for (idx, sid) in slice_ids.iter().enumerate() {
            let sum = summary_by_id.get(sid).copied();
            let env = envelope_facts.get(sid);
            let ops = stage_ops.get(sid);
            let beats = heartbeats.get(sid);
            let stages = build_stage_pills(env.map(|e| &e.stages), ops, now);
            let live_stage = build_live_stage(ops, beats, now, orphan_threshold);
            let outcome_status = env
                .map(|e| e.outcome.status.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    sum.map_or_else(|| "running".to_owned(), |s| s.sub_status.label().to_owned())
                });
            let age = sum.map_or_else(
                || {
                    newest_ev
                        .get(sid)
                        .map_or_else(String::new, |at| relative_age(now, *at))
                },
                |s| relative_age(now, s.last_activity_at),
            );
            slices.push(SliceSummaryDto {
                index: idx + 1,
                request_id: sid.clone(),
                short_id: short_request_id(sid),
                queue: sum.map_or_else(|| "in-flight".to_owned(), |s| s.queue.to_string()),
                sub_status: sum.map_or_else(
                    || "dispatched".to_owned(),
                    |s| s.sub_status.label().to_owned(),
                ),
                outcome_status,
                stages,
                live_stage,
                spent_usd: spend_map.get(sid).copied().unwrap_or(0.0),
                age,
            });
        }

        let depends_on: Vec<String> = board
            .edges
            .iter()
            .filter(|e| e.from == row.member_id)
            .map(|e| e.to.clone())
            .collect();

        let (waiting_kind, waiting_text, waiting_action) =
            waiting_details(row, board.paused, board.program_id);

        let prior_takes = row
            .prior_takes
            .iter()
            .map(|pt| {
                let id = pt.planning_request_id.to_string();
                PriorTakeDto {
                    attempt: pt.attempt,
                    short_id: short_request_id(&id),
                    planning_request_id: id,
                    state: pt.state.clone(),
                }
            })
            .collect();

        members.push(MemberDetailDto {
            member_id: row.member_id.clone(),
            title: row.title.clone(),
            position: row.position.as_str().to_owned(),
            position_label: crate::board::position_label(&row.position),
            status_tone: position_tone(&row.position, stuck).to_owned(),
            stuck,
            attempt: row.attempt,
            planning_request_id: plan_id_str,
            execution_request_id: exec_id_str,
            blocked_on: row.blocked_on.clone(),
            depends_on,
            budget_usd: row.budget_usd,
            spent_usd: member_spent,
            last_activity_age: last_activity
                .map_or_else(|| "—".to_owned(), |at| relative_age(now, at)),
            waiting_kind,
            waiting_text,
            waiting_action,
            live_stage: member_live_stage,
            slices,
            prior_takes,
        });
    }

    let edges = board
        .edges
        .iter()
        .map(|e| DagEdgeDto {
            from: e.from.clone(),
            to: e.to.clone(),
        })
        .collect();

    Json(ProgramDetailResponse {
        generated_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
        program_id,
        ticket_name: ticket_display_name(&prog_summary.ticket_path),
        purpose: truncate_summary(&board.purpose),
        status,
        status_label,
        paused: board.paused,
        spent_usd: board.spent_usd,
        envelope_budget_usd: board.envelope_budget_usd,
        edges,
        planning_generations,
        members,
        board_error,
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Route 3: GET /api/runs/{request_id}.json
// ---------------------------------------------------------------------------

pub(crate) async fn run_inspector_json(
    State(state): State<DashboardState>,
    Path(request_id): Path<String>,
) -> Response {
    let detail = match state.store.show(&request_id).await {
        Ok(Some(d)) => d,
        Ok(None) => return json_error(StatusCode::NOT_FOUND, "run not found"),
        Err(error) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to load run: {error:?}"),
            );
        }
    };

    let now = Utc::now();
    let orphan_threshold = orphan_threshold_secs();
    let single_id = vec![request_id.clone()];
    let stage_ops_map = state
        .store
        .stage_operations(&single_id)
        .await
        .unwrap_or_default();
    let heartbeats_map = heartbeat::stage_heartbeats(&state.pool, &single_id)
        .await
        .unwrap_or_default();
    let tx_links_map = transcript::transcript_links(&state.pool, &single_id)
        .await
        .unwrap_or_default();

    let ops = stage_ops_map.get(&request_id);
    let beats = heartbeats_map.get(&request_id);
    let tx_links = tx_links_map.get(&request_id);

    let mut beat_by_stage_id: HashMap<&str, &StageHeartbeat> = HashMap::new();
    if let Some(list) = beats {
        for b in list {
            beat_by_stage_id.insert(b.stage_id.as_str(), b);
        }
    }
    let mut tx_by_stage_id: HashMap<&str, &transcript::TranscriptLink> = HashMap::new();
    let mut tx_by_name_attempt: HashMap<(&str, i64), &transcript::TranscriptLink> = HashMap::new();
    if let Some(list) = tx_links {
        for t in list {
            tx_by_stage_id.insert(t.stage_id.as_str(), t);
            if let (Some(name), Some(att)) = (t.stage_name.as_deref(), t.attempt) {
                tx_by_name_attempt.insert((name, att), t);
            }
        }
    }

    let mut stages: Vec<InspectorStageDto> = Vec::new();
    let mut seen_stage_ids: HashSet<String> = HashSet::new();
    let mut artifacts: Vec<ArtifactLinkDto> = Vec::new();
    let mut seen_digests: HashSet<String> = HashSet::new();
    let mut escalation: Option<EscalationDto> = None;
    let mut timeline: Vec<TimelineEventDto> = Vec::new();

    for (event_index, event) in detail.events.iter().enumerate() {
        match event {
            TimelineEvent::Stage {
                at,
                stage_id,
                name,
                verdict,
                attempts,
                started_at,
                ended_at,
                defects,
                artifacts: stage_artifacts,
                spend,
                ..
            } => {
                seen_stage_ids.insert(stage_id.clone());
                let next_started_at =
                    detail.events[event_index + 1..]
                        .iter()
                        .find_map(|next| match next {
                            TimelineEvent::Stage { started_at, .. } => Some(*started_at),
                            _ => None,
                        });
                let dur_s = stage_duration(*started_at, *ended_at, next_started_at);
                let beat = beat_by_stage_id.get(stage_id.as_str()).copied();
                let tx = tx_by_stage_id.get(stage_id.as_str()).copied();
                let status = match verdict.to_lowercase().as_str() {
                    "pass" | "accepted" | "clean" | "ok" | "go" => "pass",
                    "fail" | "rejected" | "no_go" | "blocked" => "fail",
                    "escalated" => "escalated",
                    _ => "pass",
                };
                stages.push(InspectorStageDto {
                    stage_name: name.clone(),
                    stage_id: Some(stage_id.clone()),
                    attempt: i64::try_from(*attempts).unwrap_or(1),
                    status: status.to_owned(),
                    verdict: Some(verdict.clone()),
                    duration: dur_s.map_or_else(|| "—".to_owned(), format_duration_secs),
                    calls: spend
                        .as_ref()
                        .map_or_else(|| beat.map_or(0, |b| b.calls), |sp| sp.invocations),
                    cost_usd: spend
                        .as_ref()
                        .map_or_else(|| beat.map_or(0.0, |b| b.cost_usd), |sp| sp.cost_usd),
                    model: beat.map(|b| b.model.clone()),
                    heartbeat_state: None,
                    last_beat_age: None,
                    transcript_url: tx
                        .map(|t| format!("/runs/{request_id}/stages/{}/transcript", t.stage_id)),
                    transcript_chunks: tx.map_or(0, |t| t.chunks),
                    defects: defects.clone(),
                });

                for digest in stage_artifacts {
                    if seen_digests.insert(digest.clone()) {
                        let short = digest.strip_prefix("sha256:").unwrap_or(digest);
                        artifacts.push(ArtifactLinkDto {
                            label: format!("{name} artifact"),
                            digest: digest.clone(),
                            short_digest: short[..short.len().min(12)].to_owned(),
                            url: format!("/artifacts/{digest}"),
                        });
                    }
                }

                timeline.push(TimelineEventDto {
                    kind: "stage".to_owned(),
                    recorded_at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    age: relative_age(now, *at),
                    summary: format!(
                        "{name} → {verdict} ({})",
                        dur_s.map_or_else(|| "—".to_owned(), format_duration_secs)
                    ),
                });
            }
            TimelineEvent::Approval {
                at,
                gate,
                state: app_state,
                approver,
                ..
            } => {
                timeline.push(TimelineEventDto {
                    kind: "approval".to_owned(),
                    recorded_at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    age: relative_age(now, *at),
                    summary: format!(
                        "Approval {gate} ({app_state}) by {}",
                        approver.as_deref().unwrap_or("operator")
                    ),
                });
            }
            TimelineEvent::Consumption {
                at,
                gate,
                consumer_key,
                ..
            } => {
                timeline.push(TimelineEventDto {
                    kind: "consumption".to_owned(),
                    recorded_at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    age: relative_age(now, *at),
                    summary: format!("Consumed {gate} ({consumer_key})"),
                });
            }
            TimelineEvent::Escalation {
                at,
                gate,
                iterations,
                defects,
                disposition,
            } => {
                escalation = Some(EscalationDto {
                    gate: gate.clone(),
                    iterations: *iterations,
                    defects: defects.clone(),
                    ruling: disposition.as_ref().map(|d| format!("{d:?}")),
                    resolve_command: format!(
                        "mambo escalation resolve {request_id} --decision accept|reject --author operator/mario-guerra --reason \"...\""
                    ),
                });
                timeline.push(TimelineEventDto {
                    kind: "escalation".to_owned(),
                    recorded_at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    age: relative_age(now, *at),
                    summary: format!("Escalated at {gate} ({} defect(s))", defects.len()),
                });
            }
            TimelineEvent::Disposition {
                at,
                author,
                summary,
                record_status,
                artifact_digest,
                ..
            } => {
                if seen_digests.insert(artifact_digest.clone()) {
                    let short = artifact_digest
                        .strip_prefix("sha256:")
                        .unwrap_or(artifact_digest);
                    artifacts.push(ArtifactLinkDto {
                        label: "Disposition rationale".to_owned(),
                        digest: artifact_digest.clone(),
                        short_digest: short[..short.len().min(12)].to_owned(),
                        url: format!("/artifacts/{artifact_digest}"),
                    });
                }
                timeline.push(TimelineEventDto {
                    kind: "disposition".to_owned(),
                    recorded_at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    age: relative_age(now, *at),
                    summary: format!(
                        "Disposition {record_status} by {author}{}",
                        summary
                            .as_deref()
                            .map_or_else(String::new, |s| format!(": {s}"))
                    ),
                });
            }
            TimelineEvent::Resume { at, basis, .. } => {
                timeline.push(TimelineEventDto {
                    kind: "resume".to_owned(),
                    recorded_at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    age: relative_age(now, *at),
                    summary: format!("Resumed ({basis})"),
                });
            }
            TimelineEvent::UnreadableRecord {
                at, seq, detail, ..
            } => {
                timeline.push(TimelineEventDto {
                    kind: "error".to_owned(),
                    recorded_at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                    age: relative_age(now, *at),
                    summary: format!("Unreadable record seq {seq}: {detail}"),
                });
            }
            TimelineEvent::UnattributedStageSpend { .. } => {}
        }
    }

    // Append any in-progress stage operations not yet in evidence.
    if let Some(op_list) = ops {
        for op in op_list {
            if !op.completed {
                let dur_s = (now - op.dispatched_at).num_seconds().max(0);
                let tx = tx_by_name_attempt
                    .get(&(op.stage_name.as_str(), op.attempt))
                    .copied();
                let beat = tx
                    .and_then(|t| beat_by_stage_id.get(t.stage_id.as_str()).copied())
                    .or_else(|| beats.and_then(|list| list.last()));
                let hb_state = match heartbeat::classify(now, beat.map(|b| b.last_recorded_at)) {
                    HeartbeatState::Starting => "starting",
                    HeartbeatState::Active => "active",
                    HeartbeatState::Stalled => "stalled",
                };
                stages.push(InspectorStageDto {
                    stage_name: op.stage_name.clone(),
                    stage_id: tx
                        .map(|t| t.stage_id.clone())
                        .or_else(|| beat.map(|b| b.stage_id.clone())),
                    attempt: op.attempt,
                    status: "active".to_owned(),
                    verdict: None,
                    duration: format_duration_secs(dur_s),
                    calls: beat.map_or(0, |b| b.calls),
                    cost_usd: beat.map_or(0.0, |b| b.cost_usd),
                    model: beat.map(|b| b.model.clone()),
                    heartbeat_state: Some(hb_state.to_owned()),
                    last_beat_age: beat.map(|b| relative_age(now, b.last_recorded_at)),
                    transcript_url: tx
                        .map(|t| format!("/runs/{request_id}/stages/{}/transcript", t.stage_id)),
                    transcript_chunks: tx.map_or(0, |t| t.chunks),
                    defects: Vec::new(),
                });
            }
        }
    }

    // If this run has transcript links not attached to any stage yet (e.g.
    // program-chain stages or live planning), surface them cleanly.
    if let Some(list) = tx_links {
        for tx in list {
            if !seen_stage_ids.contains(&tx.stage_id)
                && !stages
                    .iter()
                    .any(|s| s.stage_id.as_deref() == Some(tx.stage_id.as_str()))
            {
                let beat = beat_by_stage_id.get(tx.stage_id.as_str()).copied();
                let dur_s = (tx.last_captured_at - tx.first_captured_at)
                    .num_seconds()
                    .max(0);
                stages.push(InspectorStageDto {
                    stage_name: tx.stage_name.clone().unwrap_or_else(|| "stage".to_owned()),
                    stage_id: Some(tx.stage_id.clone()),
                    attempt: tx.attempt.unwrap_or(1),
                    status: if tx.open.unwrap_or(false) {
                        "active".to_owned()
                    } else {
                        "pass".to_owned()
                    },
                    verdict: None,
                    duration: format_duration_secs(dur_s),
                    calls: beat.map_or(0, |b| b.calls),
                    cost_usd: beat.map_or(0.0, |b| b.cost_usd),
                    model: beat.map(|b| b.model.clone()),
                    heartbeat_state: if tx.open.unwrap_or(false) {
                        Some(
                            match heartbeat::classify(now, Some(tx.last_captured_at)) {
                                HeartbeatState::Starting => "starting",
                                HeartbeatState::Active => "active",
                                HeartbeatState::Stalled => "stalled",
                            }
                            .to_owned(),
                        )
                    } else {
                        None
                    },
                    last_beat_age: Some(relative_age(now, tx.last_captured_at)),
                    transcript_url: Some(format!(
                        "/runs/{request_id}/stages/{}/transcript",
                        tx.stage_id
                    )),
                    transcript_chunks: tx.chunks,
                    defects: Vec::new(),
                });
            }
        }
    }

    // Spawned child execution slices (when inspecting a `plan` run).
    let child_ids = state
        .store
        .dispatched_executions(&request_id)
        .await
        .unwrap_or_default();
    let mut children = Vec::new();
    // MAMBO-4755-01: ordered plan slices, rolled-up spend, and the slice
    // identity of an inspected child execution.
    let mut slices: Vec<PlanSliceDto> = Vec::new();
    let mut slice_progress = SliceProgressDto::empty();
    let mut slice_id: Option<String> = None;
    let mut slice_index: Option<usize> = None;
    let mut slice_total: Option<usize> = None;
    let mut child_ops: HashMap<String, Vec<StageOperation>> = HashMap::new();
    let mut child_beats: HashMap<String, Vec<StageHeartbeat>> = HashMap::new();
    let mut child_spend: HashMap<String, f64> = HashMap::new();
    if !child_ids.is_empty() {
        child_ops = state
            .store
            .stage_operations(&child_ids)
            .await
            .unwrap_or_default();
        child_beats = heartbeat::stage_heartbeats(&state.pool, &child_ids)
            .await
            .unwrap_or_default();
        child_spend = fetch_spend(&state.pool, &child_ids)
            .await
            .unwrap_or_default();
        let child_envs: HashMap<String, EnvelopeFacts> = state
            .store
            .latest_envelope_facts(&child_ids)
            .await
            .unwrap_or_default();
        let child_newest = fetch_evidence_newest(&state.pool, &child_ids)
            .await
            .unwrap_or_default();
        for (idx, cid) in child_ids.iter().enumerate() {
            let env = child_envs.get(cid);
            let ops_c = child_ops.get(cid);
            let beats_c = child_beats.get(cid);
            children.push(SliceSummaryDto {
                index: idx + 1,
                request_id: cid.clone(),
                short_id: short_request_id(cid),
                queue: if ops_c.is_some_and(|l| l.iter().any(|o| !o.completed)) {
                    "in-flight".to_owned()
                } else {
                    "terminal".to_owned()
                },
                sub_status: env
                    .map(|e| e.outcome.status.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "running".to_owned()),
                outcome_status: env
                    .map(|e| e.outcome.status.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "running".to_owned()),
                stages: build_stage_pills(env.map(|e| &e.stages), ops_c, now),
                live_stage: build_live_stage(ops_c, beats_c, now, orphan_threshold),
                spent_usd: child_spend.get(cid).copied().unwrap_or(0.0),
                age: child_newest
                    .get(cid)
                    .map_or_else(String::new, |at| relative_age(now, *at)),
            });
        }
    }

    let children_spend: f64 = child_spend.values().copied().sum();

    // The plan's own `tickets` artifact declares its ordered slices: the
    // same order and mapping the overview's ticket entry uses, with the
    // dispatched children linked by ticket name. Runs before any child is
    // dispatched still project their pending slices.
    if detail.summary.workflow_type == "plan" {
        let specs = plan_slice_specs_from_detail(&state, &detail).await;
        if !specs.is_empty() {
            let listing = state
                .store
                .list(&RunsFilter::default())
                .await
                .unwrap_or_default();
            let mut linked: Vec<&RunSummary> = Vec::new();
            let mut orphans: Vec<String> = Vec::new();
            for id in &child_ids {
                match listing.iter().find(|run| &run.request_id == id) {
                    Some(run) => linked.push(run),
                    None => orphans.push(id.clone()),
                }
            }
            linked.sort_by(|left, right| {
                (left.first_activity_at, &left.request_id)
                    .cmp(&(right.first_activity_at, &right.request_id))
            });
            let child_transcripts = transcript::transcript_links(&state.pool, &child_ids)
                .await
                .unwrap_or_default();
            let mut facts: Vec<SliceChildFacts> = linked
                .iter()
                .map(|child| {
                    let live = build_live_stage(
                        child_ops.get(&child.request_id),
                        child_beats.get(&child.request_id),
                        now,
                        orphan_threshold,
                    );
                    slice_child_facts(
                        child,
                        live.as_ref(),
                        child_spend.get(&child.request_id).copied().unwrap_or(0.0),
                        transcript_url_for(&child_transcripts, &child.request_id),
                    )
                })
                .collect();
            for id in &orphans {
                facts.push(SliceChildFacts {
                    request_id: id.clone(),
                    ticket_name: String::new(),
                    status: "unknown".to_owned(),
                    stage: None,
                    heartbeat_state: None,
                    heartbeat_age: None,
                    duration: "—".to_owned(),
                    spent_usd: child_spend.get(id).copied().unwrap_or(0.0),
                    transcript_url: transcript_url_for(&child_transcripts, id),
                    live: false,
                    completed: false,
                });
            }
            let projection = project_plan_slices(&specs, &facts);
            slices = projection.slices;
            slice_progress = projection.progress;
        }
    }

    // An execution dispatched by a plan declares which slice it is: the
    // same artifact order and mapping the plan's own projection uses, so
    // the two views can never disagree. Nulls for every run that is not a
    // planned slice.
    if let Some(parent_id) = detail.summary.parent_request_id.clone()
        && let Ok(Some(parent_detail)) = state.store.show(&parent_id).await
    {
        let specs = plan_slice_specs_from_detail(&state, &parent_detail).await;
        if !specs.is_empty() {
            let listing = state
                .store
                .list(&RunsFilter::default())
                .await
                .unwrap_or_default();
            let mut siblings: Vec<&RunSummary> = listing
                .iter()
                .filter(|run| run.parent_request_id.as_deref() == Some(parent_id.as_str()))
                .collect();
            siblings.sort_by(|left, right| {
                (left.first_activity_at, &left.request_id)
                    .cmp(&(right.first_activity_at, &right.request_id))
            });
            let sibling_names: Vec<PlanSliceChild> = siblings
                .iter()
                .map(|sibling| PlanSliceChild {
                    request_id: sibling.request_id.clone(),
                    ticket_name: ticket_display_name(&sibling.ticket_path),
                })
                .collect();
            let mapping = map_plan_slices(&specs, &sibling_names);
            if let Some(position) = siblings
                .iter()
                .position(|sibling| sibling.request_id == request_id)
                && let Some(index) = mapping.iter().position(|slot| *slot == Some(position))
                && let Some(spec) = specs.get(index)
            {
                slice_id = Some(spec.id.clone());
                slice_index = Some(index + 1);
                slice_total = Some(specs.len());
            }
        }
    }

    let dur_secs = (detail.summary.last_activity_at - detail.summary.first_activity_at)
        .num_seconds()
        .max(0);

    Json(RunInspectorResponse {
        generated_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
        short_id: short_request_id(&request_id),
        detail_url: format!("/runs/{request_id}"),
        request_id,
        workflow_type: detail.summary.workflow_type.clone(),
        ticket_name: ticket_display_name(&detail.summary.ticket_path),
        ticket_path: detail.summary.ticket_path.clone(),
        risk_tier: detail.summary.risk_tier.clone(),
        queue: detail.summary.queue.to_string(),
        sub_status: detail.summary.sub_status.label().to_owned(),
        parent_request_id: detail.summary.parent_request_id.clone(),
        slice_id,
        slice_index,
        slice_total,
        age: relative_age(now, detail.summary.last_activity_at),
        duration: format_duration_secs(dur_secs),
        spend: RunSpendDto {
            cost_usd: detail.spend.cost_usd,
            input_tokens: detail.spend.input_tokens,
            cached_input_tokens: detail.spend.cached_input_tokens,
            output_tokens: detail.spend.output_tokens,
            invocations: detail.spend.invocations,
        },
        total_spend_usd: detail.spend.cost_usd + children_spend,
        slices,
        slice_progress,
        stages,
        escalation,
        children,
        artifacts,
        events: timeline,
    })
    .into_response()
}

// ---------------------------------------------------------------------------
// Route 4: GET /api/runs/{request_id}/transcript/{stage_id}.json
// ---------------------------------------------------------------------------

pub(crate) async fn transcript_tail_json(
    State(state): State<DashboardState>,
    Path((request_id, stage_id)): Path<(String, String)>,
    Query(query): Query<TranscriptQuery>,
) -> Response {
    let after_seq = match transcript::parse_after_seq(query.after_seq.as_deref()) {
        Ok(after_seq) => after_seq,
        Err(transcript::BadRequest) => {
            return json_error(StatusCode::BAD_REQUEST, "after_seq must be an integer");
        }
    };
    let Ok(request_uuid) = Uuid::parse_str(&request_id) else {
        return json_error(StatusCode::NOT_FOUND, "transcript not found");
    };
    // The route pattern carries no static suffix (axum's matcher has no
    // dynamic suffixes), so the documented `…/transcript/{stage_id}.json`
    // form arrives with the suffix attached to the stage id: strip it so
    // both URL forms address the same stage.
    let stage_id = stage_id
        .strip_suffix(".json")
        .unwrap_or(&stage_id)
        .to_owned();
    match transcript::transcript_tail_page(&state.pool, &request_id, &stage_id, after_seq).await {
        Ok(Some(page)) => {
            let runtime = transcript::runtime_for_stage(&page.stage_name);
            let (container_name, proxy_container_name) =
                transcript::container_names(&request_uuid, &stage_id, runtime);
            let lines = transcript::classified_lines(&page.chunks)
                .into_iter()
                .map(|line| TranscriptLineDto {
                    seq: line.seq,
                    kind: line.kind.to_owned(),
                    text: line.text,
                })
                .collect();
            Json(TranscriptTailResponse {
                full_url: format!("/runs/{request_id}/stages/{stage_id}/transcript"),
                request_id,
                stage_id,
                stage_name: page.stage_name,
                attempt: page.attempt,
                open: !page.stage_closed,
                stage_closed: page.stage_closed,
                total_chunks: page.total_chunks,
                next_seq: page.next_seq,
                runtime: runtime.as_str().to_owned(),
                container_name,
                proxy_container_name,
                chunks: page
                    .chunks
                    .into_iter()
                    .map(|(seq, content)| TranscriptChunkDto { seq, content })
                    .collect(),
                lines,
            })
            .into_response()
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, "transcript not found"),
        Err(error) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to read transcript: {error}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic fixture instant `offset` seconds past the base.
    fn at(offset: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_766_992_800 + offset, 0).expect("timestamp in range")
    }

    fn summary(
        request_id: &str,
        parent: Option<&str>,
        ticket_path: &str,
        queue: Queue,
        sub_status: SubStatus,
    ) -> RunSummary {
        RunSummary {
            request_id: request_id.to_owned(),
            program_activity: None,
            parent_request_id: parent.map(str::to_owned),
            workflow_type: "plan".to_owned(),
            ticket_path: ticket_path.to_owned(),
            risk_tier: "tier-2".to_owned(),
            queue,
            sub_status,
            first_activity_at: at(0),
            last_activity_at: at(60),
            evidence_record_count: 3,
        }
    }

    fn stage(name: &str, state: &str, elapsed: &str, beat_age: &str) -> LiveStageDto {
        LiveStageDto {
            stage_name: name.to_owned(),
            stage_id: Some("stage-1".to_owned()),
            attempt: 1,
            calls: 4,
            cost_usd: 0.25,
            model: Some("model".to_owned()),
            state: state.to_owned(),
            last_beat_age: beat_age.to_owned(),
            elapsed: elapsed.to_owned(),
        }
    }

    fn running_item(request_id: &str, ticket_name: &str) -> RunningNowDto {
        RunningNowDto {
            request_id: request_id.to_owned(),
            parent_request_id: None,
            ticket_name: ticket_name.to_owned(),
            slice_id: None,
            slice_title: None,
            slice_index: None,
            slice_total: None,
            stage_name: Some("code".to_owned()),
            stage_id: Some("stage-1".to_owned()),
            runtime: "sandbox".to_owned(),
            container_name: Some(format!("mambo-plane-a-{request_id}-stage-1")),
            proxy_container_name: Some(format!("mambo-plane-a-proxy-{request_id}-stage-1")),
            latest_activity: Some("2025-12-29T07:20:00Z".to_owned()),
            attempt: Some(1),
            duration: "1m 00s".to_owned(),
            heartbeat_state: Some("active".to_owned()),
            last_beat_age: Some("10s ago".to_owned()),
            calls: 3,
            cost_usd: 0.4,
            transcript_url: None,
            detail_url: format!("/runs/{request_id}"),
        }
    }

    fn child_facts(
        request_id: &str,
        ticket_name: &str,
        live: Option<&LiveStageDto>,
        spent_usd: f64,
    ) -> SliceChildFacts {
        let summary = summary(
            request_id,
            Some("plan"),
            &format!("docs/tickets/phase-1/{ticket_name}.md"),
            if live.is_some() {
                Queue::InFlight
            } else {
                Queue::Terminal
            },
            if live.is_some() {
                SubStatus::ExecutionDispatched
            } else {
                SubStatus::Completed
            },
        );
        slice_child_facts(&summary, live, spent_usd, None)
    }

    // -- (b) multi-slice parsing -------------------------------------------

    #[test]
    fn parses_ordered_member_headings_from_a_tickets_artifact() {
        let artifact = "# MAMBO-100: Parent ticket\n\npreamble text\n\n\
                        # MAMBO-100-B: Second slice\nbody b\n\
                        # MAMBO-100-A: First slice\nbody a\n";
        let slices = parse_plan_slices(artifact.as_bytes()).expect("artifact parses");
        assert_eq!(
            slices,
            vec![
                PlanSliceSpec {
                    id: "MAMBO-100-B".to_owned(),
                    title: "Second slice".to_owned(),
                },
                PlanSliceSpec {
                    id: "MAMBO-100-A".to_owned(),
                    title: "First slice".to_owned(),
                },
            ],
            "member headings keep document order verbatim"
        );
    }

    #[test]
    fn member_headings_inside_fenced_code_blocks_are_not_slices() {
        let artifact = "# MAMBO-100: Parent ticket\n\n\
                        Example decomposition:\n\n\
                        ```markdown\n\
                        # MAMBO-100-EXAMPLE: quoted in a fence\n\
                        ```\n\n\
                        # MAMBO-100-A: Real slice\nbody\n";
        let slices = parse_plan_slices(artifact.as_bytes()).expect("artifact parses");
        assert_eq!(
            slices
                .iter()
                .map(|slice| slice.id.as_str())
                .collect::<Vec<_>>(),
            vec!["MAMBO-100-A"],
            "a heading quoted inside a fence is example text, never a slice"
        );
    }

    #[test]
    fn duplicate_member_headings_fail_closed_to_no_slices() {
        let artifact = "# MAMBO-100: Parent ticket\n\n\
                        # MAMBO-100-A: First slice\nbody\n\
                        # MAMBO-100-A: Duplicated slice\nbody\n";
        assert_eq!(
            parse_plan_slices(artifact.as_bytes()),
            Err(SliceParseError::DuplicateMember("MAMBO-100-A".to_owned()))
        );
        let projection =
            project_plan_slices(&[], &[child_facts("exec-a", "MAMBO-100-A", None, 0.5)]);
        assert!(projection.slices.is_empty());
        assert_eq!(projection.progress, SliceProgressDto::empty());
    }

    #[test]
    fn malformed_artifacts_degrade_to_empty_slices_and_plan_only_rollup() {
        assert_eq!(
            parse_plan_slices(b"# just a heading\nno members at all\n"),
            Err(SliceParseError::NoPreamble)
        );
        assert_eq!(
            parse_plan_slices(b"# MAMBO-100: preamble only\n"),
            Err(SliceParseError::NoMembers)
        );
        assert_eq!(
            parse_plan_slices(&[0xff, 0xfe]),
            Err(SliceParseError::NotUtf8)
        );

        // The degraded projection: no slices, zeroed progress, no panic.
        let projection = project_plan_slices(&[], &[child_facts("exec-a", "unknown", None, 1.0)]);
        assert!(projection.slices.is_empty());
        assert_eq!(
            projection.progress,
            SliceProgressDto {
                completed: 0,
                total: 0,
                current_slice_id: None,
                current_stage: None,
                current_duration: None,
                current_heartbeat_age: None,
            }
        );
    }

    #[test]
    fn slice_parsing_agrees_with_the_orchestration_parser() {
        let artifact = "# MAMBO-100: Parent ticket\n\npreamble\n\n\
                        # MAMBO-100-A: First slice\nbody a\n\
                        # MAMBO-100-B: Second slice\nbody b\n";
        let ours: Vec<String> = parse_plan_slices(artifact.as_bytes())
            .expect("local parser accepts the decomposition")
            .into_iter()
            .map(|slice| slice.id)
            .collect();
        let theirs: Vec<String> =
            orchestration::execution::tickets::members("MAMBO-100", artifact.as_bytes())
                .expect("orchestration parser accepts the decomposition")
                .into_iter()
                .map(|member| member.id)
                .collect();
        assert_eq!(
            ours, theirs,
            "the read-only slice grammar is the exported one"
        );
    }

    // -- (b) mapping, ordering, rollup and spend ---------------------------

    #[test]
    fn maps_slices_by_ticket_name_then_dispatch_order() {
        let specs = vec![
            PlanSliceSpec {
                id: "MAMBO-100-A".to_owned(),
                title: "A".to_owned(),
            },
            PlanSliceSpec {
                id: "MAMBO-100-B".to_owned(),
                title: "B".to_owned(),
            },
            PlanSliceSpec {
                id: "MAMBO-100-C".to_owned(),
                title: "C".to_owned(),
            },
        ];
        let children = vec![
            PlanSliceChild {
                request_id: "exec-b".to_owned(),
                ticket_name: "MAMBO-100-B".to_owned(),
            },
            PlanSliceChild {
                request_id: "exec-unknown".to_owned(),
                ticket_name: "unknown".to_owned(),
            },
        ];
        assert_eq!(
            map_plan_slices(&specs, &children),
            vec![Some(1), Some(0), None],
            "B links by name, A takes the unnamed straggler, C stays pending"
        );
    }

    #[test]
    fn projects_ordered_slices_with_progress_and_spend() {
        let specs = vec![
            PlanSliceSpec {
                id: "MAMBO-100-A".to_owned(),
                title: "First".to_owned(),
            },
            PlanSliceSpec {
                id: "MAMBO-100-B".to_owned(),
                title: "Second".to_owned(),
            },
        ];
        let live = stage("code", "active", "12m 04s", "18s ago");
        let children = vec![
            child_facts("exec-a", "MAMBO-100-A", None, 1.50),
            child_facts("exec-b", "MAMBO-100-B", Some(&live), 0.40),
        ];
        let projection = project_plan_slices(&specs, &children);

        assert_eq!(projection.slices.len(), 2);
        assert_eq!(projection.slices[0].index, 1);
        assert_eq!(projection.slices[0].slice_id, "MAMBO-100-A");
        assert_eq!(projection.slices[0].title, "First");
        assert_eq!(projection.slices[0].status, "completed");
        assert_eq!(projection.slices[0].request_id.as_deref(), Some("exec-a"));
        assert_eq!(projection.slices[0].spent_usd, 1.50);

        assert_eq!(projection.slices[1].index, 2);
        assert_eq!(projection.slices[1].slice_id, "MAMBO-100-B");
        assert_eq!(projection.slices[1].status, "running");
        assert_eq!(projection.slices[1].stage.as_deref(), Some("code"));
        assert_eq!(
            projection.slices[1].heartbeat_state.as_deref(),
            Some("active")
        );
        assert_eq!(projection.slices[1].duration, "12m 04s");
        assert_eq!(projection.slices[1].spent_usd, 0.40);

        let total_spend: f64 = projection.slices.iter().map(|slice| slice.spent_usd).sum();
        assert_eq!(total_spend, 1.90, "the slice spend sum is the rollup");

        assert_eq!(
            projection.progress,
            SliceProgressDto {
                completed: 1,
                total: 2,
                current_slice_id: Some("MAMBO-100-B".to_owned()),
                current_stage: Some("code".to_owned()),
                current_duration: Some("12m 04s".to_owned()),
                current_heartbeat_age: Some("18s ago".to_owned()),
            }
        );
    }

    #[test]
    fn a_slice_with_no_child_execution_reads_pending() {
        let specs = vec![
            PlanSliceSpec {
                id: "MAMBO-100-A".to_owned(),
                title: "First".to_owned(),
            },
            PlanSliceSpec {
                id: "MAMBO-100-B".to_owned(),
                title: "Second".to_owned(),
            },
        ];
        let children = vec![child_facts("exec-a", "MAMBO-100-A", None, 0.75)];
        let projection = project_plan_slices(&specs, &children);
        assert_eq!(projection.slices[0].status, "completed");
        let pending = &projection.slices[1];
        assert_eq!(pending.status, "pending");
        assert_eq!(pending.request_id, None);
        assert_eq!(pending.short_id, None);
        assert_eq!(pending.spent_usd, 0.0);
        assert_eq!(pending.transcript_url, None);
        assert_eq!(projection.progress.completed, 1);
        assert_eq!(projection.progress.total, 2);
    }

    // -- (a) zombie-plan exclusion -----------------------------------------

    #[test]
    fn zombie_execution_dispatched_plan_is_never_active() {
        let plan = summary(
            "plan-zombie",
            None,
            "docs/tickets/phase-1/MAMBO-100.md",
            Queue::InFlight,
            SubStatus::ExecutionDispatched,
        );

        // In-flight narration, every child terminal and completed.
        let liveness = classify_plan_liveness(
            Queue::InFlight,
            &SubStatus::ExecutionDispatched,
            false,
            false,
            false,
            true,
        );
        assert_eq!(
            liveness,
            PlanLiveness::Historical {
                all_slices_completed: true
            }
        );
        let (status, label) = classify_standalone_liveness_status(&plan, liveness, 2, 2);
        assert_eq!(status, "completed");
        assert_eq!(label, "Completed · 2/2 slices");

        // In-flight narration with an abandoned child: historical failure.
        let liveness = classify_plan_liveness(
            Queue::InFlight,
            &SubStatus::ExecutionDispatched,
            false,
            false,
            false,
            false,
        );
        let (status, label) = classify_standalone_liveness_status(&plan, liveness, 2, 1);
        assert_eq!(status, "failed");
        assert_eq!(label, "Historical · 1/2 slices");
        assert_ne!(status, "active");

        // Its own live stage, or a live child, keeps it active.
        assert_eq!(
            classify_plan_liveness(
                Queue::InFlight,
                &SubStatus::ExecutionDispatched,
                true,
                false,
                false,
                false
            ),
            PlanLiveness::Active
        );
        assert_eq!(
            classify_plan_liveness(
                Queue::InFlight,
                &SubStatus::ExecutionDispatched,
                false,
                false,
                true,
                false
            ),
            PlanLiveness::Active
        );
        // Planning and ratification are genuinely queued, not historical.
        assert_eq!(
            classify_plan_liveness(
                Queue::InFlight,
                &SubStatus::Planning,
                false,
                false,
                false,
                false
            ),
            PlanLiveness::Active
        );
        assert_eq!(
            classify_plan_liveness(
                Queue::InFlight,
                &SubStatus::Ratified,
                false,
                false,
                false,
                false
            ),
            PlanLiveness::Active
        );
        // A queue that is not in flight keeps its own classification.
        assert_eq!(
            classify_plan_liveness(
                Queue::Terminal,
                &SubStatus::ExecutionDispatched,
                false,
                false,
                false,
                true
            ),
            PlanLiveness::NotInFlight
        );
        let terminal = summary(
            "plan-terminal",
            None,
            "docs/tickets/phase-1/MAMBO-100.md",
            Queue::Terminal,
            SubStatus::Completed,
        );
        let (status, _) =
            classify_standalone_liveness_status(&terminal, PlanLiveness::NotInFlight, 2, 2);
        assert_eq!(
            status, "completed",
            "a terminal plan keeps its queue status"
        );
    }

    #[test]
    fn executing_now_requires_in_flight_and_a_live_stage() {
        let live = stage("code", "active", "40m 00s", "12s ago");
        assert!(is_executing_now(Queue::InFlight, Some(&live)));
        assert!(
            !is_executing_now(Queue::InFlight, None),
            "a zombie plan narration carries no live stage"
        );
        assert!(
            !is_executing_now(Queue::Terminal, Some(&live)),
            "a finished run is never executing now"
        );
    }

    // -- (a) running_now ordering and empty state ---------------------------

    #[test]
    fn running_now_is_ordered_newest_activity_first() {
        let candidates = vec![
            RunningNowCandidate {
                last_activity: at(10),
                item: running_item("0000000a", "Oldest"),
            },
            RunningNowCandidate {
                last_activity: at(30),
                item: running_item("0000000c", "Tie later id"),
            },
            RunningNowCandidate {
                last_activity: at(30),
                item: running_item("0000000b", "Tie earlier id"),
            },
        ];
        let ordered = order_running_now(candidates);
        let ids: Vec<&str> = ordered
            .iter()
            .map(|item| item.request_id.as_str())
            .collect();
        assert_eq!(ids, vec!["0000000b", "0000000c", "0000000a"]);
        assert!(order_running_now(Vec::new()).is_empty());
    }

    // -- (c) paused-item separation -----------------------------------------

    #[test]
    fn paused_resolved_and_stale_actions_move_to_paused_items() {
        assert_eq!(
            classify_action_bucket(true, false, 0),
            ActionBucket::Paused,
            "a paused program is not live work"
        );
        assert_eq!(
            classify_action_bucket(false, true, 0),
            ActionBucket::Paused,
            "a resolved-parked escalation is not live work"
        );
        assert_eq!(
            classify_action_bucket(false, false, STALE_ACTION_SECONDS),
            ActionBucket::Paused,
            "an entry with a day of silence is stale"
        );
        assert_eq!(
            classify_action_bucket(false, false, STALE_ACTION_SECONDS - 1),
            ActionBucket::Live
        );

        let item = |title: &str| ActionItemDto {
            kind: "member".to_owned(),
            title: title.to_owned(),
            subtitle: String::new(),
            program_id: None,
            request_id: format!("id-{title}"),
            member_id: None,
            command: String::new(),
            age: "1m ago".to_owned(),
        };
        let (live, paused) = partition_action_items(vec![
            ActionCandidate {
                source_entry_id: "entry-a".to_owned(),
                item: item("live-a"),
                bucket: ActionBucket::Live,
            },
            ActionCandidate {
                source_entry_id: "entry-b".to_owned(),
                item: item("paused-b"),
                bucket: ActionBucket::Paused,
            },
            ActionCandidate {
                source_entry_id: "entry-c".to_owned(),
                item: item("live-c"),
                bucket: ActionBucket::Live,
            },
        ]);
        let live_titles: Vec<&str> = live.iter().map(|entry| entry.title.as_str()).collect();
        let paused_titles: Vec<&str> = paused.iter().map(|entry| entry.title.as_str()).collect();
        assert_eq!(live_titles, vec!["live-a", "live-c"]);
        assert_eq!(paused_titles, vec!["paused-b"]);
    }

    // -- security boundary: CAS digest validation ---------------------------

    #[test]
    fn only_exact_sha256_digests_are_read_from_the_cas() {
        assert!(is_artifact_digest(&format!("sha256:{}", "ab".repeat(32))));
        assert!(!is_artifact_digest("sha256:abc"));
        assert!(!is_artifact_digest(&format!("sha256:{}", "AB".repeat(32))));
        assert!(!is_artifact_digest("docs/tickets/phase-1/MAMBO-100.md"));
        assert!(!is_artifact_digest(""));
    }

    // -- MAMBO-8163-02: liveness, orphan threshold, supersession, 1:1 --------

    fn operation(
        stage_name: &str,
        dispatched_at: DateTime<Utc>,
        completed: bool,
    ) -> StageOperation {
        StageOperation {
            stage_name: stage_name.to_owned(),
            attempt: 1,
            completed,
            stage_verdict: None,
            dispatched_at,
            completed_at: None,
        }
    }

    fn beat(stage_id: &str, calls: i64, last_recorded_at: DateTime<Utc>) -> StageHeartbeat {
        StageHeartbeat {
            stage_id: stage_id.to_owned(),
            model: "test-model".to_owned(),
            calls,
            cost_usd: 0.10,
            input_tokens: 10,
            output_tokens: 2,
            last_recorded_at,
        }
    }

    fn attempt(
        request_id: &str,
        ticket_path: &str,
        first_activity: i64,
        run_status: Option<RunStatus>,
    ) -> AttemptMeta {
        AttemptMeta {
            request_id: request_id.to_owned(),
            ticket_path: ticket_path.to_owned(),
            epic: None,
            first_activity_at: at(first_activity),
            last_activity_at: at(first_activity),
            workflow_type: "plan".to_owned(),
            ticket_name: ticket_path.to_owned(),
            program_id: None,
            status: "active".to_owned(),
            status_label: "Active".to_owned(),
            spent_usd: 0.0,
            run_status,
            duration: None,
            ticket_summary: None,
        }
    }

    fn action_item(request_id: &str) -> ActionItemDto {
        ActionItemDto {
            kind: "standalone".to_owned(),
            title: request_id.to_owned(),
            subtitle: String::new(),
            program_id: None,
            request_id: request_id.to_owned(),
            member_id: None,
            command: String::new(),
            age: "1m ago".to_owned(),
        }
    }

    fn standalone_entry(request_id: &str, ticket_path: &str, status: &str) -> StandaloneEntryDto {
        StandaloneEntryDto {
            request_id: request_id.to_owned(),
            short_id: request_id.to_owned(),
            ticket_name: ticket_path.to_owned(),
            ticket_path: ticket_path.to_owned(),
            superseded: false,
            prior_attempts: 0,
            ticket_summary: None,
            duration: None,
            risk_tier: "T2".to_owned(),
            queue: "in-flight".to_owned(),
            sub_status: "planning".to_owned(),
            status: status.to_owned(),
            status_label: status.to_owned(),
            live_stage: None,
            live_calls: 0,
            live: None,
            child_count: 0,
            spent_usd: 0.0,
            total_spend_usd: 0.0,
            slices: Vec::new(),
            slice_progress: SliceProgressDto::empty(),
            age: "1m ago".to_owned(),
            last_activity_at: String::new(),
        }
    }

    fn program_entry(
        program_id: &str,
        ticket_path: &str,
        status: &str,
        member_active: usize,
    ) -> ProgramEntryDto {
        ProgramEntryDto {
            program_id: program_id.to_owned(),
            ticket_name: ticket_path.to_owned(),
            ticket_path: ticket_path.to_owned(),
            superseded: false,
            prior_attempts: 0,
            ticket_summary: None,
            duration: None,
            purpose: String::new(),
            status: status.to_owned(),
            status_label: status.to_owned(),
            member_total: member_active,
            member_merged: 0,
            member_active,
            member_escalated: 0,
            member_queued: 0,
            paused: false,
            spent_usd: 0.0,
            total_spend_usd: 0.0,
            slice_progress: SliceProgressDto::empty(),
            envelope_budget_usd: 0.0,
            age: "1m ago".to_owned(),
            last_activity_at: String::new(),
            active_members: Vec::new(),
            board_error: None,
        }
    }

    #[test]
    fn orphan_threshold_parsing_defaults_and_overrides() {
        assert_eq!(heartbeat::orphan_threshold_secs(None), 5400);
        assert_eq!(heartbeat::orphan_threshold_secs(Some("")), 5400);
        assert_eq!(heartbeat::orphan_threshold_secs(Some("   ")), 5400);
        assert_eq!(heartbeat::orphan_threshold_secs(Some("not-a-number")), 5400);
        assert_eq!(heartbeat::orphan_threshold_secs(Some("0")), 5400);
        assert_eq!(heartbeat::orphan_threshold_secs(Some("-30")), 5400);
        assert_eq!(heartbeat::orphan_threshold_secs(Some(" 600 ")), 600);
    }

    #[test]
    fn liveness_uses_last_signal_and_orphan_threshold() {
        let now = at(1_000_000);
        let threshold = heartbeat::DEFAULT_ORPHAN_THRESHOLD_SECS;
        let threshold_secs = i64::try_from(threshold).expect("threshold fits i64");

        // Zero-call Starting stage: dispatched 10s ago, no heartbeat yet.
        let starting = vec![operation(
            "code",
            now - chrono::Duration::seconds(10),
            false,
        )];
        assert_eq!(
            open_stage_liveness(Some(&starting), None, now, threshold),
            Some(heartbeat::Liveness::Live)
        );
        let live = build_live_stage(Some(&starting), None, now, threshold)
            .expect("zero-call starting stage remains live");
        assert_eq!(live.state, "starting");

        // A valid 75m (4500s) stage stays live; exactly 5400s stays live.
        let seventy_five = vec![operation(
            "code",
            now - chrono::Duration::seconds(75 * 60),
            false,
        )];
        assert!(build_live_stage(Some(&seventy_five), None, now, threshold).is_some());
        let boundary = vec![operation(
            "code",
            now - chrono::Duration::seconds(threshold_secs),
            false,
        )];
        assert_eq!(
            open_stage_liveness(Some(&boundary), None, now, threshold),
            Some(heartbeat::Liveness::Live)
        );

        // One second past the threshold is orphaned and returns None.
        let stale = vec![operation(
            "code",
            now - chrono::Duration::seconds(threshold_secs + 1),
            false,
        )];
        assert_eq!(
            open_stage_liveness(Some(&stale), None, now, threshold),
            Some(heartbeat::Liveness::Orphaned)
        );
        assert!(build_live_stage(Some(&stale), None, now, threshold).is_none());

        // last_signal = max(dispatched_at, newest_beat.last_recorded_at).
        let old_dispatch = vec![operation(
            "code",
            now - chrono::Duration::seconds(27 * 86_400),
            false,
        )];
        let fresh_beats = vec![beat("stage-1", 3, now - chrono::Duration::seconds(10))];
        assert!(
            build_live_stage(Some(&old_dispatch), Some(&fresh_beats), now, threshold).is_some(),
            "a fresh heartbeat keeps an old unclosed stage live"
        );
        let recent_dispatch = vec![operation(
            "code",
            now - chrono::Duration::seconds(10),
            false,
        )];
        let old_beats = vec![beat("stage-1", 3, now - chrono::Duration::seconds(3600))];
        assert!(
            build_live_stage(Some(&recent_dispatch), Some(&old_beats), now, threshold).is_some(),
            "dispatched_at wins when it is newer than the beat"
        );

        // Override: a 600s threshold orphans a 601s stage.
        let custom = vec![operation(
            "code",
            now - chrono::Duration::seconds(601),
            false,
        )];
        assert_eq!(
            open_stage_liveness(Some(&custom), None, now, 600),
            Some(heartbeat::Liveness::Orphaned)
        );
    }

    #[test]
    fn orphaned_plan_stage_is_classified_orphaned_not_active() {
        let plan = summary(
            "plan-orphan",
            None,
            "docs/tickets/phase-1/MAMBO-100.md",
            Queue::InFlight,
            SubStatus::Planning,
        );
        let liveness = classify_plan_liveness(
            Queue::InFlight,
            &SubStatus::Planning,
            false,
            true,
            false,
            false,
        );
        assert_eq!(liveness, PlanLiveness::Orphaned);
        let (status, label) = classify_standalone_liveness_status(&plan, liveness, 0, 0);
        assert_eq!(status, "failed");
        assert_eq!(label, "Orphaned");
    }

    #[test]
    fn supersession_is_terminal_only_and_dedup_tracks_prior_attempts() {
        // A newer in-flight retry never supersedes an earlier failure.
        let attempts = vec![
            attempt("old-escalated", "T", 10, Some(RunStatus::Escalated)),
            attempt("retry-in-flight", "T", 20, Some(RunStatus::InFlight)),
        ];
        let resolved = resolve_attempts(&attempts);
        assert!(!resolved["old-escalated"].superseded);
        assert!(!resolved["old-escalated"].kept);
        assert!(resolved["retry-in-flight"].kept);
        assert_eq!(resolved["retry-in-flight"].prior_attempts, 1);
        assert!(!resolved["retry-in-flight"].superseded);

        // A newer terminal success supersedes every older failure.
        let attempts = vec![
            attempt("old-abandoned", "T", 10, Some(RunStatus::Abandoned)),
            attempt("old-escalated", "T", 20, Some(RunStatus::Escalated)),
            attempt("new-completed", "T", 30, Some(RunStatus::Completed)),
        ];
        let resolved = resolve_attempts(&attempts);
        assert!(resolved["old-abandoned"].superseded);
        assert!(resolved["old-escalated"].superseded);
        assert!(resolved["new-completed"].kept);
        assert_eq!(resolved["new-completed"].prior_attempts, 2);
        assert!(!resolved["new-completed"].superseded);

        // Merged is terminal success too.
        let attempts = vec![
            attempt("old-escalated", "T2", 10, Some(RunStatus::Escalated)),
            attempt("new-merged", "T2", 20, Some(RunStatus::Merged)),
        ];
        let resolved = resolve_attempts(&attempts);
        assert!(resolved["old-escalated"].superseded);

        // Different ticket paths never interact; unknown paths never merge.
        let attempts = vec![
            attempt("a-escalated", "A", 10, Some(RunStatus::Escalated)),
            attempt("b-completed", "B", 20, Some(RunStatus::Completed)),
            attempt("unknown-one", runs::UNKNOWN, 1, Some(RunStatus::Escalated)),
            attempt("unknown-two", runs::UNKNOWN, 2, Some(RunStatus::Completed)),
        ];
        let resolved = resolve_attempts(&attempts);
        assert!(!resolved["a-escalated"].superseded);
        assert!(resolved["a-escalated"].kept);
        assert_eq!(resolved["a-escalated"].prior_attempts, 0);
        assert!(resolved["unknown-one"].kept);
        assert_eq!(resolved["unknown-one"].prior_attempts, 0);
    }

    #[test]
    fn run_status_mapping_binds_the_live_vocabulary() {
        let in_flight = summary("r", None, "T", Queue::InFlight, SubStatus::Planning);
        assert_eq!(
            classify_run_status(&in_flight, "active", false),
            Some(RunStatus::InFlight)
        );
        let escalated = summary(
            "r",
            None,
            "T",
            Queue::Escalated,
            SubStatus::EscalationGate("review".to_owned()),
        );
        assert_eq!(
            classify_run_status(&escalated, "needs-move", false),
            Some(RunStatus::Escalated)
        );
        let abandoned = summary("r", None, "T", Queue::Terminal, SubStatus::Abandoned);
        assert_eq!(
            classify_run_status(&abandoned, "failed", false),
            Some(RunStatus::Abandoned)
        );
        let completed = summary("r", None, "T", Queue::Terminal, SubStatus::Completed);
        assert_eq!(
            classify_run_status(&completed, "completed", false),
            Some(RunStatus::Completed)
        );
        assert_eq!(
            classify_run_status(&completed, "completed", true),
            Some(RunStatus::Merged),
            "all program members merged is the merged terminal success"
        );
        assert_eq!(
            classify_run_status(&completed, "merged", false),
            Some(RunStatus::Merged)
        );
        let awaiting = summary(
            "r",
            None,
            "T",
            Queue::AwaitingRatification,
            SubStatus::Converged,
        );
        assert_eq!(classify_run_status(&awaiting, "needs-move", false), None);
        assert_eq!(RunStatus::Merged.as_str(), "merged");
        assert_eq!(RunStatus::Completed.as_str(), "completed");
        assert_eq!(RunStatus::Escalated.as_str(), "escalated");
        assert_eq!(RunStatus::Abandoned.as_str(), "abandoned");
        assert_eq!(RunStatus::InFlight.as_str(), "in_flight");
    }

    #[test]
    fn overview_model_counts_the_serialized_arrays_one_to_one() {
        let programs = vec![
            (
                program_entry("prog-old", "docs/epics/E.md", "paused", 0),
                attempt("prog-old", "docs/epics/E.md", 5, Some(RunStatus::InFlight)),
            ),
            (
                program_entry("prog-1", "docs/epics/E.md", "active", 2),
                attempt("prog-1", "docs/epics/E.md", 10, Some(RunStatus::InFlight)),
            ),
        ];
        let standalone = vec![
            (
                standalone_entry("old", "T", "failed"),
                attempt("old", "T", 10, Some(RunStatus::Escalated)),
            ),
            (
                standalone_entry("new", "T", "completed"),
                attempt("new", "T", 20, Some(RunStatus::Completed)),
            ),
            (
                standalone_entry("other", "U", "failed"),
                attempt("other", "U", 5, Some(RunStatus::Abandoned)),
            ),
        ];
        let action_candidates = vec![
            ActionCandidate {
                source_entry_id: "old".to_owned(),
                bucket: ActionBucket::Live,
                item: action_item("old"),
            },
            ActionCandidate {
                source_entry_id: "new".to_owned(),
                bucket: ActionBucket::Live,
                item: action_item("new"),
            },
            ActionCandidate {
                source_entry_id: "other".to_owned(),
                bucket: ActionBucket::Paused,
                item: action_item("other"),
            },
            ActionCandidate {
                source_entry_id: "prog-1".to_owned(),
                bucket: ActionBucket::Paused,
                item: action_item("prog-1"),
            },
        ];
        let run_metas: Vec<AttemptMeta> = programs
            .iter()
            .map(|(_, meta)| meta)
            .chain(standalone.iter().map(|(_, meta)| meta))
            .cloned()
            .collect();
        let model = OverviewReadModel::assemble(
            vec![running_item("running-1", "R")],
            programs,
            standalone,
            run_metas,
            action_candidates,
            parse_overview_query(None, None, None).expect("default query"),
            at(100),
        );

        assert_eq!(
            model.programs.len(),
            1,
            "older program attempt deduplicated"
        );
        assert_eq!(model.programs[0].program_id, "prog-1");
        assert_eq!(model.programs[0].prior_attempts, 1);
        assert_eq!(model.standalone.len(), 2, "older attempt deduplicated");
        let kept_new = model
            .standalone
            .iter()
            .find(|entry| entry.request_id == "new")
            .expect("latest attempt kept");
        assert_eq!(kept_new.prior_attempts, 1);
        assert!(!kept_new.superseded);
        assert!(
            model
                .standalone
                .iter()
                .all(|entry| entry.request_id != "old"),
            "superseded attempt is not in the default list"
        );
        assert_eq!(
            model
                .needs_move
                .iter()
                .map(|item| item.request_id.as_str())
                .collect::<Vec<_>>(),
            vec!["new"],
            "superseded attempt is excluded from needs_move"
        );
        assert_eq!(model.paused_items.len(), 2);

        assert_eq!(model.counts.running_now, model.running_now.len());
        assert_eq!(model.counts.running_now, 1);
        assert_eq!(model.counts.needs_move, model.needs_move.len());
        assert_eq!(model.counts.needs_move, 1);
        assert_eq!(model.counts.paused, model.paused_items.len());
        assert_eq!(model.counts.paused, 2);
        assert_eq!(
            model.counts.active_lanes, 2,
            "program lanes only stay active"
        );
        assert_eq!(model.counts.active, 1);
        assert_eq!(model.counts.completed, 1);
        assert_eq!(model.counts.failed, 1);
    }

    // -- MAMBO-8163-02 pure ceiling, summary, duration and spend seams ----

    /// PID-scoped temp directory under `std::env::temp_dir()` with
    /// `remove_dir_all` cleanup on drop (no `tempfile`, no env mutation).
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("mambo-dashboard-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }

        fn path(&self) -> &StdPath {
            &self.0
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).expect("create parent");
            }
            std::fs::write(path, bytes).expect("write temp file");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn ceiling_parser_requires_the_daily_ceiling_section_and_usd_value() {
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = 12.5\n"),
            Some(12.5)
        );
        assert_eq!(parse_daily_ceiling_usd("daily_ceiling = 12.5\n"), None);
        assert_eq!(parse_daily_ceiling_usd("[other]\nusd = 12.5\n"), None);
        assert_eq!(parse_daily_ceiling_usd("[daily_ceiling]\n"), None);
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = 1.0\n[other]\n"),
            Some(1.0)
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = 1.0\nusd = 2.0\n"),
            Some(1.0),
            "the first usd value wins"
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\n[daily_ceiling_extra]\nusd = 3.0\n"),
            None,
            "a usd value after the next table is not this section's"
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = nope\n"),
            None
        );
    }

    #[test]
    fn ceiling_parser_accepts_comments_and_quotes_and_rejects_negative_non_finite() {
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = 25.0 # daily cap\n"),
            Some(25.0)
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling] # cap table\nusd = \"25.0\"\n"),
            Some(25.0)
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = '25.0' # quoted\n"),
            Some(25.0)
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = 0\n"),
            Some(0.0),
            "zero is Some(0.0), distinct from None"
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = 0.0\n"),
            Some(0.0)
        );
        assert_ne!(parse_daily_ceiling_usd("[daily_ceiling]\nusd = 0\n"), None);
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = -5.0\n"),
            None
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = -0.01 # negative\n"),
            None
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = inf\n"),
            None
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = nan\n"),
            None
        );
        assert_eq!(
            parse_daily_ceiling_usd("[daily_ceiling]\nusd = 1e999\n"),
            None
        );
    }

    #[test]
    fn routing_path_blank_or_unset_falls_back_and_is_never_empty() {
        assert_eq!(resolve_routing_path(None), "config/routing.v2.toml");
        assert_eq!(resolve_routing_path(Some("")), "config/routing.v2.toml");
        assert_eq!(resolve_routing_path(Some("   ")), "config/routing.v2.toml");
        assert_eq!(
            resolve_routing_path(Some(" config/custom.toml ")),
            "config/custom.toml"
        );
        assert!(!resolve_routing_path(None).is_empty());
    }

    #[test]
    fn load_daily_ceiling_reads_under_the_root_and_rejects_unsafe_paths() {
        let temp = TempDir::new("ceiling-load");
        temp.write(
            "config/routing.v2.toml",
            b"[daily_ceiling]\nusd = 42.5 # mounted\n",
        );
        assert_eq!(
            load_daily_ceiling(temp.path(), "config/routing.v2.toml"),
            Some(42.5)
        );
        assert_eq!(
            load_daily_ceiling(temp.path(), resolve_routing_path(None).as_str()),
            Some(42.5)
        );
        assert_eq!(load_daily_ceiling(temp.path(), "config/missing.toml"), None);

        // Absolute paths are rejected even when the target exists.
        let absolute = temp.path().join("config/routing.v2.toml");
        assert_eq!(
            load_daily_ceiling(temp.path(), absolute.to_str().expect("utf8 path")),
            None
        );
        // `..` components are rejected before any read.
        assert_eq!(
            load_daily_ceiling(temp.path(), "../config/routing.v2.toml"),
            None
        );
        assert_eq!(
            load_daily_ceiling(temp.path(), "config/../config/routing.v2.toml"),
            None
        );

        // An unreadable target (a directory in place of the file) ⇒ None.
        let directory = temp.path().join("config/as-dir.toml");
        std::fs::create_dir_all(&directory).expect("create directory");
        assert_eq!(load_daily_ceiling(temp.path(), "config/as-dir.toml"), None);

        // Invalid UTF-8 ⇒ None.
        temp.write("config/binary.toml", &[0xff, 0xfe, 0x00]);
        assert_eq!(load_daily_ceiling(temp.path(), "config/binary.toml"), None);
    }

    #[test]
    fn truncate_summary_collapses_to_one_line_and_caps_on_char_boundaries() {
        assert_eq!(
            truncate_summary("  first line\n\n second\tline   "),
            "first line second line"
        );

        let long_ascii = "a".repeat(300);
        let bounded = truncate_summary(&long_ascii);
        assert_eq!(bounded.chars().count(), 140);
        assert!(bounded.len() <= 140);

        // Multibyte input: 140 chars ending on a whole code point.
        let multibyte = format!("{}😀tail", "é".repeat(139));
        let bounded = truncate_summary(&multibyte);
        assert_eq!(bounded.chars().count(), 140);
        assert!(bounded.ends_with('😀'));
        assert!(bounded.chars().all(|ch| ch == 'é' || ch == '😀'));

        let wide = "😀".repeat(200);
        let bounded = truncate_summary(&wide);
        assert_eq!(bounded.chars().count(), 140);
        assert!(bounded.chars().all(|ch| ch == '😀'));
        assert!(bounded.chars().count() <= SUMMARY_MAX_CHARS);
    }

    #[test]
    fn stage_duration_handles_equal_positive_negative_and_inter_stage_deltas() {
        let start = at(100);
        let later = at(340);
        let next = at(400);
        assert_eq!(stage_duration(start, start, None), None);
        assert_eq!(
            stage_duration(start, start, Some(at(90))),
            None,
            "a non-positive inter-stage delta stays None"
        );
        assert_eq!(
            stage_duration(start, start, Some(start)),
            None,
            "an equal successor delta stays None"
        );
        assert_eq!(
            stage_duration(start, later, Some(next)),
            Some(240),
            "a positive direct delta wins"
        );
        assert_eq!(
            stage_duration(start, start, Some(next)),
            Some(300),
            "historical equal timestamps use the positive inter-stage delta"
        );
        assert_eq!(
            stage_duration(later, start, Some(next)),
            None,
            "negative deltas are never emitted"
        );
    }

    #[test]
    fn spend_dto_keeps_unavailable_fields_null_and_ceiling_independent() {
        let unavailable = spend_dto(SpendProbe::Unavailable, Some(200.0));
        assert_eq!(unavailable.today_attributed_usd, None);
        assert_eq!(unavailable.today_reserved_usd, None);
        assert_eq!(unavailable.all_time_usd, None);
        assert_eq!(unavailable.daily_ceiling_usd, Some(200.0));

        let available = spend_dto(
            SpendProbe::Available {
                today_attributed_usd: 0.0,
                today_reserved_usd: 0.0,
                all_time_usd: 12.5,
            },
            None,
        );
        assert_eq!(available.today_attributed_usd, Some(0.0));
        assert_eq!(available.today_reserved_usd, Some(0.0));
        assert_eq!(available.all_time_usd, Some(12.5));
        assert_eq!(available.daily_ceiling_usd, None);
    }

    #[tokio::test]
    async fn probe_daily_spend_degrades_to_unavailable_when_the_pool_fails() {
        let pool = crate::read_only_pool("postgres://factory_boot_probe@127.0.0.1:1/void")
            .expect("parseable URL");
        assert_eq!(
            probe_daily_spend(&pool).await,
            SpendProbe::Unavailable,
            "a failed capability probe degrades to Unavailable, never 0"
        );
    }

    // -- MAMBO-8163-02-F2 pure seams --------------------------------------

    fn attempt_with_epic(
        request_id: &str,
        ticket_path: &str,
        epic: Option<&str>,
        first_activity: i64,
        run_status: Option<RunStatus>,
    ) -> AttemptMeta {
        let mut meta = attempt(request_id, ticket_path, first_activity, run_status);
        meta.epic = epic.map(str::to_owned);
        meta
    }

    #[test]
    fn overview_query_defaults_clamps_and_rejects_malformed_values() {
        assert_eq!(
            parse_overview_query(None, None, None).expect("defaults"),
            OverviewQuery {
                scope: OverviewScope::Recent,
                limit: 50,
                offset: 0,
            }
        );
        assert_eq!(
            parse_overview_query(Some("all"), Some("999"), Some("12")).expect("clamped"),
            OverviewQuery {
                scope: OverviewScope::All,
                limit: 200,
                offset: 12,
            }
        );
        assert_eq!(
            parse_overview_query(None, Some("0"), None)
                .expect("zero clamps to one")
                .limit,
            1,
            "Step-1 D-5: explicit limit=0 clamps to 1"
        );
        assert_eq!(
            parse_overview_query(None, Some("-5"), None)
                .expect("negative clamps to one")
                .limit,
            1
        );
        assert_eq!(
            parse_overview_query(Some(" recent "), Some(" 25 "), Some(" -3 ")).expect("trimmed"),
            OverviewQuery {
                scope: OverviewScope::Recent,
                limit: 25,
                offset: 0,
            }
        );
        assert!(parse_overview_query(Some("bogus"), None, None).is_err());
        assert!(parse_overview_query(None, Some("many"), None).is_err());
        assert!(parse_overview_query(None, None, Some("later")).is_err());
    }

    #[test]
    fn resolve_attempts_keys_on_ticket_and_epic_not_request_id() {
        // Same (ticket_path, epic): newest wins; request_id is only the
        // in-group ordering tiebreaker, never part of the key.
        let attempts = vec![
            attempt_with_epic("attempt-a", "T", Some("E"), 10, Some(RunStatus::Escalated)),
            attempt_with_epic("attempt-b", "T", Some("E"), 20, Some(RunStatus::Completed)),
        ];
        let resolved = resolve_attempts(&attempts);
        assert!(!resolved["attempt-a"].kept);
        assert!(resolved["attempt-a"].superseded);
        assert!(resolved["attempt-b"].kept);
        assert_eq!(resolved["attempt-b"].prior_attempts, 1);

        // Equal timestamps: the request id breaks the tie deterministically.
        let tied = vec![
            attempt_with_epic("req-a", "T", Some("E"), 10, Some(RunStatus::Escalated)),
            attempt_with_epic("req-b", "T", Some("E"), 10, Some(RunStatus::Completed)),
        ];
        let resolved = resolve_attempts(&tied);
        assert!(resolved["req-b"].kept);
        assert_eq!(resolved["req-b"].prior_attempts, 1);

        // Same ticket, different epics: never collapsed.
        let different_epic = vec![
            attempt_with_epic("epic-1", "T", Some("E1"), 10, Some(RunStatus::Escalated)),
            attempt_with_epic("epic-2", "T", Some("E2"), 20, Some(RunStatus::Completed)),
        ];
        let resolved = resolve_attempts(&different_epic);
        assert!(resolved["epic-1"].kept);
        assert!(resolved["epic-2"].kept);
        assert!(
            resolved["epic-1"].superseded,
            "supersession keys on exact ticket_path, independent of epic"
        );
        assert_eq!(resolved["epic-1"].prior_attempts, 0);

        // Distinct ticket paths under the same epic: never collapsed.
        let distinct_paths = vec![
            attempt_with_epic("one", "T/1", Some("E"), 10, Some(RunStatus::Completed)),
            attempt_with_epic("two", "T/2", Some("E"), 20, Some(RunStatus::Completed)),
        ];
        let resolved = resolve_attempts(&distinct_paths);
        assert!(resolved["one"].kept);
        assert!(resolved["two"].kept);
        assert_eq!(resolved["one"].prior_attempts, 0);

        // Only escalated/abandoned can be marked superseded; a newer
        // non-terminal retry never supersedes.
        let in_flight_retry = vec![
            attempt_with_epic("old", "T", None, 10, Some(RunStatus::Escalated)),
            attempt_with_epic("retry", "T", None, 20, Some(RunStatus::InFlight)),
        ];
        let resolved = resolve_attempts(&in_flight_retry);
        assert!(!resolved["old"].superseded);
        assert!(resolved["retry"].kept);
        let success_then_success = vec![
            attempt_with_epic("first", "T", None, 10, Some(RunStatus::Completed)),
            attempt_with_epic("second", "T", None, 20, Some(RunStatus::Merged)),
        ];
        let resolved = resolve_attempts(&success_then_success);
        assert!(!resolved["first"].superseded);
    }

    #[test]
    fn overview_model_scope_dedupe_order_and_pagination() {
        let programs: Vec<(ProgramEntryDto, AttemptMeta)> = Vec::new();
        let standalone = vec![
            (
                standalone_entry("old", "T", "failed"),
                attempt_with_epic("old", "T", None, 10, Some(RunStatus::Escalated)),
            ),
            (
                standalone_entry("new", "T", "completed"),
                attempt_with_epic("new", "T", None, 20, Some(RunStatus::Completed)),
            ),
            (
                standalone_entry("other", "U", "failed"),
                attempt_with_epic("other", "U", None, 15, Some(RunStatus::Abandoned)),
            ),
        ];

        let run_metas = |standalone: &[(StandaloneEntryDto, AttemptMeta)]| -> Vec<AttemptMeta> {
            standalone.iter().map(|(_, meta)| meta.clone()).collect()
        };
        let recent = OverviewReadModel::assemble(
            Vec::new(),
            programs.clone(),
            standalone.clone(),
            run_metas(&standalone),
            Vec::new(),
            parse_overview_query(Some("recent"), None, None).expect("query"),
            at(100),
        );
        let recent_ids: Vec<&str> = recent
            .runs
            .iter()
            .map(|row| row.request_id.as_str())
            .collect();
        assert_eq!(recent_ids, vec!["new", "other"], "recent dedupes");
        assert_eq!(recent.total_matching, 2);
        assert!(!recent.has_more);

        let all = OverviewReadModel::assemble(
            Vec::new(),
            programs.clone(),
            standalone.clone(),
            run_metas(&standalone),
            Vec::new(),
            parse_overview_query(Some("all"), None, None).expect("query"),
            at(100),
        );
        let all_ids: Vec<&str> = all.runs.iter().map(|row| row.request_id.as_str()).collect();
        assert_eq!(all_ids, vec!["new", "other", "old"], "newest first");
        let older = all.runs.iter().find(|row| row.request_id == "old").unwrap();
        assert!(
            older.superseded,
            "scope=all shows the older marked superseded"
        );
        assert_eq!(older.prior_attempts, 0);
        let newest = all.runs.iter().find(|row| row.request_id == "new").unwrap();
        assert_eq!(newest.prior_attempts, 1);
        assert!(!newest.superseded);
        assert_eq!(all.total_matching, 3);

        let page_one = OverviewReadModel::assemble(
            Vec::new(),
            programs.clone(),
            standalone.clone(),
            run_metas(&standalone),
            Vec::new(),
            parse_overview_query(Some("all"), Some("1"), Some("0")).expect("query"),
            at(100),
        );
        assert_eq!(page_one.runs.len(), 1);
        assert_eq!(page_one.runs[0].request_id, "new");
        assert_eq!(page_one.total_matching, 3);
        assert!(page_one.has_more);

        let beyond = OverviewReadModel::assemble(
            Vec::new(),
            programs,
            standalone.clone(),
            run_metas(&standalone),
            Vec::new(),
            parse_overview_query(Some("all"), Some("50"), Some("10")).expect("query"),
            at(100),
        );
        assert!(beyond.runs.is_empty(), "offset beyond end is empty");
        assert_eq!(beyond.total_matching, 3);
        assert!(!beyond.has_more);

        // Total order tiebreak: `(created_at DESC, request_id DESC)`.
        let tied = vec![
            (
                standalone_entry("req-a", "A", "completed"),
                attempt_with_epic("req-a", "A", None, 30, Some(RunStatus::Completed)),
            ),
            (
                standalone_entry("req-b", "B", "completed"),
                attempt_with_epic("req-b", "B", None, 30, Some(RunStatus::Completed)),
            ),
        ];
        let tied_metas: Vec<AttemptMeta> = tied.iter().map(|(_, meta)| meta.clone()).collect();
        let model = OverviewReadModel::assemble(
            Vec::new(),
            Vec::new(),
            tied,
            tied_metas,
            Vec::new(),
            parse_overview_query(Some("all"), None, None).expect("query"),
            at(100),
        );
        let ids: Vec<&str> = model
            .runs
            .iter()
            .map(|row| row.request_id.as_str())
            .collect();
        assert_eq!(ids, vec!["req-b", "req-a"]);
    }

    #[test]
    fn overview_model_recent_window_excludes_old_attempts_unless_running() {
        let old_standalone = vec![(
            standalone_entry("old", "T", "completed"),
            attempt_with_epic("old", "T", None, 0, Some(RunStatus::Completed)),
        )];
        // `at(100_000)` is well past 24h after the attempt.
        let old_metas: Vec<AttemptMeta> = old_standalone
            .iter()
            .map(|(_, meta)| meta.clone())
            .collect();
        let recent = OverviewReadModel::assemble(
            Vec::new(),
            Vec::new(),
            old_standalone.clone(),
            old_metas.clone(),
            Vec::new(),
            parse_overview_query(Some("recent"), None, None).expect("query"),
            at(100_000),
        );
        assert!(recent.runs.is_empty(), "25h+ old attempt is outside recent");
        let all = OverviewReadModel::assemble(
            Vec::new(),
            Vec::new(),
            old_standalone,
            old_metas,
            Vec::new(),
            parse_overview_query(Some("all"), None, None).expect("query"),
            at(100_000),
        );
        assert_eq!(all.runs.len(), 1, "scope=all includes old attempts");
    }

    #[test]
    fn overview_model_runs_come_from_all_run_attempts_and_group_by_epic() {
        let run_metas = vec![
            attempt_with_epic("member-a", "T/A", Some("E"), 10, Some(RunStatus::Escalated)),
            attempt_with_epic("member-b", "T/B", Some("E"), 20, Some(RunStatus::Completed)),
            attempt_with_epic(
                "member-a-retry",
                "T/A",
                Some("E"),
                30,
                Some(RunStatus::Completed),
            ),
        ];
        let model = OverviewReadModel::assemble(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            run_metas,
            Vec::new(),
            parse_overview_query(Some("recent"), None, None).expect("query"),
            at(100),
        );
        let ids: Vec<&str> = model
            .runs
            .iter()
            .map(|row| row.request_id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec!["member-a-retry", "member-b"],
            "distinct ticket paths under one epic stay separate; same ticket dedupes"
        );
        let retry = model
            .runs
            .iter()
            .find(|row| row.request_id == "member-a-retry")
            .expect("retry kept");
        assert_eq!(retry.prior_attempts, 1);
        let member_b = model
            .runs
            .iter()
            .find(|row| row.request_id == "member-b")
            .expect("distinct path kept");
        assert_eq!(member_b.prior_attempts, 0);
        assert_eq!(member_b.epic.as_deref(), Some("E"));
        assert_eq!(model.total_matching, 2);
    }

    #[test]
    fn overview_model_supersession_unifies_program_and_standalone_attempts() {
        // The supersession pool spans programs and standalone runs: a
        // newer standalone completion for the same ticket_path supersedes
        // an older escalated program attempt and removes it from
        // needs_move.
        let ticket_path = "phase-5/MAMBO-7777.md";
        let mut program_meta = attempt_with_epic(
            "prog-req",
            ticket_path,
            None,
            10,
            Some(RunStatus::Escalated),
        );
        program_meta.workflow_type = "program".to_owned();
        let standalone_meta = attempt_with_epic(
            "plan-req",
            ticket_path,
            None,
            20,
            Some(RunStatus::Completed),
        );
        let action_candidates = vec![ActionCandidate {
            source_entry_id: "prog-req".to_owned(),
            item: action_item("prog-req"),
            bucket: ActionBucket::Live,
        }];
        let model = OverviewReadModel::assemble(
            Vec::new(),
            vec![(
                program_entry("prog-req", ticket_path, "needs-move", 0),
                program_meta.clone(),
            )],
            vec![(
                standalone_entry("plan-req", ticket_path, "completed"),
                standalone_meta.clone(),
            )],
            vec![program_meta, standalone_meta],
            action_candidates,
            parse_overview_query(Some("all"), None, None).expect("query"),
            at(100),
        );
        assert!(
            model.programs.is_empty(),
            "a newer standalone completion supersedes the escalated program attempt"
        );
        assert_eq!(model.standalone.len(), 1);
        assert_eq!(model.standalone[0].request_id, "plan-req");
        assert_eq!(model.standalone[0].prior_attempts, 1);
        assert!(
            model.needs_move.is_empty(),
            "the superseded attempt leaves needs_move"
        );
        let old_run = model
            .runs
            .iter()
            .find(|row| row.request_id == "prog-req")
            .expect("superseded attempt still visible under scope=all");
        assert!(old_run.superseded);
    }

    #[test]
    fn overview_reads_stay_within_the_nfr3_round_trip_budget() {
        // NFR-3: `/api/overview` issues at most 8 SQL round trips per
        // request. `RunsStore::list` accounts for 3 (capability probe,
        // runs projection, approvals batch), so the overview's own batched
        // reads may add at most 5 statements — one each here, with the
        // artifact read skipped when no digest is referenced.
        let source = include_str!("api.rs");
        let mut reads = 0usize;
        for signature in [
            "async fn load_overview_attribution(",
            "async fn load_stage_operations(",
            "async fn probe_daily_spend(",
            "async fn load_overview_envelopes(",
            "async fn load_ticket_summaries(",
        ] {
            let start = source
                .find(signature)
                .unwrap_or_else(|| panic!("{signature} is defined"));
            let body = &source[start..];
            let body = &body[..body.find("\n}\n").expect("function body ends")];
            let count = body.matches("sqlx::query").count();
            assert_eq!(count, 1, "{signature} must issue exactly one batched query");
            reads += count;
        }
        assert!(
            3 + reads <= 8,
            "overview issues at most {} round trips (NFR-3 budget is 8)",
            3 + reads
        );
    }

    #[test]
    fn running_stage_runtime_and_container_identity_follow_the_contract() {
        assert_eq!(stage_runtime("plan", "architect"), "engine");
        assert_eq!(stage_runtime("program", "product"), "engine");
        assert_eq!(stage_runtime("execute", "code"), "sandbox");
        assert_eq!(stage_runtime("plan", "test"), "sandbox");

        assert_eq!(
            container_identity("req-1", Some("stage-1"), "engine"),
            (Some("mambo-engine (model-gateway)".to_owned()), None)
        );
        assert_eq!(
            container_identity("req-1", Some("stage-1"), "sandbox"),
            (
                Some("mambo-plane-a-req-1-stage-1".to_owned()),
                Some("mambo-plane-a-proxy-req-1-stage-1".to_owned())
            )
        );
        assert_eq!(
            container_identity("req-1", None, "sandbox"),
            (None, None),
            "a sandbox stage without a stage id cannot invent a container name"
        );

        // latest_activity = last_signal = max(dispatched_at, newest beat).
        let now = at(1_000);
        let op = vec![operation("code", at(100), false)];
        let beats = vec![beat("stage-1", 2, at(200))];
        assert_eq!(
            live_last_signal(Some(&op), Some(&beats)),
            Some(at(200)),
            "a fresher heartbeat wins"
        );
        assert_eq!(
            live_last_signal(Some(&op), None),
            Some(at(100)),
            "a zero-call starting stage keeps dispatched_at as its signal"
        );
        assert_eq!(live_last_signal(None, Some(&beats)), Some(at(200)));
        assert_eq!(live_last_signal(None, None), None);
        assert_eq!(
            heartbeat::classify_liveness(
                live_last_signal(None, None),
                now,
                heartbeat::DEFAULT_ORPHAN_THRESHOLD_SECS
            ),
            heartbeat::Liveness::Orphaned,
            "a missing signal is orphaned"
        );
    }

    #[test]
    fn ticket_summary_priority_prefixes_and_manifest_fallback() {
        // Priority 1: `**Summary:**` beats H1 and Why.
        let doc =
            "# MAMBO-1 — Heading title\n\n**Summary:** Summary line.\n\n## 1. Why\n\nWhy text.\n";
        assert_eq!(
            ticket_summary_from_doc(Some(doc), Some("Manifest title")),
            Some("Summary line.".to_owned())
        );
        // Priority 2: H1 suffix beats manifest title.
        let doc = "# MAMBO-1 — Heading title\n\n## 1. Why\n\nWhy text.\n";
        assert_eq!(
            ticket_summary_from_doc(Some(doc), Some("Manifest title")),
            Some("Heading title".to_owned())
        );
        // Priority 2 fallback: ratified manifest title when no H1.
        let doc = "## 1. Why\n\nWhy text.\n";
        assert_eq!(
            ticket_summary_from_doc(Some(doc), Some("Manifest title")),
            Some("Manifest title".to_owned())
        );
        // Priority 3: first non-boilerplate sentence of `## 1. Why`.
        let doc = "## 1. Why\n\nBecause operators need truth. Second sentence.\n";
        assert_eq!(
            ticket_summary_from_doc(Some(doc), None),
            Some("Because operators need truth.".to_owned())
        );
        // Boilerplate-only first sentence is skipped for the next sentence.
        let doc = "## 1. Why\n\nProduce a PRD: Real reason. Another.\n";
        assert_eq!(
            ticket_summary_from_doc(Some(doc), None),
            Some("Real reason.".to_owned())
        );
        assert_eq!(ticket_summary_from_doc(None, None), None);
        assert_eq!(ticket_summary_from_doc(Some("no cues here"), None), None);
        assert_eq!(
            ticket_summary_from_doc(Some("## 1. Whyever\n\nNot the section.\n"), None),
            None
        );

        // Each of the four fixed prefixes strips with `:` and with `—`.
        for prefix in [
            "Produce a Product Requirements Document for epic",
            "Produce a Product Requirements Document",
            "Produce a PRD for epic",
            "Produce a PRD",
        ] {
            let colon = format!("**Summary:** {prefix}: shipped");
            assert_eq!(
                ticket_summary_from_doc(Some(&colon), None),
                Some("shipped".to_owned()),
                "colon form for {prefix:?}"
            );
            let dash = format!("**Summary:** {prefix} — shipped");
            assert_eq!(
                ticket_summary_from_doc(Some(&dash), None),
                Some("shipped".to_owned()),
                "em-dash form for {prefix:?}"
            );
            let not_followed = format!("**Summary:** {prefix} shipped");
            assert_eq!(
                ticket_summary_from_doc(Some(&not_followed), None),
                Some(format!("{prefix} shipped")),
                "a prefix not followed by `:` or `—` stays intact"
            );
        }

        // Truncation to 140 characters still applies.
        let long = format!("**Summary:** {}", "a".repeat(300));
        let summary = ticket_summary_from_doc(Some(&long), None).expect("summary");
        assert_eq!(summary.chars().count(), 140);
    }

    #[test]
    fn run_duration_sums_stage_duration_and_stays_null_for_equal_stamps() {
        let fact = |started: i64, ended: i64| StageFact {
            name: "code".to_owned(),
            verdict: "pass".to_owned(),
            attempts: 1,
            started_at: at(started),
            ended_at: at(ended),
        };
        assert_eq!(run_duration(&[]), None, "no stage facts means unknown");
        assert_eq!(
            run_duration(&[fact(0, 0)]),
            None,
            "equal timestamps with no successor are null"
        );
        assert_eq!(
            run_duration(&[fact(0, 0), fact(0, 0)]),
            None,
            "all-equal timestamps with no positive delta stay null"
        );
        assert_eq!(
            run_duration(&[fact(0, 0), fact(30, 50)]),
            Some(50),
            "equal first stage uses the positive inter-stage delta (30) + direct (20)"
        );
        assert_eq!(run_duration(&[fact(100, 160), fact(160, 190)]), Some(90));
    }
}
