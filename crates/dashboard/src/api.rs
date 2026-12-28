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

use artifact_store::ArtifactStore;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, SecondsFormat, Utc};
use orchestration::execution::closure::EscalationDisposition;
use orchestration::program_dispatch::board::{
    BoardPosition, BoardRow, ProgramBoard, assemble_program_board,
};
use runs::{
    Queue, RunSummary, RunsFilter, StageFact, StageOperation, SubStatus, TimelineEvent,
    program_generation_label,
};
use serde::Serialize;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::DashboardState;
use crate::heartbeat::{self, HeartbeatState, StageHeartbeat};
use crate::present::{relative_age, short_request_id, ticket_stem as ticket_display_name};
use crate::transcript;

/// Staleness threshold matching `board::STUCK_AFTER_SECONDS`.
const STUCK_AFTER_SECONDS: i64 = 1800;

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
    needs_move: Vec<ActionItemDto>,
    programs: Vec<ProgramEntryDto>,
    standalone: Vec<StandaloneEntryDto>,
}

#[derive(Debug, Serialize)]
struct OverviewCounts {
    total_entry_points: usize,
    active: usize,
    needs_move: usize,
    completed: usize,
    failed: usize,
    active_lanes: usize,
}

#[derive(Debug, Serialize)]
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

#[derive(Debug, Serialize)]
struct ActiveMemberPillDto {
    member_id: String,
    position: String,
    live_stage: Option<String>,
    calls: i64,
    model: Option<String>,
}

#[derive(Debug, Serialize)]
struct ProgramEntryDto {
    program_id: String,
    ticket_name: String,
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
    envelope_budget_usd: f64,
    age: String,
    last_activity_at: String,
    active_members: Vec<ActiveMemberPillDto>,
    board_error: Option<String>,
}

#[derive(Debug, Serialize)]
struct StandaloneEntryDto {
    request_id: String,
    short_id: String,
    ticket_name: String,
    ticket_path: String,
    risk_tier: String,
    queue: String,
    sub_status: String,
    status: String,
    status_label: String,
    live_stage: Option<String>,
    live_calls: i64,
    child_count: usize,
    spent_usd: f64,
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

#[derive(Debug, Serialize)]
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
    age: String,
    duration: String,
    spend: RunSpendDto,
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
    total_chunks: i64,
    chunks: Vec<TranscriptChunkDto>,
    full_url: String,
}

#[derive(Debug, Serialize)]
struct TranscriptChunkDto {
    seq: i64,
    content: String,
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

fn build_live_stage(
    ops: Option<&Vec<StageOperation>>,
    beats: Option<&Vec<StageHeartbeat>>,
    now: DateTime<Utc>,
) -> Option<LiveStageDto> {
    // Prefer an open stage operation; otherwise fall back to the newest heartbeat
    // if it occurred recently (within 15 minutes).
    let open_op = ops.and_then(|list| list.iter().rev().find(|op| !op.completed));
    let newest_beat = beats.and_then(|list| list.last());

    if let Some(op) = open_op {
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

fn build_stage_pills(
    facts: Option<&Vec<StageFact>>,
    ops: Option<&Vec<StageOperation>>,
    now: DateTime<Utc>,
) -> Vec<StagePillDto> {
    let mut pills = Vec::new();
    let mut seen = HashSet::new();

    if let Some(stage_list) = facts {
        for fact in stage_list {
            let status = match fact.verdict.to_lowercase().as_str() {
                "pass" | "accepted" | "clean" | "ok" | "go" => "pass",
                "fail" | "rejected" | "escalated" | "no_go" | "blocked" => "fail",
                _ => "pass",
            };
            let dur = (fact.ended_at - fact.started_at).num_seconds().max(0);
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

fn classify_program_status(
    summary: &RunSummary,
    board: Option<&ProgramBoard>,
) -> (String, String, usize, usize, usize, usize, usize) {
    if let Some(b) = board {
        let total = b.rows.len();
        let merged = b
            .rows
            .iter()
            .filter(|r| matches!(r.position, BoardPosition::Merged { .. }))
            .count();
        let active = b
            .rows
            .iter()
            .filter(|r| r.position.is_machine_running())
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
// Route 1: GET /api/overview.json
// ---------------------------------------------------------------------------

pub(crate) async fn overview_json(State(state): State<DashboardState>) -> Response {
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

    for s in &standalone_summaries {
        spend_query_ids.push(s.request_id.clone());
        if let Some(children) = children_by_parent.get(&s.request_id) {
            for child in children {
                spend_query_ids.push(child.request_id.clone());
                if child.queue == Queue::InFlight {
                    active_exec_ids.push(child.request_id.clone());
                }
            }
        }
        if s.queue == Queue::InFlight {
            active_exec_ids.push(s.request_id.clone());
        }
    }

    let heartbeats = heartbeat::stage_heartbeats(&state.pool, &active_exec_ids)
        .await
        .unwrap_or_default();
    let stage_ops = state
        .store
        .stage_operations(&active_exec_ids)
        .await
        .unwrap_or_default();
    let spend_map = fetch_spend(&state.pool, &spend_query_ids)
        .await
        .unwrap_or_default();
    let total_spend_usd = state
        .store
        .spend()
        .await
        .map_or(0.0, |report| report.total.cost_usd);

    let mut needs_move = Vec::new();
    let mut programs = Vec::with_capacity(program_summaries.len());
    let mut active_lanes_total = 0usize;

    for prog in &program_summaries {
        let board = boards.get(&prog.request_id);
        let (status, status_label, total, merged, active, escalated, queued) =
            classify_program_status(prog, board);
        active_lanes_total += active;

        let mut active_members = Vec::new();
        let mut prog_spent = spend_map.get(&prog.request_id).copied().unwrap_or(0.0);
        let mut envelope_budget = 0.0;
        let mut paused = false;
        let mut purpose = String::new();

        if let Some(b) = board {
            prog_spent = b.spent_usd;
            envelope_budget = b.envelope_budget_usd;
            paused = b.paused;
            purpose = b.purpose.clone();

            for row in &b.rows {
                if row.position.is_machine_running() {
                    let target_id = row
                        .execution_request_id
                        .or(row.planning_request_id)
                        .map(|u| u.to_string());
                    let live = target_id.as_deref().and_then(|id| {
                        build_live_stage(stage_ops.get(id), heartbeats.get(id), now)
                    });
                    active_members.push(ActiveMemberPillDto {
                        member_id: row.member_id.clone(),
                        position: row.position.as_str().to_owned(),
                        live_stage: live.as_ref().map(|l| l.stage_name.clone()),
                        calls: live.as_ref().map_or(0, |l| l.calls),
                        model: live.and_then(|l| l.model),
                    });
                }

                let (wait_kind, wait_text, wait_cmd) = waiting_details(row, b.paused, b.program_id);
                if wait_kind == "human"
                    && let Some(cmd) = wait_cmd
                {
                    let req_id = row
                        .execution_request_id
                        .or(row.planning_request_id)
                        .map_or_else(|| prog.request_id.clone(), |u| u.to_string());
                    needs_move.push(ActionItemDto {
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
            needs_move.push(ActionItemDto {
                kind: "program".to_owned(),
                title: ticket_display_name(&prog.ticket_path),
                subtitle: status_label.clone(),
                program_id: Some(prog.request_id.clone()),
                request_id: prog.request_id.clone(),
                member_id: None,
                command: cmd,
                age: relative_age(now, prog.last_activity_at),
            });
        }

        programs.push(ProgramEntryDto {
            program_id: prog.request_id.clone(),
            ticket_name: ticket_display_name(&prog.ticket_path),
            purpose,
            status,
            status_label,
            member_total: total,
            member_merged: merged,
            member_active: active,
            member_escalated: escalated,
            member_queued: queued,
            paused,
            spent_usd: prog_spent,
            envelope_budget_usd: envelope_budget,
            age: relative_age(now, prog.last_activity_at),
            last_activity_at: prog
                .last_activity_at
                .to_rfc3339_opts(SecondsFormat::Secs, true),
            active_members,
            board_error: board_errors.remove(&prog.request_id),
        });
    }

    let mut standalone = Vec::with_capacity(standalone_summaries.len());
    for s in standalone_summaries {
        let (status, status_label) = classify_standalone_status(s);
        let children = children_by_parent
            .get(&s.request_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let mut spent = spend_map.get(&s.request_id).copied().unwrap_or(0.0);
        let mut live_stage = build_live_stage(
            stage_ops.get(&s.request_id),
            heartbeats.get(&s.request_id),
            now,
        );
        for child in children {
            spent += spend_map.get(&child.request_id).copied().unwrap_or(0.0);
            if live_stage.is_none() {
                live_stage = build_live_stage(
                    stage_ops.get(&child.request_id),
                    heartbeats.get(&child.request_id),
                    now,
                );
            }
        }
        if status == "active" {
            active_lanes_total += 1;
        }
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
            needs_move.push(ActionItemDto {
                kind: "standalone".to_owned(),
                title: ticket_display_name(&s.ticket_path),
                subtitle: status_label.clone(),
                program_id: None,
                request_id: s.request_id.clone(),
                member_id: None,
                command: cmd,
                age: relative_age(now, s.last_activity_at),
            });
        }

        standalone.push(StandaloneEntryDto {
            short_id: short_request_id(&s.request_id),
            request_id: s.request_id.clone(),
            ticket_name: ticket_display_name(&s.ticket_path),
            ticket_path: s.ticket_path.clone(),
            risk_tier: s.risk_tier.clone(),
            queue: s.queue.to_string(),
            sub_status: s.sub_status.label().to_owned(),
            status: status.to_owned(),
            status_label,
            live_stage: live_stage.as_ref().map(|l| l.stage_name.clone()),
            live_calls: live_stage.map_or(0, |l| l.calls),
            child_count: children.len(),
            spent_usd: spent,
            age: relative_age(now, s.last_activity_at),
            last_activity_at: s
                .last_activity_at
                .to_rfc3339_opts(SecondsFormat::Secs, true),
        });
    }

    let mut active_count = 0usize;
    let mut needs_move_count = 0usize;
    let mut completed_count = 0usize;
    let mut failed_count = 0usize;
    for p in &programs {
        match p.status.as_str() {
            "active" | "planning" => active_count += 1,
            "needs-move" | "paused" => needs_move_count += 1,
            "completed" => completed_count += 1,
            _ => failed_count += 1,
        }
    }
    for s in &standalone {
        match s.status.as_str() {
            "active" => active_count += 1,
            "needs-move" => needs_move_count += 1,
            "completed" => completed_count += 1,
            _ => failed_count += 1,
        }
    }

    let counts = OverviewCounts {
        total_entry_points: programs.len() + standalone.len(),
        active: active_count,
        needs_move: needs_move_count,
        completed: completed_count,
        failed: failed_count,
        active_lanes: active_lanes_total,
    };

    Json(OverviewResponse {
        generated_at: now.to_rfc3339_opts(SecondsFormat::Secs, true),
        counts,
        total_spend_usd,
        needs_move,
        programs,
        standalone,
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
        let member_live_stage =
            live_target.and_then(|id| build_live_stage(stage_ops.get(id), heartbeats.get(id), now));

        let mut slices = Vec::with_capacity(slice_ids.len());
        for (idx, sid) in slice_ids.iter().enumerate() {
            let sum = summary_by_id.get(sid).copied();
            let env = envelope_facts.get(sid);
            let ops = stage_ops.get(sid);
            let beats = heartbeats.get(sid);
            let stages = build_stage_pills(env.map(|e| &e.stages), ops, now);
            let live_stage = build_live_stage(ops, beats, now);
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
        purpose: board.purpose,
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

    for event in &detail.events {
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
                let dur_s = (*ended_at - *started_at).num_seconds().max(0);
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
                    duration: format_duration_secs(dur_s),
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
                    summary: format!("{name} → {verdict} ({})", format_duration_secs(dur_s)),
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
    if !child_ids.is_empty() {
        let child_ops = state
            .store
            .stage_operations(&child_ids)
            .await
            .unwrap_or_default();
        let child_beats = heartbeat::stage_heartbeats(&state.pool, &child_ids)
            .await
            .unwrap_or_default();
        let child_envs = state
            .store
            .latest_envelope_facts(&child_ids)
            .await
            .unwrap_or_default();
        let child_spend = fetch_spend(&state.pool, &child_ids)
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
                live_stage: build_live_stage(ops_c, beats_c, now),
                spent_usd: child_spend.get(cid).copied().unwrap_or(0.0),
                age: child_newest
                    .get(cid)
                    .map_or_else(String::new, |at| relative_age(now, *at)),
            });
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
        age: relative_age(now, detail.summary.last_activity_at),
        duration: format_duration_secs(dur_secs),
        spend: RunSpendDto {
            cost_usd: detail.spend.cost_usd,
            input_tokens: detail.spend.input_tokens,
            cached_input_tokens: detail.spend.cached_input_tokens,
            output_tokens: detail.spend.output_tokens,
            invocations: detail.spend.invocations,
        },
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
) -> Response {
    match transcript::transcript_tail(&state.pool, &request_id, &stage_id).await {
        Ok(Some(tail)) => Json(TranscriptTailResponse {
            full_url: format!("/runs/{request_id}/stages/{stage_id}/transcript"),
            request_id,
            stage_id,
            stage_name: tail.stage_name,
            attempt: tail.attempt,
            open: tail.open,
            total_chunks: tail.total_chunks,
            chunks: tail
                .chunks
                .into_iter()
                .map(|(seq, content)| TranscriptChunkDto { seq, content })
                .collect(),
        })
        .into_response(),
        Ok(None) => json_error(StatusCode::NOT_FOUND, "transcript not found"),
        Err(error) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to read transcript: {error}"),
        ),
    }
}
