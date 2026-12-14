//! Ticket-centric program board (dashboard rethink MVP).
//!
//! The operator's question is "where is ticket X in the pipeline?" — and
//! the existing pages answer it with presentation-layer re-derivations
//! that have already disagreed with the orchestrator once. This page does
//! NOT re-derive: every position and every "waiting on" value comes from
//! `orchestration::program_dispatch::board` — the read model the dispatch
//! sequencer's own fact assembly publishes (`assemble_plan_facts` +
//! `closure::derive` + `assess_member_lineage`, one derivation, rendered
//! at ClosureDecision fidelity).
//!
//! What this module adds is presentation only: the fixed position
//! vocabulary's display words, the mandatory never-blank "waiting on"
//! column (named human + exact CLI verb, or the named machine actor with
//! its last-evidence age, or `⚠ stuck`), evidence/heartbeat ages, spend
//! rollups, and the recent-activity feed.
//!
//! Documented MVP defaults for the proposal's open questions:
//! - **Q1 (dead takes/retries):** collapsed behind the live lineage by
//!   default — a "N prior takes" expandable `<details>` per row; the run
//!   detail pages keep the full drill-down.
//! - **Q2 (MAMBO-E-01 coupling):** separate-first. The board links to the
//!   existing `/runs/{id}` pages; no stage-level drill-down is embedded.
//! - **Q3 (stuck threshold):** flat 10 minutes (`STUCK_AFTER_SECONDS`),
//!   applied only where machine work is nominally running — a member
//!   parked on a human is never "stuck", it is "waiting on you".
//! - **Q4 (alerting):** UI-only. Nothing here feeds the alerter.
//!
//! Vocabulary note: the proposal sketches "In Review (round N)" as a
//! position. Review rounds live INSIDE an execution's stage list, which
//! the closure derivation does not distinguish — so the board renders
//! `Building` for the whole execute/review/gate loop and leaves per-stage
//! rounds to the run detail page (Q2 default). Likewise closure's
//! `InDoubt` renders as `Building`: "dispatch consumed, no terminal yet"
//! IS nominally-running machine work; evidence silence past the stuck
//! threshold is what flips the waiting-on cell to `⚠ stuck`.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};

use artifact_store::ArtifactStore;
use askama::Template;
use axum::extract::{Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use orchestration::execution::closure::EscalationDisposition;
use orchestration::program_dispatch::board::{
    BoardPosition, BoardRow, ProgramBoard, assemble_program_board,
};
use serde::Deserialize;
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::present::{format_usd, relative_age, short_request_id, ticket_stem};
use crate::{DashboardState, database_error_page, heartbeat, render, ts};
use runs::{RunsError, RunsFilter};

/// Q3 default: machine work with no new evidence (or model-gateway
/// heartbeat) for this long is `⚠ stuck`. Flat for every position in the
/// MVP — per-stage thresholds are follow-up work.
pub(crate) const STUCK_AFTER_SECONDS: i64 = 600;

/// How many activity-feed lines the rollup shows.
const FEED_LIMIT: i64 = 20;

// ---------------------------------------------------------------------------
// The mandatory "waiting on" cell — never blank, by construction.
// ---------------------------------------------------------------------------

/// Who (or what) the ticket waits on. Every board position maps to
/// exactly one of these; there is no "unknown" variant on purpose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WaitingOn {
    /// A named human owes a specific CLI action.
    Human { who: String, action: String },
    /// A named machine actor is nominally working; `what` names it.
    Machine { what: String },
    /// Terminal — nothing is waited on.
    Done,
    /// The program is wound down (paused, every member resting at a
    /// rejection-terminal, merged or never-started position) — nothing
    /// is waited on and no verb is owed. Rendering the usual resume or
    /// retry duty here would be a lie: the operator already ended it.
    WoundDown,
}

/// Whether a position is a rejection-terminal rest: the member's newest
/// take ended through a REJECTED escalation disposition — directly
/// (`Escalated (rejected)`), via the driver's re-arm queue
/// (`RetryQueued`, which exists only after a rejection), or with the
/// bounded retry budget spent (`RetryExhausted`).
fn rests_rejected(position: &BoardPosition) -> bool {
    matches!(
        position,
        BoardPosition::Escalated {
            disposition: EscalationDisposition::Rejected,
            ..
        } | BoardPosition::RetryQueued { .. }
            | BoardPosition::RetryExhausted { .. }
    )
}

/// Dead-state honesty: a PAUSED program whose members all rest at a
/// rejection-terminal, merged or never-started position is wound down —
/// its escalations were rejected and dispatch is held, so no duty shown
/// for it will ever be acted on. At least one rejection-terminal rest is
/// required: a freshly ratified program that was merely paused is
/// "paused", never "wound down". Any live or human-parked member keeps
/// the program out of this state — those duties are real.
pub(crate) fn is_wound_down<'a, I>(paused: bool, positions: I) -> bool
where
    I: IntoIterator<Item = &'a BoardPosition>,
{
    if !paused {
        return false;
    }
    let mut any_rejected = false;
    for position in positions {
        if rests_rejected(position) {
            any_rejected = true;
        } else if !matches!(
            position,
            BoardPosition::Merged { .. } | BoardPosition::Queued { .. }
        ) {
            return false;
        }
    }
    any_rejected
}

/// Maps a board position to its "waiting on" value — the presentation
/// HALF of requirement 2; the position itself came from the sequencer's
/// own derivation. `paused` wins over every machine-dispatch state
/// because a held program dispatches nothing. The exact CLI spellings
/// are the ones `mambo-cli` parses (verified against its own tests).
pub(crate) fn waiting_on(
    row: &BoardRow,
    paused: bool,
    wound_down: bool,
    program_id: Uuid,
) -> WaitingOn {
    if wound_down {
        // The wind-down case: merged members are simply done; every
        // other rest reads "wound down", never an eternal operator duty.
        return match row.position {
            BoardPosition::Merged { .. } => WaitingOn::Done,
            _ => WaitingOn::WoundDown,
        };
    }
    let planning = row
        .planning_request_id
        .map_or_else(|| "<planning-request-id>".to_owned(), |id| id.to_string());
    let execution = row
        .execution_request_id
        .map_or_else(|| "<execution-request-id>".to_owned(), |id| id.to_string());
    if paused
        && (row.position.is_machine_running()
            || matches!(row.position, BoardPosition::Queued { .. }))
    {
        return WaitingOn::Human {
            who: "operator".to_owned(),
            action: format!("mambo program resume {program_id}"),
        };
    }
    match &row.position {
        BoardPosition::Queued { ready: true } => WaitingOn::Machine {
            what: "program dispatch sequencer (next in build order)".to_owned(),
        },
        BoardPosition::Queued { ready: false } => WaitingOn::Machine {
            what: format!("upstream merges: {}", row.blocked_on.join(", ")),
        },
        BoardPosition::Dispatched => WaitingOn::Machine {
            what: "plan submission (dispatch driver convergence)".to_owned(),
        },
        BoardPosition::Planning => WaitingOn::Machine {
            what: "planning agent (plan convergence)".to_owned(),
        },
        BoardPosition::PlanApproval => WaitingOn::Human {
            who: "operator".to_owned(),
            action: format!("mambo approve plan {planning} --approver <principal>"),
        },
        BoardPosition::ExecutionQueued { next_ticket, .. } => WaitingOn::Machine {
            what: format!("execution dispatch of {next_ticket} (progression probe)"),
        },
        BoardPosition::Building {
            execution_request_id,
        } => WaitingOn::Machine {
            what: format!(
                "stage agents on execution {}",
                short_request_id(&execution_request_id.to_string())
            ),
        },
        BoardPosition::Escalated {
            disposition,
            resolve_request_id,
            ..
        } => match disposition {
            EscalationDisposition::Unresolved => WaitingOn::Human {
                who: "operator".to_owned(),
                action: format!(
                    "mambo escalation resolve {resolve_request_id} --decision accept|reject ..."
                ),
            },
            // An ACCEPTED disposition keeps the park (the sequencer treats
            // it exactly like unresolved); the recorded follow-up verb is
            // the escalation-resolving plan approval.
            EscalationDisposition::Accepted => WaitingOn::Human {
                who: "operator".to_owned(),
                action: format!(
                    "mambo approve plan {planning} --approver <principal> --resolve-escalation"
                ),
            },
            // A REJECTED disposition's unblock is the re-arm.
            EscalationDisposition::Rejected => WaitingOn::Human {
                who: "operator".to_owned(),
                action: format!("mambo execute {planning} --retry"),
            },
        },
        BoardPosition::AwaitingPublish {
            execution_request_id,
        } => WaitingOn::Human {
            who: "operator".to_owned(),
            action: format!("mambo publish {execution_request_id}"),
        },
        // `mambo approve gate` takes the PLANNING request id (SALSA-3-24:
        // no identity overrides), not the execution id.
        BoardPosition::GateHeld { .. } => WaitingOn::Human {
            who: "operator".to_owned(),
            action: format!("mambo approve gate {planning} --approver <principal>"),
        },
        BoardPosition::AwaitingMerge { .. } => WaitingOn::Human {
            who: "operator".to_owned(),
            action: format!("mambo merge {execution}"),
        },
        BoardPosition::RetryQueued { next_attempt } => WaitingOn::Machine {
            what: format!("program dispatch driver (re-arm, attempt {next_attempt})"),
        },
        // One more attempt is granted by a REJECTED resolution of the
        // program's retry-exhausted park — on the program chain.
        BoardPosition::RetryExhausted { .. } => WaitingOn::Human {
            who: "operator".to_owned(),
            action: format!("mambo escalation resolve {program_id} --decision reject ..."),
        },
        BoardPosition::Merged { .. } => WaitingOn::Done,
    }
}

/// The Q3 stuck rule: nominally-running machine work whose evidence
/// chains (and model-gateway heartbeats) have been silent past the flat
/// threshold. Human-parked positions are never stuck, and a chain that
/// has never produced evidence dates from nothing — it reads as stuck
/// only when the caller supplies the narration age instead.
pub(crate) fn is_stuck(
    position: &BoardPosition,
    now: DateTime<Utc>,
    last_evidence: Option<DateTime<Utc>>,
) -> bool {
    position.is_machine_running()
        && last_evidence
            .is_some_and(|at| now.signed_duration_since(at).num_seconds() >= STUCK_AFTER_SECONDS)
}

/// The fixed display vocabulary — one word per [`BoardPosition`] variant,
/// no second mapping layer that could disagree with the read model.
pub(crate) fn position_label(position: &BoardPosition) -> String {
    match position {
        BoardPosition::Queued { .. } => "Queued".to_owned(),
        BoardPosition::Dispatched => "Dispatched".to_owned(),
        BoardPosition::Planning => "Planning".to_owned(),
        BoardPosition::PlanApproval => "Plan approval".to_owned(),
        BoardPosition::ExecutionQueued { ticket_index, .. } => {
            format!("Execution queued (ticket {})", ticket_index + 1)
        }
        BoardPosition::Building { .. } => "Building".to_owned(),
        BoardPosition::Escalated { disposition, .. } => match disposition {
            EscalationDisposition::Unresolved => "Escalated".to_owned(),
            EscalationDisposition::Accepted => "Escalated (accepted)".to_owned(),
            EscalationDisposition::Rejected => "Escalated (rejected)".to_owned(),
        },
        BoardPosition::AwaitingPublish { .. } => "Awaiting publish".to_owned(),
        BoardPosition::GateHeld { gate, .. } => format!("Gate held ({gate})"),
        BoardPosition::AwaitingMerge { .. } => "Awaiting merge".to_owned(),
        BoardPosition::RetryQueued { next_attempt } => {
            format!("Retry queued (attempt {next_attempt})")
        }
        BoardPosition::RetryExhausted { attempts } => {
            format!("Retry exhausted ({attempts} attempts)")
        }
        BoardPosition::Merged { .. } => "Merged".to_owned(),
    }
}

/// CSS pill family per position — reuses the floor's existing classes.
pub(crate) fn position_class(position: &BoardPosition, stuck: bool) -> &'static str {
    if stuck {
        return "escalated";
    }
    match position {
        BoardPosition::Merged { .. } => "",
        BoardPosition::Escalated { .. } | BoardPosition::RetryExhausted { .. } => "escalated",
        BoardPosition::PlanApproval
        | BoardPosition::AwaitingPublish { .. }
        | BoardPosition::GateHeld { .. }
        | BoardPosition::AwaitingMerge { .. } => "yourmove",
        _ => "working",
    }
}

// ---------------------------------------------------------------------------
// View model (template-facing; presentation strings only).
// ---------------------------------------------------------------------------

/// One collapsed prior take (Q1 default).
pub(crate) struct PriorTakeView {
    pub(crate) attempt: u32,
    pub(crate) request_id: String,
    pub(crate) request_id_short: String,
    pub(crate) state: String,
}

/// One member-ticket row.
pub(crate) struct BoardRowView {
    pub(crate) member_id: String,
    pub(crate) title: String,
    pub(crate) position: String,
    pub(crate) position_class: &'static str,
    /// "human" | "machine" | "stuck" | "done" — drives the cell styling.
    pub(crate) waiting_kind: &'static str,
    pub(crate) waiting_who: String,
    pub(crate) waiting_action: String,
    /// Last-evidence/heartbeat age for machine work ("2m ago"), empty
    /// when no chain has produced evidence yet.
    pub(crate) waiting_age: String,
    pub(crate) attempt: String,
    pub(crate) planning_request_id: String,
    pub(crate) planning_request_id_short: String,
    pub(crate) prior_takes: Vec<PriorTakeView>,
    pub(crate) blocked_on: String,
    pub(crate) budget: String,
    pub(crate) spent: String,
}

/// One activity-feed line.
pub(crate) struct FeedLineView {
    pub(crate) age: String,
    pub(crate) member: String,
    pub(crate) line: String,
    pub(crate) request_id: String,
    pub(crate) request_id_short: String,
}

/// One entry of the program picker.
pub(crate) struct ProgramChoiceView {
    pub(crate) request_id: String,
    pub(crate) label: String,
    pub(crate) selected: bool,
}

/// One planning-plane run of the selected program family — the PRD chain
/// or a decomposition take, rendered verbatim from its `run_state` row.
/// This lane exists because everything before Gate D has no ticket-board
/// representation: without it a chain mid-PRD or mid-decomposition shows
/// only "no ratified program-authority record".
pub(crate) struct PlanningRowView {
    /// Human name for the run key's role in the family (pure suffix
    /// mapping, never a derivation): "PRD", "PRD retry 1",
    /// "decomposition", "decomposition rework 1".
    pub(crate) label: String,
    pub(crate) run_key: String,
    pub(crate) workflow: String,
    pub(crate) status: String,
    pub(crate) step: String,
    /// Pill class for the status/step pair.
    pub(crate) state_class: &'static str,
    /// Relative age of the row's last transition (`updated_at`).
    pub(crate) age: String,
}

/// The complete board page view. `error` renders an honest failure block
/// (e.g. "no ratified program-authority record") instead of a guessed
/// board — the read model fails closed and so does the page.
pub(crate) struct BoardView {
    pub(crate) program_id: String,
    pub(crate) program_id_short: String,
    pub(crate) purpose: String,
    pub(crate) paused: bool,
    /// Dead-state honesty: paused with every member resting at a
    /// rejection-terminal, merged or never-started position (see
    /// [`is_wound_down`]).
    pub(crate) wound_down: bool,
    pub(crate) budget: String,
    pub(crate) spent: String,
    pub(crate) rows: Vec<BoardRowView>,
    pub(crate) needs_move: Vec<(String, String, String)>,
    pub(crate) feed: Vec<FeedLineView>,
    pub(crate) programs: Vec<ProgramChoiceView>,
    /// The pre-Gate-D planning plane (PRD chain + decomposition takes),
    /// shown whether or not a ratified ticket board exists.
    pub(crate) planning: Vec<PlanningRowView>,
    pub(crate) error: Option<String>,
    pub(crate) fingerprint: String,
    pub(crate) generated_at: String,
}

#[derive(Template)]
#[template(path = "board.html")]
struct BoardTemplate {
    view: BoardView,
}

#[derive(Deserialize)]
pub(crate) struct BoardParams {
    program: Option<String>,
}

// ---------------------------------------------------------------------------
// Presentation SQL — liveness/spend/feed rollups over the evidence the
// read model names. SELECT-only, batched, read-only pool.
// ---------------------------------------------------------------------------

/// Newest evidence timestamp per chain (microseconds since epoch).
const EVIDENCE_NEWEST_SQL: &str = "SELECT request_id::text AS request_id, \
     (EXTRACT(epoch FROM MAX(inserted_at)) * 1000000)::bigint AS newest_us \
     FROM evidence_records WHERE request_id::text = ANY($1) \
     GROUP BY request_id";

/// Attributed spend per chain.
const SPEND_SQL: &str = "SELECT request_id, \
     COALESCE(SUM(cost_usd), 0)::double precision AS cost_usd \
     FROM model_gateway_attribution WHERE request_id = ANY($1) \
     GROUP BY request_id";

/// The newest evidence rows across the program's chains — the activity
/// feed. The envelope probe below is presentational only.
const FEED_SQL: &str = "SELECT request_id::text AS request_id, envelope, \
     (EXTRACT(epoch FROM inserted_at) * 1000000)::bigint AS inserted_us \
     FROM evidence_records WHERE request_id::text = ANY($1) \
     ORDER BY seq DESC LIMIT $2";

/// Every run of the selected program family: the program chain itself
/// plus suffixed planning runs (`--prd-retry-N`, `--decomposition-N`,
/// `--decomposition-retry-N`), dispatch order.
const PLANNING_SQL: &str = "SELECT run_key, workflow, status, step, \
     (EXTRACT(epoch FROM updated_at) * 1000000)::bigint AS updated_us \
     FROM run_state WHERE run_key = $1 OR run_key LIKE $1 || '--%' \
     ORDER BY enqueued_at";

/// Names a planning run key's role in its program family — a pure suffix
/// mapping of the engine's own run-key conventions, never a derivation.
fn planning_label(run_key: &str, program_id: &str) -> String {
    let Some(suffix) = run_key
        .strip_prefix(program_id)
        .and_then(|rest| rest.strip_prefix("--"))
    else {
        return "PRD".to_owned();
    };
    if let Some(n) = suffix.strip_prefix("prd-retry-") {
        return format!("PRD retry {n}");
    }
    if let Some(n) = suffix.strip_prefix("decomposition-retry-") {
        return format!("decomposition rework {n}");
    }
    if suffix.strip_prefix("decomposition-").is_some() {
        return "decomposition".to_owned();
    }
    suffix.to_owned()
}

/// Pill class for a planning run's status/step pair. Non-terminal
/// machine work renders as working; anything a human owes or that rests
/// at a failure terminal renders as escalated; clean terminals as done.
fn planning_state_class(status: &str, step: &str) -> &'static str {
    match status {
        "in_flight" => "working",
        "awaiting_human" | "parked" => "escalated",
        _ => {
            if ["escalated", "abandoned", "exhausted", "failed"]
                .iter()
                .any(|word| step.contains(word))
            {
                "escalated"
            } else {
                "done"
            }
        }
    }
}

/// Fetches the planning lane for one program family (see
/// [`PLANNING_SQL`]). Rendered verbatim: label, workflow, status, step,
/// last-transition age.
async fn planning_rows(
    pool: &PgPool,
    program_id: &str,
    now: DateTime<Utc>,
) -> Result<Vec<PlanningRowView>, sqlx::Error> {
    let rows = sqlx::query(PLANNING_SQL)
        .bind(program_id)
        .fetch_all(pool)
        .await?;
    let mut lane = Vec::with_capacity(rows.len());
    for row in &rows {
        let run_key: String = row.try_get("run_key")?;
        let workflow: String = row.try_get("workflow")?;
        let status: String = row.try_get("status")?;
        let step: String = row.try_get("step")?;
        let us: i64 = row.try_get("updated_us")?;
        lane.push(PlanningRowView {
            label: planning_label(&run_key, program_id),
            state_class: planning_state_class(&status, &step),
            age: DateTime::from_timestamp_micros(us)
                .map_or_else(String::new, |at| relative_age(now, at)),
            run_key,
            workflow,
            status,
            step,
        });
    }
    Ok(lane)
}

async fn evidence_newest(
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
    let mut newest = HashMap::new();
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let us: i64 = row.try_get("newest_us")?;
        if let Some(at) = DateTime::from_timestamp_micros(us) {
            newest.insert(request_id, at);
        }
    }
    Ok(newest)
}

async fn chain_spend(pool: &PgPool, ids: &[String]) -> Result<HashMap<String, f64>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(SPEND_SQL).bind(ids).fetch_all(pool).await?;
    let mut spend = HashMap::new();
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let cost_usd: f64 = row.try_get("cost_usd")?;
        spend.insert(request_id, cost_usd);
    }
    Ok(spend)
}

/// A schema-agnostic probe of one envelope for a human-readable feed
/// line: the outcome status when one exists, otherwise narration/grant.
/// Presentational only — nothing downstream derives from it.
fn feed_line(envelope: &[u8]) -> String {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(envelope) else {
        return "evidence recorded".to_owned();
    };
    if let Some(status) = value
        .get("outcome")
        .and_then(|outcome| outcome.get("status"))
        .and_then(serde_json::Value::as_str)
    {
        let stages = value
            .get("stages")
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        if stages == 0 {
            return format!("{} (narration/grant)", status.to_lowercase());
        }
        return format!("{} ({stages} stages)", status.to_lowercase());
    }
    "evidence recorded".to_owned()
}

async fn activity_feed(
    pool: &PgPool,
    ids: &[String],
    member_of: &HashMap<String, String>,
    now: DateTime<Utc>,
) -> Result<Vec<FeedLineView>, sqlx::Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(FEED_SQL)
        .bind(ids)
        .bind(FEED_LIMIT)
        .fetch_all(pool)
        .await?;
    let mut feed = Vec::with_capacity(rows.len());
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let envelope: Vec<u8> = row.try_get("envelope")?;
        let us: i64 = row.try_get("inserted_us")?;
        let age = DateTime::from_timestamp_micros(us)
            .map_or_else(String::new, |at| relative_age(now, at));
        feed.push(FeedLineView {
            age,
            member: member_of
                .get(&request_id)
                .cloned()
                .unwrap_or_else(|| "program".to_owned()),
            line: feed_line(&envelope),
            request_id_short: short_request_id(&request_id),
            request_id,
        });
    }
    Ok(feed)
}

// ---------------------------------------------------------------------------
// Assembly.
// ---------------------------------------------------------------------------

/// The single material-change fingerprint the 5s poll compares. Hashes
/// only material fields (positions, waiting cells, pause, spend cents,
/// newest evidence instants) — never rendered relative ages, so a quiet
/// board never repaints.
fn board_fingerprint(view: &BoardView) -> String {
    let mut hasher = DefaultHasher::new();
    view.program_id.hash(&mut hasher);
    view.paused.hash(&mut hasher);
    view.wound_down.hash(&mut hasher);
    view.spent.hash(&mut hasher);
    view.error.hash(&mut hasher);
    for row in &view.rows {
        row.member_id.hash(&mut hasher);
        row.position.hash(&mut hasher);
        row.waiting_kind.hash(&mut hasher);
        row.waiting_who.hash(&mut hasher);
        row.waiting_action.hash(&mut hasher);
        row.spent.hash(&mut hasher);
        row.prior_takes.len().hash(&mut hasher);
    }
    for line in &view.feed {
        line.request_id.hash(&mut hasher);
        line.line.hash(&mut hasher);
    }
    for run in &view.planning {
        run.run_key.hash(&mut hasher);
        run.status.hash(&mut hasher);
        run.step.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Builds the full page view: read model first (fail closed), then the
/// presentational rollups. Returns Err only on database failure.
async fn assemble_view(
    state: &DashboardState,
    requested: Option<&str>,
) -> Result<BoardView, Box<Response>> {
    let now = Utc::now();
    let summaries = state
        .store
        .list(&RunsFilter::default())
        .await
        .map_err(|error| Box::new(database_error_page(&error)))?;
    // Program discovery: the runs read model's own list (newest activity
    // first), filtered to program chains. `?program=` overrides.
    let program_runs: Vec<_> = summaries
        .iter()
        .filter(|summary| summary.workflow_type == "program")
        .collect();
    let selected: Option<Uuid> = match requested {
        Some(raw) => match Uuid::parse_str(raw) {
            Ok(id) => Some(id),
            Err(_) => {
                return Err(Box::new(
                    (
                        axum::http::StatusCode::BAD_REQUEST,
                        "program must be a UUID\n",
                    )
                        .into_response(),
                ));
            }
        },
        None => program_runs
            .first()
            .and_then(|summary| Uuid::parse_str(&summary.request_id).ok()),
    };
    // The picker lists EVERY program chain the runs read model knows
    // (newest activity first, the list's own order), each with a human
    // label: program name, short id, status word.
    let programs: Vec<ProgramChoiceView> = program_runs
        .iter()
        .map(|summary| ProgramChoiceView {
            label: format!(
                "{} — {} ({})",
                ticket_stem(&summary.ticket_path),
                short_request_id(&summary.request_id),
                summary.queue
            ),
            selected: selected.is_some_and(|id| id.to_string() == summary.request_id),
            request_id: summary.request_id.clone(),
        })
        .collect();
    let Some(program_id) = selected else {
        let mut view = BoardView {
            program_id: String::new(),
            program_id_short: String::new(),
            purpose: String::new(),
            paused: false,
            wound_down: false,
            budget: String::new(),
            spent: String::new(),
            rows: Vec::new(),
            needs_move: Vec::new(),
            feed: Vec::new(),
            programs,
            planning: Vec::new(),
            error: Some("no program runs recorded yet".to_owned()),
            fingerprint: String::new(),
            generated_at: ts(&now),
        };
        view.fingerprint = board_fingerprint(&view);
        return Ok(view);
    };

    // The planning plane renders for every selected program — before
    // Gate D it is the ONLY live representation of the chain.
    let planning = planning_rows(&state.pool, &program_id.to_string(), now)
        .await
        .map_err(|error| Box::new(database_error_page(&RunsError::Database(error))))?;

    // The read model — the dispatch sequencer's own derivation chain.
    let artifacts = ArtifactStore::new(state.pool.clone());
    let board = match assemble_program_board(&state.pool, &artifacts, program_id).await {
        Ok(board) => board,
        Err(message) => {
            // Fail closed and say so: an honest error block, never a
            // guessed board — with the planning lane still shown, so a
            // pre-ratification chain is visible rather than a bare error.
            let mut view = BoardView {
                program_id: program_id.to_string(),
                program_id_short: short_request_id(&program_id.to_string()),
                purpose: String::new(),
                paused: false,
                wound_down: false,
                budget: String::new(),
                spent: String::new(),
                rows: Vec::new(),
                needs_move: Vec::new(),
                feed: Vec::new(),
                programs,
                planning,
                error: Some(message),
                fingerprint: String::new(),
                generated_at: ts(&now),
            };
            view.fingerprint = board_fingerprint(&view);
            return Ok(view);
        }
    };

    view_of_board(state, &board, programs, planning, now).await
}

/// Renders an assembled [`ProgramBoard`] plus its presentational rollups.
async fn view_of_board(
    state: &DashboardState,
    board: &ProgramBoard,
    programs: Vec<ProgramChoiceView>,
    planning: Vec<PlanningRowView>,
    now: DateTime<Utc>,
) -> Result<BoardView, Box<Response>> {
    // Every chain the board's liveness/feed/spend reads: the program
    // chain itself plus each row's live chains and prior-take chains.
    let mut chain_ids: Vec<String> = vec![board.program_id.to_string()];
    let mut member_of: HashMap<String, String> = HashMap::new();
    for row in &board.rows {
        for id in &row.evidence_request_ids {
            let id = id.to_string();
            member_of.insert(id.clone(), row.member_id.clone());
            chain_ids.push(id);
        }
        for take in &row.prior_takes {
            let id = take.planning_request_id.to_string();
            member_of.insert(id.clone(), row.member_id.clone());
            chain_ids.push(id);
        }
    }
    chain_ids.sort();
    chain_ids.dedup();

    let db = |error: sqlx::Error| Box::new(database_error_page(&RunsError::Database(error)));
    let newest = evidence_newest(&state.pool, &chain_ids).await.map_err(db)?;
    let spend = chain_spend(&state.pool, &chain_ids).await.map_err(db)?;
    let heartbeats = heartbeat::stage_heartbeats(&state.pool, &chain_ids)
        .await
        .map_err(db)?;
    let feed = activity_feed(&state.pool, &chain_ids, &member_of, now)
        .await
        .map_err(db)?;

    let wound_down = is_wound_down(board.paused, board.rows.iter().map(|row| &row.position));
    let mut rows = Vec::with_capacity(board.rows.len());
    let mut needs_move = Vec::new();
    for row in &board.rows {
        // Liveness = the newest of evidence inserts and model-gateway
        // heartbeats across the row's LIVE chains (prior takes are
        // terminal history and never date liveness).
        let last_evidence: Option<DateTime<Utc>> = row
            .evidence_request_ids
            .iter()
            .map(ToString::to_string)
            .filter_map(|id| {
                let evidence = newest.get(&id).copied();
                let beat = heartbeats
                    .get(&id)
                    .and_then(|beats| beats.iter().map(|beat| beat.last_recorded_at).max());
                evidence.max(beat)
            })
            .max();
        let waiting = waiting_on(row, board.paused, wound_down, board.program_id);
        // A wound-down program runs no machine work, so evidence silence
        // is its natural terminal state, never "stuck".
        let stuck = !wound_down && is_stuck(&row.position, now, last_evidence);
        let (waiting_kind, waiting_who, waiting_action) = match &waiting {
            WaitingOn::Human { who, action } => ("human", who.clone(), action.clone()),
            WaitingOn::Machine { what } if stuck => ("stuck", what.clone(), String::new()),
            WaitingOn::Machine { what } => ("machine", what.clone(), String::new()),
            WaitingOn::Done => ("done", "—".to_owned(), String::new()),
            WaitingOn::WoundDown => (
                "done",
                "wound down — no further action".to_owned(),
                String::new(),
            ),
        };
        if let WaitingOn::Human { who, action } = &waiting {
            needs_move.push((row.member_id.clone(), who.clone(), action.clone()));
        }
        let spent: f64 = row
            .evidence_request_ids
            .iter()
            .chain(row.prior_takes.iter().map(|take| &take.planning_request_id))
            .map(|id| spend.get(&id.to_string()).copied().unwrap_or(0.0))
            .sum();
        rows.push(BoardRowView {
            member_id: row.member_id.clone(),
            title: row.title.clone(),
            position: position_label(&row.position),
            position_class: position_class(&row.position, stuck),
            waiting_kind,
            waiting_who,
            waiting_action,
            waiting_age: last_evidence.map_or_else(String::new, |at| relative_age(now, at)),
            attempt: row
                .attempt
                .map_or_else(String::new, |attempt| format!("take {}", attempt + 1)),
            planning_request_id: row
                .planning_request_id
                .map_or_else(String::new, |id| id.to_string()),
            planning_request_id_short: row
                .planning_request_id
                .map_or_else(String::new, |id| short_request_id(&id.to_string())),
            prior_takes: row
                .prior_takes
                .iter()
                .map(|take| PriorTakeView {
                    attempt: take.attempt + 1,
                    request_id: take.planning_request_id.to_string(),
                    request_id_short: short_request_id(&take.planning_request_id.to_string()),
                    state: take.state.clone(),
                })
                .collect(),
            blocked_on: row.blocked_on.join(", "),
            budget: format_usd(row.budget_usd),
            spent: format_usd(spent),
        });
    }

    let mut view = BoardView {
        program_id: board.program_id.to_string(),
        program_id_short: short_request_id(&board.program_id.to_string()),
        purpose: board.purpose.clone(),
        paused: board.paused,
        wound_down,
        budget: format_usd(board.envelope_budget_usd),
        spent: format_usd(board.spent_usd),
        rows,
        needs_move,
        feed,
        programs,
        planning,
        error: None,
        fingerprint: String::new(),
        generated_at: ts(&now),
    };
    view.fingerprint = board_fingerprint(&view);
    Ok(view)
}

// ---------------------------------------------------------------------------
// Handlers (GET-only, like every dashboard route).
// ---------------------------------------------------------------------------

/// `GET /board` — the ticket-centric program board page.
pub(crate) async fn board_page(
    State(state): State<DashboardState>,
    Query(params): Query<BoardParams>,
) -> Response {
    match assemble_view(&state, params.program.as_deref()).await {
        Ok(view) => render(&BoardTemplate { view }),
        Err(response) => *response,
    }
}

/// `GET /board.json` — the 5s poll target: one material-change
/// fingerprint for the whole board (same pattern as `/progress.json`).
pub(crate) async fn board_json(
    State(state): State<DashboardState>,
    Query(params): Query<BoardParams>,
) -> Response {
    let view = match assemble_view(&state, params.program.as_deref()).await {
        Ok(view) => view,
        Err(response) => return *response,
    };
    let body = serde_json::json!({
        "generated_at": view.generated_at,
        "program_id": view.program_id,
        "fingerprint": view.fingerprint,
        "error": view.error,
    });
    (
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body.to_string(),
    )
        .into_response()
}

/// `GET /assets/board.js` — the board's polling client, embedded at
/// build time like every other asset (no external origin).
pub(crate) async fn board_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        include_str!("../assets/board.js"),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// Unit tests (DB-free): the waiting-on mapping, the stuck rule, the
// vocabulary, and the fingerprint's material-change contract.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    const PROGRAM: &str = "01900000-0000-7000-8000-000000000001";
    const PLANNING: &str = "01900000-0000-7000-8000-000000000002";
    const EXECUTION: &str = "01900000-0000-7000-8000-000000000003";

    fn program_id() -> Uuid {
        Uuid::parse_str(PROGRAM).expect("fixture program id")
    }

    fn planning_id() -> Uuid {
        Uuid::parse_str(PLANNING).expect("fixture planning id")
    }

    fn execution_id() -> Uuid {
        Uuid::parse_str(EXECUTION).expect("fixture execution id")
    }

    fn row(position: BoardPosition) -> BoardRow {
        BoardRow {
            member_id: "MAMBO-T-01".to_owned(),
            title: "Build the thing".to_owned(),
            position,
            status: "running".to_owned(),
            attempt: Some(0),
            planning_request_id: Some(planning_id()),
            execution_request_id: Some(execution_id()),
            prior_takes: Vec::new(),
            blocked_on: Vec::new(),
            evidence_request_ids: vec![planning_id(), execution_id()],
            budget_usd: 25.0,
        }
    }

    fn human_action(waiting: &WaitingOn) -> &str {
        match waiting {
            WaitingOn::Human { action, .. } => action,
            other => panic!("expected a human waiting-on, got {other:?}"),
        }
    }

    fn machine_what(waiting: &WaitingOn) -> &str {
        match waiting {
            WaitingOn::Machine { what } => what,
            other => panic!("expected a machine waiting-on, got {other:?}"),
        }
    }

    #[test]
    fn every_human_parked_position_names_the_exact_cli_verb() {
        let approve = waiting_on(
            &row(BoardPosition::PlanApproval),
            false,
            false,
            program_id(),
        );
        assert_eq!(
            human_action(&approve),
            format!("mambo approve plan {PLANNING} --approver <principal>")
        );
        let publish = waiting_on(
            &row(BoardPosition::AwaitingPublish {
                execution_request_id: execution_id(),
            }),
            false,
            false,
            program_id(),
        );
        assert_eq!(human_action(&publish), format!("mambo publish {EXECUTION}"));
        // `approve gate` takes the PLANNING id (SALSA-3-24), never the
        // execution id.
        let gate = waiting_on(
            &row(BoardPosition::GateHeld {
                gate: "code-review".to_owned(),
                execution_request_id: execution_id(),
            }),
            false,
            false,
            program_id(),
        );
        assert_eq!(
            human_action(&gate),
            format!("mambo approve gate {PLANNING} --approver <principal>")
        );
        let merge = waiting_on(
            &row(BoardPosition::AwaitingMerge {
                execution_request_id: Some(execution_id()),
            }),
            false,
            false,
            program_id(),
        );
        assert_eq!(human_action(&merge), format!("mambo merge {EXECUTION}"));
        let exhausted = waiting_on(
            &row(BoardPosition::RetryExhausted { attempts: 2 }),
            false,
            false,
            program_id(),
        );
        assert_eq!(
            human_action(&exhausted),
            format!("mambo escalation resolve {PROGRAM} --decision reject ...")
        );
    }

    #[test]
    fn escalations_route_by_disposition() {
        let unresolved = waiting_on(
            &row(BoardPosition::Escalated {
                gate: "verify".to_owned(),
                disposition: EscalationDisposition::Unresolved,
                resolve_request_id: execution_id(),
            }),
            false,
            false,
            program_id(),
        );
        assert_eq!(
            human_action(&unresolved),
            format!("mambo escalation resolve {EXECUTION} --decision accept|reject ...")
        );
        let accepted = waiting_on(
            &row(BoardPosition::Escalated {
                gate: "verify".to_owned(),
                disposition: EscalationDisposition::Accepted,
                resolve_request_id: execution_id(),
            }),
            false,
            false,
            program_id(),
        );
        assert_eq!(
            human_action(&accepted),
            format!("mambo approve plan {PLANNING} --approver <principal> --resolve-escalation")
        );
        let rejected = waiting_on(
            &row(BoardPosition::Escalated {
                gate: "verify".to_owned(),
                disposition: EscalationDisposition::Rejected,
                resolve_request_id: execution_id(),
            }),
            false,
            false,
            program_id(),
        );
        assert_eq!(
            human_action(&rejected),
            format!("mambo execute {PLANNING} --retry")
        );
    }

    #[test]
    fn machine_positions_name_their_actor_and_are_never_blank() {
        assert_eq!(
            machine_what(&waiting_on(
                &row(BoardPosition::Queued { ready: true }),
                false,
                false,
                program_id()
            )),
            "program dispatch sequencer (next in build order)"
        );
        let mut blocked = row(BoardPosition::Queued { ready: false });
        blocked.blocked_on = vec!["MAMBO-T-00".to_owned()];
        assert_eq!(
            machine_what(&waiting_on(&blocked, false, false, program_id())),
            "upstream merges: MAMBO-T-00"
        );
        assert_eq!(
            machine_what(&waiting_on(
                &row(BoardPosition::Planning),
                false,
                false,
                program_id()
            )),
            "planning agent (plan convergence)"
        );
        assert_eq!(
            machine_what(&waiting_on(
                &row(BoardPosition::Building {
                    execution_request_id: execution_id()
                }),
                false,
                false,
                program_id()
            )),
            format!("stage agents on execution {}", short_request_id(EXECUTION))
        );
        assert!(matches!(
            waiting_on(
                &row(BoardPosition::Merged { commit: None }),
                false,
                false,
                program_id()
            ),
            WaitingOn::Done
        ));
    }

    #[test]
    fn pause_turns_machine_dispatch_states_into_a_resume_action() {
        for position in [
            BoardPosition::Queued { ready: true },
            BoardPosition::Dispatched,
            BoardPosition::Planning,
            BoardPosition::RetryQueued { next_attempt: 1 },
        ] {
            let waiting = waiting_on(&row(position), true, false, program_id());
            assert_eq!(
                human_action(&waiting),
                format!("mambo program resume {PROGRAM}")
            );
        }
        // Human-parked states keep their own action under pause.
        let approve = waiting_on(&row(BoardPosition::PlanApproval), true, false, program_id());
        assert!(human_action(&approve).starts_with("mambo approve plan"));
    }

    fn rejected() -> BoardPosition {
        BoardPosition::Escalated {
            gate: "verify".to_owned(),
            disposition: EscalationDisposition::Rejected,
            resolve_request_id: execution_id(),
        }
    }

    #[test]
    fn a_paused_program_resting_on_rejections_is_wound_down() {
        // The wind-down case: paused, every member rejection-terminal,
        // merged or never started — with at least one rejection.
        let positions = [
            rejected(),
            BoardPosition::RetryQueued { next_attempt: 1 },
            BoardPosition::RetryExhausted { attempts: 2 },
            BoardPosition::Merged { commit: None },
            BoardPosition::Queued { ready: false },
        ];
        assert!(is_wound_down(true, positions.iter()));
        // The same rests without the pause are a live program.
        assert!(!is_wound_down(false, positions.iter()));
        // A pause alone (no rejection anywhere) is "paused", not wound
        // down — resuming is a real duty.
        let fresh = [
            BoardPosition::Queued { ready: true },
            BoardPosition::Merged { commit: None },
        ];
        assert!(!is_wound_down(true, fresh.iter()));
        assert!(!is_wound_down(true, [].iter()));
        // Any live or human-parked member keeps the duties real.
        for live in [
            BoardPosition::Building {
                execution_request_id: execution_id(),
            },
            BoardPosition::PlanApproval,
            BoardPosition::Escalated {
                gate: "verify".to_owned(),
                disposition: EscalationDisposition::Unresolved,
                resolve_request_id: execution_id(),
            },
        ] {
            let positions = [rejected(), live];
            assert!(!is_wound_down(true, positions.iter()));
        }
    }

    #[test]
    fn wound_down_waits_on_nobody() {
        // No eternal "waiting on operator": a wound-down program's
        // non-merged rests read wound-down, merged members are done.
        assert!(matches!(
            waiting_on(&row(rejected()), true, true, program_id()),
            WaitingOn::WoundDown
        ));
        assert!(matches!(
            waiting_on(
                &row(BoardPosition::RetryQueued { next_attempt: 1 }),
                true,
                true,
                program_id()
            ),
            WaitingOn::WoundDown
        ));
        assert!(matches!(
            waiting_on(
                &row(BoardPosition::Merged { commit: None }),
                true,
                true,
                program_id()
            ),
            WaitingOn::Done
        ));
    }

    #[test]
    fn stuck_fires_only_on_silent_machine_work_at_the_flat_threshold() {
        let now = Utc.timestamp_opt(1_766_992_800, 0).unwrap();
        let silent = Some(now - chrono::Duration::seconds(STUCK_AFTER_SECONDS));
        let fresh = Some(now - chrono::Duration::seconds(STUCK_AFTER_SECONDS - 1));
        let building = BoardPosition::Building {
            execution_request_id: execution_id(),
        };
        assert!(is_stuck(&building, now, silent));
        assert!(!is_stuck(&building, now, fresh));
        // No evidence at all: nothing to date staleness from.
        assert!(!is_stuck(&building, now, None));
        // Human-parked work is never stuck — it is "waiting on you".
        assert!(!is_stuck(&BoardPosition::PlanApproval, now, silent));
        assert!(!is_stuck(
            &BoardPosition::AwaitingMerge {
                execution_request_id: None
            },
            now,
            silent
        ));
    }

    #[test]
    fn the_position_vocabulary_is_fixed_and_total() {
        assert_eq!(
            position_label(&BoardPosition::Queued { ready: true }),
            "Queued"
        );
        assert_eq!(position_label(&BoardPosition::Dispatched), "Dispatched");
        assert_eq!(position_label(&BoardPosition::Planning), "Planning");
        assert_eq!(
            position_label(&BoardPosition::PlanApproval),
            "Plan approval"
        );
        assert_eq!(
            position_label(&BoardPosition::ExecutionQueued {
                next_ticket: "docs/tickets/x.md".to_owned(),
                ticket_index: 1,
            }),
            "Execution queued (ticket 2)"
        );
        assert_eq!(
            position_label(&BoardPosition::Building {
                execution_request_id: execution_id()
            }),
            "Building"
        );
        assert_eq!(
            position_label(&BoardPosition::Escalated {
                gate: "verify".to_owned(),
                disposition: EscalationDisposition::Rejected,
                resolve_request_id: execution_id(),
            }),
            "Escalated (rejected)"
        );
        assert_eq!(
            position_label(&BoardPosition::GateHeld {
                gate: "code-review".to_owned(),
                execution_request_id: execution_id(),
            }),
            "Gate held (code-review)"
        );
        assert_eq!(
            position_label(&BoardPosition::RetryExhausted { attempts: 2 }),
            "Retry exhausted (2 attempts)"
        );
        assert_eq!(
            position_label(&BoardPosition::Merged { commit: None }),
            "Merged"
        );
    }

    #[test]
    fn the_fingerprint_tracks_material_change_not_clock_advance() {
        let view = |position: &str, waiting_who: &str| BoardView {
            program_id: PROGRAM.to_owned(),
            program_id_short: short_request_id(PROGRAM),
            purpose: "p".to_owned(),
            paused: false,
            wound_down: false,
            budget: "$100.00".to_owned(),
            spent: "$1.00".to_owned(),
            rows: vec![BoardRowView {
                member_id: "MAMBO-T-01".to_owned(),
                title: "t".to_owned(),
                position: position.to_owned(),
                position_class: "working",
                waiting_kind: "machine",
                waiting_who: waiting_who.to_owned(),
                waiting_action: String::new(),
                waiting_age: "2m ago".to_owned(),
                attempt: "take 1".to_owned(),
                planning_request_id: PLANNING.to_owned(),
                planning_request_id_short: short_request_id(PLANNING),
                prior_takes: Vec::new(),
                blocked_on: String::new(),
                budget: "$25.00".to_owned(),
                spent: "$0.10".to_owned(),
            }],
            needs_move: Vec::new(),
            feed: Vec::new(),
            programs: Vec::new(),
            planning: Vec::new(),
            error: None,
            fingerprint: String::new(),
            generated_at: "2026-01-01T00:00:00Z".to_owned(),
        };
        let base = board_fingerprint(&view("Building", "stage agents"));
        assert_eq!(base, board_fingerprint(&view("Building", "stage agents")));
        assert_ne!(
            base,
            board_fingerprint(&view("Awaiting merge", "stage agents"))
        );
        assert_ne!(base, board_fingerprint(&view("Building", "planning agent")));
        // A rendered relative age is NOT material: only hashed fields are.
        let mut aged = view("Building", "stage agents");
        aged.rows[0].waiting_age = "3m ago".to_owned();
        aged.generated_at = "2026-01-01T00:01:00Z".to_owned();
        assert_eq!(base, board_fingerprint(&aged));
        // A planning-lane transition IS material: the lane must repaint
        // when a run's status or step moves.
        let mut planned = view("Building", "stage agents");
        planned.planning.push(PlanningRowView {
            label: "decomposition".to_owned(),
            run_key: format!("{PROGRAM}--decomposition-1"),
            workflow: "program-decomposition".to_owned(),
            status: "in_flight".to_owned(),
            step: "enqueued".to_owned(),
            state_class: "working",
            age: "1m ago".to_owned(),
        });
        let planned_base = board_fingerprint(&planned);
        assert_ne!(base, planned_base);
        planned.planning[0].step = "decomposition-escalated".to_owned();
        assert_ne!(planned_base, board_fingerprint(&planned));
        // But its rendered age is presentational only.
        planned.planning[0].step = "enqueued".to_owned();
        planned.planning[0].age = "9m ago".to_owned();
        assert_eq!(planned_base, board_fingerprint(&planned));
    }

    /// The planning lane's label and pill class are pure mappings of the
    /// engine's run-key and status/step conventions.
    #[test]
    fn planning_rows_name_run_keys_and_classify_states() {
        assert_eq!(planning_label(PROGRAM, PROGRAM), "PRD");
        assert_eq!(
            planning_label(&format!("{PROGRAM}--prd-retry-1"), PROGRAM),
            "PRD retry 1"
        );
        assert_eq!(
            planning_label(&format!("{PROGRAM}--decomposition-1"), PROGRAM),
            "decomposition"
        );
        assert_eq!(
            planning_label(&format!("{PROGRAM}--decomposition-retry-1"), PROGRAM),
            "decomposition rework 1"
        );
        // Unknown suffixes render verbatim — never guessed.
        assert_eq!(
            planning_label(&format!("{PROGRAM}--surprise-2"), PROGRAM),
            "surprise-2"
        );

        assert_eq!(planning_state_class("in_flight", "enqueued"), "working");
        assert_eq!(planning_state_class("awaiting_human", "any"), "escalated");
        assert_eq!(planning_state_class("parked", "any"), "escalated");
        assert_eq!(
            planning_state_class("terminal", "decomposition-escalated"),
            "escalated"
        );
        assert_eq!(
            planning_state_class("terminal", "decomposition-abandoned"),
            "escalated"
        );
        assert_eq!(planning_state_class("terminal", "program-pending"), "done");
        assert_eq!(
            planning_state_class("terminal", "decomposition-planned"),
            "done"
        );
    }

    #[test]
    fn feed_lines_probe_the_envelope_presentationally() {
        let terminal = serde_json::json!({
            "outcome": {"status": "ACCEPTED"},
            "stages": [{"stage_id": "s1"}, {"stage_id": "s2"}],
        });
        assert_eq!(
            feed_line(terminal.to_string().as_bytes()),
            "accepted (2 stages)"
        );
        let narration = serde_json::json!({
            "outcome": {"status": "NARRATED"},
            "stages": [],
        });
        assert_eq!(
            feed_line(narration.to_string().as_bytes()),
            "narrated (narration/grant)"
        );
        assert_eq!(feed_line(b"not json"), "evidence recorded");
        assert_eq!(feed_line(b"{}"), "evidence recorded");
    }
}
