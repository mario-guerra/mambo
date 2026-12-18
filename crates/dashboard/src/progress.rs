//! MAMBO-5-04 live-progress model — pure, clock-free derivation.
//!
//! Every function is deterministic in its arguments (explicit `now`, no
//! I/O): the stage pipeline strip, attempt counters against the frozen
//! contract budgets, the honest elapsed/staleness tier, and the change
//! fingerprint the polling client compares. Two durable sources feed it:
//! stage facts from the newest stored envelope (written at stage
//! completion) and execution-operation rows (written at dispatch, before
//! the stage runs), so a stage in progress is visible before its first
//! evidence lands. The model never claims percent completion for
//! probabilistic stages — elapsed time is labeled as elapsed time.

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use runs::{Queue, RunSummary, StageFact, StageOperation, SubStatus};
use serde::Serialize;

use crate::present;

/// The planning loop's stage order (ticket §2.3).
const PLANNING_PIPELINE: [&str; 6] = [
    "architect",
    "critique",
    "pm",
    "tickets",
    "happy-gate",
    "product",
];

/// The execution loop's stage order (ticket §2.3).
const EXECUTION_PIPELINE: [&str; 4] = ["code", "review", "fix", "test"];

/// The program chain's PRD phase order (`program.v1`): the stages its
/// planning envelope records on the way to Gate P ratification.
const PROGRAM_PRD_PIPELINE: [&str; 6] = [
    "intake-classify",
    "context-snapshot",
    "pm",
    "critique",
    "revise",
    "prd-lint",
];

/// The program chain's decomposition phase order: the stages recorded
/// between Gate P ratification and Gate D.
const PROGRAM_DECOMPOSITION_PIPELINE: [&str; 4] = ["architect", "critique", "revise", "tickets"];

/// MAMBO-5-12: the full planning plane in canonical order — the strip's
/// six core stages plus the pipeline-adjacent stages that only some runs
/// record (intake-classify, prd-lint, revise). The unified pipeline view
/// renders every stage the pipeline ran; the extras appear only when the
/// run recorded facts for them, so no phantom chips are ever claimed.
const FULL_PLANNING_ORDER: [&str; 9] = [
    "intake-classify",
    "prd-lint",
    "architect",
    "critique",
    "revise",
    "pm",
    "tickets",
    "happy-gate",
    "product",
];

/// Quiet badge threshold: ten minutes without a durable signal (§2.4).
const QUIET_AFTER_SECONDS: i64 = 600;

/// Stalled badge threshold: the 75-minute stage timeout (§2.4). Also the
/// ceiling of the elapsed time bar.
const STALLED_AFTER_SECONDS: i64 = 4500;

/// The frozen stage contracts carrying loop budgets, embedded at build
/// time (read-only — the files themselves are never touched). Only the
/// looping stages declare `verdict_spec.max_loops`.
const STAGE_CONTRACTS: [(&str, &str); 4] = [
    (
        "critique",
        include_str!("../../../contracts/stages/critique.v0.json"),
    ),
    (
        "happy-gate",
        include_str!("../../../contracts/stages/happy-gate.v0.json"),
    ),
    (
        "review",
        include_str!("../../../contracts/stages/review.v0.json"),
    ),
    (
        "test",
        include_str!("../../../contracts/stages/test.v0.json"),
    ),
];

/// The contract loop budget (`verdict_spec.max_loops`) for a stage, parsed
/// once from the embedded frozen contracts. `None` for stages without one.
fn attempt_budget(stage: &str) -> Option<u64> {
    static BUDGETS: OnceLock<HashMap<&'static str, u64>> = OnceLock::new();
    BUDGETS
        .get_or_init(|| {
            STAGE_CONTRACTS
                .iter()
                .filter_map(|(name, text)| {
                    let contract: serde_json::Value = serde_json::from_str(text).ok()?;
                    let budget = contract.get("verdict_spec")?.get("max_loops")?.as_u64()?;
                    Some((*name, budget))
                })
                .collect()
        })
        .get(stage)
        .copied()
}

/// MAMBO-5-10: the per-stage drill-down address of one chip — present
/// only for stages with durable operation rows (completed, held, and
/// live attempts are addressable; pending and facts-only stages render
/// unlinked). The template builds the href from these parts with the
/// established `|urlencode_strict` discipline.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SegmentLink {
    pub(crate) request_id: String,
    /// The latest recorded attempt for the stage.
    pub(crate) attempt: i64,
}

/// One segment of the pipeline strip, display-ready.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct SegmentView {
    pub(crate) name: &'static str,
    /// `done` | `active` | `held` | `escalated` | `pending` — doubles as
    /// the CSS class suffix.
    pub(crate) state: &'static str,
    /// Small visible annotation: attempt counter and/or hold count.
    pub(crate) label: String,
    /// Full tooltip text.
    pub(crate) title: String,
    /// Whether this segment pulses (the in-flight frontier only).
    pub(crate) pulse: bool,
    /// MAMBO-5-10: the chip's per-stage view address, when one exists.
    pub(crate) link: Option<SegmentLink>,
}

/// One run's live-progress view: the strip, the honest liveness fields,
/// and the change fingerprint. Serialized verbatim on `/progress.json`.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ProgressView {
    pub(crate) segments: Vec<SegmentView>,
    /// `in <stage> for <duration>` (or the awaiting-first-evidence form);
    /// empty when the run is not in flight.
    pub(crate) stage_note: String,
    /// The note's constant prefix — the client re-derives the live
    /// duration from `stage_since` and re-attaches this text.
    pub(crate) note_prefix: String,
    /// RFC 3339 instant the duration counts from; empty when none.
    pub(crate) stage_since: String,
    /// The most recent durable timestamp: evidence arrival, stage fact,
    /// or operation-row dispatch/completion — whichever is newest.
    pub(crate) last_signal_at: String,
    pub(crate) last_signal_age: String,
    /// More than ten minutes of silence (in-flight runs only).
    pub(crate) quiet: bool,
    /// Silence past the 75-minute stage timeout (in-flight runs only).
    pub(crate) stalled: bool,
    /// The newest persisted transcript chunk is fresh (within the quiet
    /// threshold): agents are observably producing output right now.
    pub(crate) streaming: bool,
    /// Relative age of that newest chunk (`3s ago`); empty when not
    /// streaming.
    pub(crate) streaming_age: String,
    /// An escalated run with an OPEN operation row: a disposition resumed
    /// it and a stage is genuinely running — the row must not read as a
    /// dead escalation.
    pub(crate) resumed: bool,
    /// Elapsed-in-stage bar (detail page): labeled elapsed time against
    /// the 75-minute ceiling — never a completion claim.
    pub(crate) show_bar: bool,
    pub(crate) elapsed_pct: u8,
    pub(crate) elapsed_text: String,
    /// Change-detection signature folded into the row fingerprint.
    pub(crate) signature: String,
}

/// Per-stage rollup from one source (envelope facts or operation rows).
#[derive(Debug, Default, Clone)]
struct StageTally {
    latest_verdict: Option<String>,
    attempts: u64,
    holds: u64,
    entries: u64,
    open_since: Option<DateTime<Utc>>,
}

/// Which program-chain phase the newest stored envelope describes. The
/// chain writes one envelope per phase, so its stage facts are always
/// phase-homogeneous: `architect`/`tickets` facts can only come from the
/// decomposition phase, `pm`/`prd-lint` only from the PRD phase. With no
/// facts at all (a phase just dispatched, nothing recorded yet) the queue
/// classification decides: a ratified or dispatched chain is past Gate P.
pub(crate) fn program_phase(summary: &RunSummary, facts: &[StageFact]) -> ProgramPhase {
    // An active derived generation is newer than the parent chain facts by
    // construction of the shared runs projection. Let its engine-key role
    // choose the phase so rejected PRD history cannot paint a live
    // decomposition rework as PRD work.
    if let Some(activity) = summary.program_activity.as_ref()
        && activity.status != "terminal"
    {
        if activity.label.starts_with("decomposition") {
            return ProgramPhase::Decomposition;
        }
        if activity.label.starts_with("PRD") {
            return ProgramPhase::Prd;
        }
    }
    if facts
        .iter()
        .any(|fact| fact.name == "architect" || fact.name == "tickets")
    {
        ProgramPhase::Decomposition
    } else if !facts.is_empty() {
        ProgramPhase::Prd
    } else if matches!(
        summary.sub_status,
        SubStatus::Ratified | SubStatus::ExecutionDispatched
    ) {
        ProgramPhase::Decomposition
    } else {
        ProgramPhase::Prd
    }
}

/// The two phases a program chain records on one evidence chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProgramPhase {
    /// Intake through PRD lint — everything before Gate P ratification.
    Prd,
    /// Architect through tickets — everything before Gate D.
    Decomposition,
}

/// Derives the live-progress view for one run. `None` when the workflow
/// type has no known stage pipeline (unknown workflows) — the strip
/// simply does not render, the quieter choice. Program chains render the
/// current phase's pipeline (the newest envelope is always exactly one
/// phase).
#[allow(clippy::too_many_lines)]
pub(crate) fn run_progress(
    summary: &RunSummary,
    facts: &[StageFact],
    ops: &[StageOperation],
    pulse: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> Option<ProgressView> {
    let pipeline: &[&str] = match summary.workflow_type.as_str() {
        "plan" => &PLANNING_PIPELINE,
        "execute" => &EXECUTION_PIPELINE,
        "program" => match program_phase(summary, facts) {
            ProgramPhase::Prd => &PROGRAM_PRD_PIPELINE,
            ProgramPhase::Decomposition => &PROGRAM_DECOMPOSITION_PIPELINE,
        },
        _ => return None,
    };
    let in_flight = summary.queue == Queue::InFlight;

    // Envelope stage facts, grouped per pipeline stage. Envelope order is
    // chronological, so the last entry's verdict is the latest.
    let mut fact_tallies: HashMap<&str, StageTally> = HashMap::new();
    let mut latest_fact_ended: Option<DateTime<Utc>> = None;
    for fact in facts {
        latest_fact_ended = latest_fact_ended.max(Some(fact.ended_at));
        let Some(name) = pipeline.iter().find(|stage| **stage == fact.name) else {
            continue;
        };
        let tally = fact_tallies.entry(name).or_default();
        tally.entries += 1;
        tally.attempts = tally.attempts.max(fact.attempts).max(tally.entries);
        if fact.verdict == "hold" {
            tally.holds += 1;
        }
        tally.latest_verdict = Some(fact.verdict.clone());
    }

    // Durable operation rows (execution runs): dispatch order; an open row
    // marks the stage currently running and when it started. Where a stage
    // has operation rows they are the single source for it, so facts never
    // double-count attempts or holds.
    let mut op_tallies: HashMap<&str, StageTally> = HashMap::new();
    let mut last_op_signal: Option<DateTime<Utc>> = None;
    let mut open_op: Option<(&str, DateTime<Utc>)> = None;
    for op in ops {
        last_op_signal = last_op_signal
            .max(Some(op.dispatched_at))
            .max(op.completed_at);
        let Some(name) = pipeline.iter().find(|stage| **stage == op.stage_name) else {
            continue;
        };
        let tally = op_tallies.entry(name).or_default();
        tally.entries += 1;
        tally.attempts = tally.attempts.max(u64::try_from(op.attempt).unwrap_or(0));
        if op.completed {
            if let Some(verdict) = &op.stage_verdict {
                if verdict == "hold" {
                    tally.holds += 1;
                }
                tally.latest_verdict = Some(verdict.clone());
            }
        } else {
            tally.open_since = Some(op.dispatched_at);
            open_op = Some((name, op.dispatched_at));
        }
    }

    let tally_for = |name: &str| op_tallies.get(name).or_else(|| fact_tallies.get(name));
    let advanced = |name: &str| {
        tally_for(name)
            .and_then(|tally| tally.latest_verdict.as_deref())
            .is_some_and(|verdict| matches!(verdict, "pass" | "go" | "report"))
    };
    // The frontier: the first pipeline stage not advanced past.
    let frontier = pipeline.iter().position(|stage| !advanced(stage));

    // No durable started-marker and no evidence yet: the honest state is
    // "awaiting first evidence", never a claimed active stage.
    let awaiting_first = in_flight && facts.is_empty() && ops.is_empty();

    // The active segment: an open operation row wins (durable
    // started-marker); otherwise the in-flight frontier.
    let active: Option<usize> = if awaiting_first {
        None
    } else if let Some((name, _)) = open_op {
        pipeline.iter().position(|stage| *stage == name)
    } else if in_flight {
        frontier
    } else {
        None
    };

    // An escalated run with an open operation row was RESUMED by an
    // accepted disposition: a stage is genuinely running, and the strip
    // must read as live work, not a dead escalation.
    let resumed = summary.queue == Queue::Escalated && open_op.is_some();
    let live = in_flight || resumed;

    // Escalated runs mark the named gate's segment; when the gate names no
    // pipeline stage, the frontier (or the last touched stage) carries it.
    // A resumed run suppresses the marker: the open stage carries the
    // truth instead.
    let escalated_gate = match &summary.sub_status {
        SubStatus::EscalationGate(gate) => Some(gate.as_str()),
        _ => None,
    };
    let escalated_target: Option<usize> = if summary.queue == Queue::Escalated && !resumed {
        pipeline
            .iter()
            .position(|stage| Some(*stage) == escalated_gate)
            .or(frontier)
            .or_else(|| {
                pipeline
                    .iter()
                    .rposition(|stage| tally_for(stage).is_some())
            })
    } else {
        None
    };

    // The honest stage note and the instant its duration counts from.
    let (note_prefix, since): (String, Option<DateTime<Utc>>) = if awaiting_first {
        let prefix = if summary.sub_status == SubStatus::DispatchedAwaitingEvidence {
            "stage dispatched, awaiting first evidence —"
        } else {
            "awaiting first evidence —"
        };
        (prefix.to_owned(), Some(summary.last_activity_at))
    } else if let Some(index) = active {
        let stage_since = tally_for(pipeline[index])
            .and_then(|tally| tally.open_since)
            .unwrap_or_else(|| {
                // No durable started-marker for this stage: fall back to
                // the newest evidence arrival.
                summary
                    .last_activity_at
                    .max(latest_fact_ended.unwrap_or(summary.last_activity_at))
            });
        let prefix = if resumed {
            format!("resumed — in {} for", pipeline[index])
        } else {
            format!("in {} for", pipeline[index])
        };
        (prefix, Some(stage_since))
    } else {
        (String::new(), None)
    };
    let stage_note = match since {
        Some(instant) => format!(
            "{note_prefix} {}",
            present::duration_short((now - instant).num_seconds())
        ),
        None => String::new(),
    };

    // Liveness keys off the most recent durable timestamp of any kind —
    // including the newest persisted transcript chunk (`pulse`): an agent
    // streaming output is alive even though its phase envelope only lands
    // when the whole phase ends.
    let last_signal_at = [
        Some(summary.last_activity_at),
        last_op_signal,
        latest_fact_ended,
        pulse,
    ]
    .into_iter()
    .flatten()
    .max()
    .unwrap_or(summary.last_activity_at);
    let silence = (now - last_signal_at).num_seconds();
    let quiet = live && silence > QUIET_AFTER_SECONDS;
    let stalled = live && silence > STALLED_AFTER_SECONDS;
    // Agents are visibly producing output right now: the newest transcript
    // chunk is fresh. This is a positive observation, never an inference.
    let streaming =
        live && pulse.is_some_and(|instant| (now - instant).num_seconds() <= QUIET_AFTER_SECONDS);
    let streaming_age = match (streaming, pulse) {
        (true, Some(instant)) => present::relative_age(now, instant),
        _ => String::new(),
    };

    // Elapsed-in-stage against the 75-minute ceiling — explicitly labeled
    // as elapsed time, never completion.
    let (show_bar, elapsed_pct, elapsed_text) = match (live, since) {
        (true, Some(instant)) => {
            let seconds = (now - instant).num_seconds().max(0);
            let pct = u8::try_from((seconds * 100 / STALLED_AFTER_SECONDS).min(100)).unwrap_or(100);
            (
                true,
                pct,
                format!(
                    "elapsed {} of 75m stage ceiling",
                    present::duration_short(seconds)
                ),
            )
        }
        _ => (false, 0_u8, String::new()),
    };

    let mut segments = Vec::with_capacity(pipeline.len());
    for (index, name) in pipeline.iter().enumerate() {
        let tally = tally_for(name);
        let verdict = tally.and_then(|tally| tally.latest_verdict.clone());
        let attempts = tally.map_or(0, |tally| tally.attempts);
        let holds = tally.map_or(0, |tally| tally.holds);
        let state: &'static str = if escalated_target == Some(index) {
            "escalated"
        } else if active == Some(index) {
            if verdict.as_deref() == Some("hold") {
                "held"
            } else {
                "active"
            }
        } else if verdict.as_deref() == Some("hold") {
            "held"
        } else if tally.is_some() {
            "done"
        } else {
            "pending"
        };
        let pulse = live && active == Some(index);
        let budget = attempt_budget(name);
        let mut label_parts: Vec<String> = Vec::new();
        if let Some(budget) = budget
            && attempts > 0
            && (pulse || state == "held" || attempts > 1)
        {
            label_parts.push(format!("{attempts}/{budget}"));
        }
        if holds > 0 && (state == "held" || state == "escalated") {
            label_parts.push(if holds == 1 {
                "1 hold".to_owned()
            } else {
                format!("{holds} holds")
            });
        }
        let mut title = format!("{name}: {state}");
        if attempts > 0 {
            title.push_str(&format!(", attempt {attempts}"));
            if let Some(budget) = budget {
                title.push_str(&format!(" of {budget}"));
            }
        }
        if holds > 0 {
            title.push_str(&format!(
                ", {holds} hold{}",
                if holds == 1 { "" } else { "s" }
            ));
        }
        // MAMBO-5-10: durable operation rows make the stage attempt
        // addressable — the chip links to the latest attempt's view.
        let link = op_tallies.get(name).map(|tally| SegmentLink {
            request_id: summary.request_id.clone(),
            attempt: i64::try_from(tally.attempts.max(1)).unwrap_or(1),
        });
        segments.push(SegmentView {
            name,
            state,
            label: label_parts.join(" · "),
            title,
            pulse,
            link,
        });
    }

    let signature_segments: Vec<String> = segments
        .iter()
        .map(|segment| format!("{}:{}:{}", segment.name, segment.state, segment.label))
        .collect();
    let tier = if stalled {
        "stalled"
    } else if quiet {
        "quiet"
    } else if streaming {
        "streaming"
    } else {
        "fresh"
    };
    let signature = format!(
        "{}|{}|{}|{}|{}",
        signature_segments.join(","),
        tier,
        last_signal_at.timestamp_micros(),
        since.map_or(0, |instant| instant.timestamp_micros()),
        resumed,
    );

    Some(ProgressView {
        segments,
        stage_note,
        note_prefix,
        stage_since: since.map_or_else(String::new, |instant| {
            instant.to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        }),
        last_signal_at: last_signal_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        last_signal_age: present::relative_age(now, last_signal_at),
        quiet,
        stalled,
        streaming,
        streaming_age,
        resumed,
        show_bar,
        elapsed_pct,
        elapsed_text,
        signature,
    })
}

/// MAMBO-8-01: the execution plane a pipeline *will* run, every stage
/// pending. The mockup's run view always shows both planes; a plan that
/// has not dispatched yet therefore renders its execution plane from the
/// declared execution stage order (the same frozen constant the live
/// strip is built from) with nothing claimed about any stage. No
/// evidence is implied: every node is `pending`, carries no link and
/// opens no panel.
/// MAMBO-8-01 (C1): the declared planning order with nothing claimed —
/// the planning plane of a plan run whose progress the read model has
/// not computed (no recorded stage facts at all). Every node is pending,
/// so the plane states the shape of the pipeline and claims no work.
pub(crate) fn unrecorded_planning_segments() -> Vec<SegmentView> {
    PLANNING_PIPELINE
        .iter()
        .map(|name| SegmentView {
            name,
            state: "pending",
            label: String::new(),
            title: format!("{name}: nothing recorded"),
            pulse: false,
            link: None,
        })
        .collect()
}

pub(crate) fn undispatched_execution_segments() -> Vec<SegmentView> {
    EXECUTION_PIPELINE
        .iter()
        .map(|name| SegmentView {
            name,
            state: "pending",
            label: String::new(),
            title: format!("{name}: not dispatched"),
            pulse: false,
            link: None,
        })
        .collect()
}

/// The PRD phase of a program chain rendered after Gate P: ratification
/// is the only road into the decomposition phase, so every PRD stage
/// completed. The newest envelope no longer carries those facts, so the
/// chips are plain — done, unlinked, claiming only the phase outcome.
pub(crate) fn ratified_prd_segments() -> Vec<SegmentView> {
    PROGRAM_PRD_PIPELINE
        .iter()
        .map(|name| SegmentView {
            name,
            state: "done",
            label: String::new(),
            title: format!("{name}: completed — the PRD was ratified at Gate P"),
            pulse: false,
            link: None,
        })
        .collect()
}

/// The decomposition phase of a program chain before Gate P: nothing
/// claimed about any stage.
pub(crate) fn pending_decomposition_segments() -> Vec<SegmentView> {
    PROGRAM_DECOMPOSITION_PIPELINE
        .iter()
        .map(|name| SegmentView {
            name,
            state: "pending",
            label: String::new(),
            title: format!("{name}: awaiting Gate P ratification"),
            pulse: false,
            link: None,
        })
        .collect()
}

/// Whether a program strip's segments describe the decomposition phase —
/// the phase choice [`run_progress`] already made, read back from the
/// segments themselves so every consumer derives the same answer.
pub(crate) fn is_decomposition_strip(segments: &[SegmentView]) -> bool {
    segments
        .first()
        .is_some_and(|segment| segment.name == "architect")
}

/// MAMBO-5-12 (AC1/AC2): the plan plane of the unified pipeline strip —
/// the run's canonical planning segments merged, in canonical order, with
/// every pipeline-adjacent planning stage the run actually recorded facts
/// for (intake-classify, prd-lint, revise). Extras derive their state
/// from the latest recorded verdict (`held` on a hold, `done` otherwise);
/// a stage the pipeline never ran renders no chip, so the strip shows
/// every stage that ran and claims nothing more. Pure and clock-free.
pub(crate) fn plan_plane_segments(
    canonical: &[SegmentView],
    facts: &[StageFact],
) -> Vec<SegmentView> {
    FULL_PLANNING_ORDER
        .iter()
        .filter_map(|name| {
            canonical
                .iter()
                .find(|segment| segment.name == *name)
                .cloned()
                .or_else(|| extra_plan_segment(name, facts))
        })
        .collect()
}

/// One extra planning-stage chip from recorded envelope facts; `None`
/// when the stage never ran.
fn extra_plan_segment(name: &'static str, facts: &[StageFact]) -> Option<SegmentView> {
    let mut tally = StageTally::default();
    for fact in facts.iter().filter(|fact| fact.name == name) {
        tally.entries += 1;
        tally.attempts = tally.attempts.max(fact.attempts).max(tally.entries);
        if fact.verdict == "hold" {
            tally.holds += 1;
        }
        tally.latest_verdict = Some(fact.verdict.clone());
    }
    let verdict = tally.latest_verdict?;
    let state: &'static str = if verdict == "hold" { "held" } else { "done" };
    let mut title = format!("{name}: {state}");
    if tally.attempts > 0 {
        title.push_str(&format!(", attempt {}", tally.attempts));
    }
    if tally.holds > 0 {
        title.push_str(&format!(
            ", {} hold{}",
            tally.holds,
            if tally.holds == 1 { "" } else { "s" }
        ));
    }
    Some(SegmentView {
        name,
        state,
        label: if tally.attempts > 1 {
            format!("attempt {}", tally.attempts)
        } else {
            String::new()
        },
        title,
        pulse: false,
        link: None,
    })
}

/// 2026-12-06 amendment (gap #94): exactly one plain-language action
/// banner per run, derived from the frozen queue/sub-status
/// classification — presentation only, queue semantics untouched. Three
/// visually distinct families: the automation is working, the operator
/// owes an action (with the concrete next command carrying the real
/// request id), or the run has ended.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct ActionBanner {
    /// `working` | `waiting` | `ended` — doubles as the CSS class suffix.
    pub(crate) family: &'static str,
    /// The plain-language sentence.
    pub(crate) text: String,
    /// The concrete operator command carrying the real request id; empty
    /// when no command is owed.
    pub(crate) command: String,
    /// MAMBO-5-10: next-step guidance for a working execution run — what
    /// follows the live stage per the deterministic verdict→transition
    /// map. Presentation only; empty when the page has no attempt data
    /// or no stage is live.
    pub(crate) next: String,
}

/// Derives the run's single action banner. The optional progress view
/// contributes presentation detail only: the pulsing stage's name for the
/// working sentence, and the `resumed` signal (an escalated run whose
/// accepted disposition re-opened a stage is genuinely working — telling
/// the operator to resolve an escalation they already resolved would be
/// wrong guidance).
pub(crate) fn action_banner(summary: &RunSummary, progress: Option<&ProgressView>) -> ActionBanner {
    let active_stage = progress.and_then(|view| {
        view.segments
            .iter()
            .find(|segment| segment.pulse)
            .map(|segment| segment.name)
    });
    let resumed = progress.is_some_and(|view| view.resumed);
    let decomposition_phase = summary.workflow_type == "program"
        && progress.is_some_and(|view| is_decomposition_strip(&view.segments));
    let request_id = summary.request_id.as_str();
    match summary.queue {
        Queue::InFlight => match &summary.sub_status {
            // Parked sub-statuses halt plan progression on an operator
            // verb: honest guidance is the waiting family, not "working".
            SubStatus::PublicationParked => ActionBanner {
                family: "waiting",
                text: "waiting on operator — execution accepted; plan progression parked on \
                       publication"
                    .to_owned(),
                command: String::new(),
                next: String::new(),
            },
            SubStatus::GateParked(label) => ActionBanner {
                family: "waiting",
                text: format!(
                    "waiting on operator — parked at gate {} awaiting release",
                    label.strip_prefix("gate-parked:").unwrap_or(label)
                ),
                command: String::new(),
                next: String::new(),
            },
            sub_status => working_banner(
                summary,
                sub_status,
                active_stage,
                resumed,
                decomposition_phase,
            ),
        },
        Queue::Escalated if resumed => working_banner(
            summary,
            &summary.sub_status,
            active_stage,
            resumed,
            decomposition_phase,
        ),
        // A parked program chain owes a ratification verb, not an
        // execution one: Gate P ratifies the converged PRD, Gate D (the
        // decomposition phase's park) ratifies the ticket DAG and is
        // followed by the dispatch verb. A plan run owes `mambo execute`.
        Queue::AwaitingRatification if summary.workflow_type == "program" => {
            if decomposition_phase {
                ActionBanner {
                    family: "waiting",
                    text: "waiting on operator — ticket DAG converged; ratify, then dispatch:"
                        .to_owned(),
                    command: format!(
                        "mambo approve dag {request_id} --approver <principal> && \
                         mambo program dispatch {request_id}"
                    ),
                    next: String::new(),
                }
            } else {
                ActionBanner {
                    family: "waiting",
                    text: "waiting on operator — PRD converged; review and ratify:".to_owned(),
                    command: format!("mambo approve prd {request_id} --approver <principal>"),
                    next: String::new(),
                }
            }
        }
        Queue::AwaitingRatification => ActionBanner {
            family: "waiting",
            text: match summary.sub_status {
                SubStatus::AwaitingPrdRatification => {
                    "waiting on operator — PRD converged; ratify and dispatch:"
                }
                _ => "waiting on operator — plan converged; ratify and dispatch:",
            }
            .to_owned(),
            command: format!("mambo execute {request_id}"),
            next: String::new(),
        },
        // MAMBO-6-02 honest edge case: a killed execution is not an
        // unresolved escalation record, so the resolve verb would be
        // wrong guidance — the specific line states the fact instead of
        // fabricating a command that cannot run.
        Queue::Escalated if summary.sub_status == SubStatus::ExecutionKilled => ActionBanner {
            family: "waiting",
            text: "waiting on operator — the dispatched execution was killed; the plan \
                   cannot progress until a fresh execution is dispatched"
                .to_owned(),
            command: String::new(),
            next: String::new(),
        },
        Queue::Escalated => ActionBanner {
            family: "waiting",
            text: match &summary.sub_status {
                SubStatus::EscalationGate(gate) => format!(
                    "waiting on operator — escalated at gate {gate}; review defects and resolve:"
                ),
                SubStatus::Unreadable => "waiting on operator — the latest evidence record is \
                                          unreadable; review and resolve:"
                    .to_owned(),
                other => format!(
                    "waiting on operator — escalated ({}); review defects and resolve:",
                    other.label()
                ),
            },
            command: escalation_resolve_command(request_id),
            next: String::new(),
        },
        Queue::Terminal => ActionBanner {
            family: "ended",
            text: format!("ended — {}", summary.sub_status.label()),
            command: String::new(),
            next: String::new(),
        },
    }
}

/// MAMBO-8-01 D2: the disposition command for one escalated run — the
/// single spelling both the action banner and the escalation card
/// render, so the operator is never shown two different verbs.
pub(crate) fn escalation_resolve_command(request_id: &str) -> String {
    format!("mambo escalation resolve {request_id} --decision accept|reject ...")
}

/// The working-family sentence names what is running: the pulsing stage
/// (and its plane — MAMBO-6-02) when the strip knows one, otherwise the
/// sub-status phase in plain words. A program chain's ratification leads
/// to the decomposition run, not an execution.
fn working_banner(
    summary: &RunSummary,
    sub_status: &SubStatus,
    active_stage: Option<&'static str>,
    resumed: bool,
    decomposition_phase: bool,
) -> ActionBanner {
    let program = summary.workflow_type == "program";
    let plane = move |stage: &str| {
        if program {
            if decomposition_phase {
                "decomposition"
            } else {
                "PRD"
            }
        } else if present::execution_pipeline_position(stage).is_some() {
            "execution"
        } else {
            "plan"
        }
    };
    let naming = match active_stage {
        Some(stage) if resumed => format!("resumed, in {stage} ({} plane)", plane(stage)),
        Some(stage) => format!("in {stage} ({} plane)", plane(stage)),
        None => match sub_status {
            SubStatus::Planning => "planning".to_owned(),
            SubStatus::DispatchedAwaitingEvidence => {
                "dispatched, awaiting first evidence".to_owned()
            }
            SubStatus::Ratified if program => "PRD ratified, decomposition dispatched".to_owned(),
            SubStatus::Ratified => "plan ratified, dispatching execution".to_owned(),
            SubStatus::ExecutionDispatched => "execution dispatched".to_owned(),
            SubStatus::ResolutionAccepted => "escalation resolved, resuming".to_owned(),
            other => other.label().to_owned(),
        },
    };
    ActionBanner {
        family: "working",
        text: format!("system working — {naming}; no action needed"),
        command: String::new(),
        next: String::new(),
    }
}

/// MAMBO-5-10: what follows the live execution stage, from the
/// deterministic verdict→transition map (orchestrator semantics rendered,
/// never re-decided): code → review; review → test gate on go, fix on
/// hold (naming the upcoming fix attempt and the real remaining fix
/// budget — the frozen contract's `budgets.cost_usd` minus recorded fix
/// spend, floored at zero); fix → re-review; test → publication on pass,
/// fix on fail. Pure in its arguments; empty for non-execution stages.
pub(crate) fn next_step_note(active_stage: &str, fix_attempts: u64, fix_spent_usd: f64) -> String {
    match active_stage {
        "code" => "next: review".to_owned(),
        "review" => {
            let remaining = (crate::stage::fix_cost_budget() - fix_spent_usd).max(0.0);
            format!(
                "next: on go → test gate; on hold → fix (attempt {}, {} remaining)",
                fix_attempts + 1,
                present::format_usd(remaining)
            )
        }
        "fix" => "next: re-review".to_owned(),
        "test" => "next: on pass → publication; on fail → fix".to_owned(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(epoch: i64) -> DateTime<Utc> {
        Utc.timestamp_opt(epoch, 0).unwrap()
    }

    /// Fixture base instant and a summary builder for progress scenarios.
    const BASE: i64 = 1_767_000_000;

    fn summary(
        workflow_type: &str,
        queue: Queue,
        sub_status: SubStatus,
        last_activity: i64,
    ) -> RunSummary {
        RunSummary {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: workflow_type.to_owned(),
            ticket_path: "docs/tickets/phase-5/MAMBO-5-04.md".to_owned(),
            risk_tier: "T2".to_owned(),
            queue,
            sub_status,
            first_activity_at: at(BASE),
            last_activity_at: at(last_activity),
            evidence_record_count: 2,
        }
    }

    fn fact(name: &str, verdict: &str, attempts: u64, ended: i64) -> StageFact {
        StageFact {
            name: name.to_owned(),
            verdict: verdict.to_owned(),
            attempts,
            started_at: at(ended - 60),
            ended_at: at(ended),
        }
    }

    fn op(
        stage: &str,
        attempt: i64,
        verdict: Option<&str>,
        dispatched: i64,
        completed: Option<i64>,
    ) -> StageOperation {
        StageOperation {
            stage_name: stage.to_owned(),
            attempt,
            completed: completed.is_some(),
            stage_verdict: verdict.map(str::to_owned),
            dispatched_at: at(dispatched),
            completed_at: completed.map(at),
        }
    }

    fn seg<'a>(view: &'a ProgressView, name: &str) -> &'a SegmentView {
        view.segments
            .iter()
            .find(|segment| segment.name == name)
            .expect("segment present")
    }

    #[test]
    fn budgets_come_from_the_frozen_contracts() {
        assert_eq!(attempt_budget("critique"), Some(5));
        assert_eq!(attempt_budget("happy-gate"), Some(3));
        assert_eq!(attempt_budget("review"), Some(3));
        assert_eq!(attempt_budget("test"), Some(3));
        assert_eq!(attempt_budget("code"), None);
        assert_eq!(attempt_budget("architect"), None);
    }

    #[test]
    fn unknown_workflows_have_no_strip() {
        for workflow in ["unknown", "feature"] {
            let summary = summary(workflow, Queue::InFlight, SubStatus::Planning, BASE);
            assert!(run_progress(&summary, &[], &[], None, at(BASE + 60)).is_none());
        }
    }

    /// A program chain mid-PRD mirrors the live shape: pm reported,
    /// critique held once then passed after a revise, prd-lint running.
    /// The strip renders the PRD phase pipeline with the frontier pulsing.
    #[test]
    fn program_prd_phase_renders_the_prd_pipeline() {
        let summary = summary("program", Queue::InFlight, SubStatus::Planning, BASE + 900);
        let facts = [
            fact("intake-classify", "report", 1, BASE + 60),
            fact("context-snapshot", "report", 1, BASE + 120),
            fact("pm", "report", 1, BASE + 300),
            fact("critique", "go", 2, BASE + 700),
            fact("revise", "report", 1, BASE + 600),
        ];
        let view =
            run_progress(&summary, &facts, &[], None, at(BASE + 960)).expect("program strip");
        assert!(!is_decomposition_strip(&view.segments));
        assert_eq!(view.segments.len(), 6);
        assert_eq!(seg(&view, "pm").state, "done");
        assert_eq!(seg(&view, "critique").state, "done");
        let lint = seg(&view, "prd-lint");
        assert_eq!(lint.state, "active");
        assert!(lint.pulse, "the frontier segment pulses");
    }

    /// After Gate P the chain's newest envelope records decomposition
    /// stages: architect/tickets facts select the decomposition pipeline.
    #[test]
    fn program_decomposition_phase_renders_the_decomposition_pipeline() {
        let summary = summary("program", Queue::InFlight, SubStatus::Planning, BASE + 600);
        let facts = [
            fact("architect", "report", 1, BASE + 300),
            fact("critique", "hold", 1, BASE + 600),
        ];
        let view =
            run_progress(&summary, &facts, &[], None, at(BASE + 900)).expect("program strip");
        assert!(is_decomposition_strip(&view.segments));
        assert_eq!(view.segments.len(), 4);
        assert_eq!(seg(&view, "architect").state, "done");
        assert_eq!(seg(&view, "critique").state, "held");
    }

    /// A just-ratified program has an empty decomposition envelope: no
    /// facts yet, sub-status Ratified. Phase detection must land on
    /// decomposition, not restart the PRD strip.
    #[test]
    fn ratified_program_with_no_facts_is_in_the_decomposition_phase() {
        let summary = summary("program", Queue::InFlight, SubStatus::Ratified, BASE);
        assert_eq!(program_phase(&summary, &[]), ProgramPhase::Decomposition);
        let view = run_progress(&summary, &[], &[], None, at(BASE + 60)).expect("program strip");
        assert!(is_decomposition_strip(&view.segments));
        assert!(view.segments.iter().all(|s| s.state == "pending"));
    }

    /// Before any evidence lands the chain is in the PRD phase.
    #[test]
    fn fresh_program_with_no_facts_is_in_the_prd_phase() {
        let summary = summary("program", Queue::InFlight, SubStatus::Planning, BASE);
        assert_eq!(program_phase(&summary, &[]), ProgramPhase::Prd);
    }

    /// Gate P parks on `mambo approve prd`; Gate D on `mambo approve dag`
    /// followed by the dispatch verb — never `mambo execute`.
    #[test]
    fn program_ratification_banners_name_the_gate_verbs() {
        let summary = summary(
            "program",
            Queue::AwaitingRatification,
            SubStatus::AwaitingPrdRatification,
            BASE,
        );
        let prd_facts = [fact("prd-lint", "pass", 1, BASE)];
        let prd_progress = run_progress(&summary, &prd_facts, &[], None, at(BASE + 60));
        let banner = action_banner(&summary, prd_progress.as_ref());
        assert!(banner.command.starts_with("mambo approve prd "));
        assert!(!banner.command.contains("mambo execute"));

        let dag_facts = [fact("tickets", "report", 1, BASE)];
        let dag_progress = run_progress(&summary, &dag_facts, &[], None, at(BASE + 60));
        let banner = action_banner(&summary, dag_progress.as_ref());
        assert!(banner.command.starts_with("mambo approve dag "));
        assert!(banner.command.contains("mambo program dispatch"));
    }

    /// Fixture 1 (§3): a planning run mid-critique with one hold — the
    /// critique segment is amber, pulsing, counts its hold and shows the
    /// attempt counter against the contract budget of 5.
    #[test]
    fn planning_run_mid_critique_with_one_hold() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Planning, BASE + 600);
        let facts = [
            fact("architect", "report", 1, BASE + 300),
            fact("critique", "hold", 1, BASE + 600),
        ];
        let view = run_progress(&summary, &facts, &[], None, at(BASE + 900)).expect("plan strip");
        assert_eq!(view.segments.len(), 6);
        assert_eq!(seg(&view, "architect").state, "done");
        let critique = seg(&view, "critique");
        assert_eq!(critique.state, "held");
        assert!(critique.pulse, "the frontier segment pulses");
        assert_eq!(critique.label, "1/5 · 1 hold");
        assert!(critique.title.contains("attempt 1 of 5"));
        assert!(critique.title.contains("1 hold"));
        for pending in ["pm", "tickets", "happy-gate", "product"] {
            assert_eq!(seg(&view, pending).state, "pending");
        }
        assert_eq!(view.stage_note, "in critique for 5m");
        assert!(!view.quiet);
        assert!(!view.stalled);
    }

    /// Fixture 2 (§3): a converged plan — every touched segment is done,
    /// nothing pulses, no liveness badges (the run is out of flight).
    #[test]
    fn converged_plan_is_calm() {
        let summary = summary(
            "plan",
            Queue::AwaitingRatification,
            SubStatus::Converged,
            BASE + 900,
        );
        let facts = [
            fact("architect", "report", 1, BASE + 100),
            fact("critique", "go", 2, BASE + 200),
            fact("pm", "report", 1, BASE + 300),
            fact("tickets", "report", 1, BASE + 400),
            fact("happy-gate", "go", 1, BASE + 500),
            fact("product", "report", 1, BASE + 600),
        ];
        let view = run_progress(&summary, &facts, &[], None, at(BASE + 7200)).expect("plan strip");
        assert!(view.segments.iter().all(|segment| segment.state == "done"));
        assert!(view.segments.iter().all(|segment| !segment.pulse));
        assert_eq!(view.stage_note, "");
        assert!(!view.quiet, "liveness badges apply to in-flight runs only");
        assert!(!view.stalled);
        assert!(!view.show_bar);
    }

    /// Fixture 3 (§3): an execution run mid-review on attempt 2 of 3 — the
    /// open operation row marks review active (pulsing) with the counter
    /// against the contract budget, started at the row's dispatch time.
    #[test]
    fn execution_run_mid_review_attempt_two_of_three() {
        let summary = summary(
            "execute",
            Queue::InFlight,
            SubStatus::DispatchedAwaitingEvidence,
            BASE + 300,
        );
        let facts = [fact("code", "report", 1, BASE + 300)];
        let ops = [
            op("code", 1, Some("report"), BASE, Some(BASE + 300)),
            op("review", 1, Some("hold"), BASE + 310, Some(BASE + 500)),
            op("fix", 1, Some("report"), BASE + 510, Some(BASE + 700)),
            op("review", 2, None, BASE + 710, None),
        ];
        let view = run_progress(&summary, &facts, &ops, None, at(BASE + 1010)).expect("exec strip");
        assert_eq!(seg(&view, "code").state, "done");
        let review = seg(&view, "review");
        assert!(review.state == "held" || review.state == "active");
        assert!(review.pulse, "the running segment pulses");
        assert!(review.label.contains("2/3"), "label: {}", review.label);
        assert_eq!(seg(&view, "fix").state, "done");
        assert_eq!(seg(&view, "test").state, "pending");
        // Duration counts from the open row's dispatch, not from evidence.
        assert_eq!(view.stage_note, "in review for 5m");
        assert!(view.show_bar);
        assert!(view.elapsed_text.starts_with("elapsed 5m of 75m"));
        // The open dispatch is the newest durable signal: not quiet.
        assert!(!view.quiet);
    }

    /// Fixture 4 (§3): an escalated run marks the named gate's segment.
    #[test]
    fn escalated_run_marks_the_gate_segment() {
        let summary = summary(
            "execute",
            Queue::Escalated,
            SubStatus::EscalationGate("review".to_owned()),
            BASE + 900,
        );
        let facts = [
            fact("code", "report", 1, BASE + 300),
            fact("review", "hold", 1, BASE + 500),
            fact("review", "hold", 2, BASE + 700),
            fact("review", "hold", 3, BASE + 900),
        ];
        let view = run_progress(&summary, &facts, &[], None, at(BASE + 1200)).expect("exec strip");
        let review = seg(&view, "review");
        assert_eq!(review.state, "escalated");
        assert!(!review.pulse, "escalated runs do not pulse");
        assert!(review.label.contains("3 holds"), "label: {}", review.label);
        assert_eq!(view.stage_note, "", "no in-stage claim once escalated");
        assert!(!view.quiet);
        assert!(!view.stalled);
        assert!(!view.resumed, "no open operation row: not resumed");
    }

    /// An escalated run with an OPEN operation row was resumed by an
    /// accepted disposition: the open stage reads as live running work
    /// (active + pulse + note + bar), never as a dead escalation.
    #[test]
    fn escalated_run_with_open_operation_reads_as_resumed() {
        let summary = summary(
            "execute",
            Queue::Escalated,
            SubStatus::EscalationGate("review".to_owned()),
            BASE + 900,
        );
        let facts = [
            fact("code", "report", 1, BASE + 300),
            fact("review", "hold", 3, BASE + 900),
        ];
        let ops = [op("fix", 3, None, BASE + 1000, None)];
        let view = run_progress(&summary, &facts, &ops, None, at(BASE + 1120)).expect("exec strip");
        assert!(view.resumed);
        let fix = seg(&view, "fix");
        assert_eq!(fix.state, "active", "the open stage is live, not escalated");
        assert!(fix.pulse, "a resumed stage pulses");
        assert_eq!(
            seg(&view, "review").state,
            "held",
            "the gate marker yields to the running stage"
        );
        assert_eq!(view.stage_note, "resumed — in fix for 2m");
        assert!(view.show_bar, "elapsed bar renders for resumed work");
        assert!(!view.quiet);
        // Liveness applies: a silent resumed run goes quiet like an
        // in-flight one.
        let silent =
            run_progress(&summary, &facts, &ops, None, at(BASE + 1000 + 700)).expect("strip");
        assert!(silent.quiet);
    }

    /// Fixture 5 (§3): more than ten minutes of silence — quiet, not
    /// stalled.
    #[test]
    fn quiet_badge_past_ten_minutes_of_silence() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Planning, BASE);
        let facts = [fact("architect", "report", 1, BASE)];
        let view = run_progress(&summary, &facts, &[], None, at(BASE + 661)).expect("plan strip");
        assert!(view.quiet);
        assert!(!view.stalled);
        let fresh = run_progress(&summary, &facts, &[], None, at(BASE + 599)).expect("plan strip");
        assert!(!fresh.quiet);
    }

    /// Fixture 6 (§3): silence past the 75-minute stage timeout — stalled.
    #[test]
    fn stalled_badge_past_seventy_five_minutes() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Planning, BASE);
        let facts = [fact("architect", "report", 1, BASE)];
        let view = run_progress(&summary, &facts, &[], None, at(BASE + 4561)).expect("plan strip");
        assert!(view.stalled);
        assert!(view.quiet);
        let not_yet =
            run_progress(&summary, &facts, &[], None, at(BASE + 4499)).expect("plan strip");
        assert!(!not_yet.stalled);
    }

    /// A fresh transcript chunk is a durable liveness signal: agents
    /// streaming output suppress the quiet/stalled inference outright,
    /// and the view says so positively (`streaming` + relative age).
    #[test]
    fn fresh_transcript_pulse_suppresses_silence_claims() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Planning, BASE);
        let facts = [fact("architect", "report", 1, BASE)];
        let now = at(BASE + 4561);
        let pulse = Some(at(BASE + 4558));
        let view = run_progress(&summary, &facts, &[], pulse, now).expect("plan strip");
        assert!(!view.stalled, "streaming output is never a stall");
        assert!(!view.quiet);
        assert!(view.streaming);
        assert_eq!(view.streaming_age, "3s ago");
        assert!(view.signature.contains("|streaming|"));
        // A pulse older than the quiet threshold proves nothing extra:
        // the silence claims stand on the newest signal of any kind.
        let stale_pulse = Some(at(BASE + 50));
        let stale = run_progress(&summary, &facts, &[], stale_pulse, now).expect("plan strip");
        assert!(stale.stalled);
        assert!(!stale.streaming);
        assert!(stale.streaming_age.is_empty());
    }

    /// Refinement: a dispatched execution with zero evidence and no
    /// durable operation rows claims no active stage — the note says so
    /// honestly and counts from the newest durable timestamp.
    #[test]
    fn dispatched_without_evidence_or_operations_is_honest() {
        let summary = summary(
            "execute",
            Queue::InFlight,
            SubStatus::DispatchedAwaitingEvidence,
            BASE,
        );
        let view = run_progress(&summary, &[], &[], None, at(BASE + 2700)).expect("exec strip");
        assert!(
            view.segments
                .iter()
                .all(|segment| segment.state == "pending")
        );
        assert_eq!(
            view.stage_note,
            "stage dispatched, awaiting first evidence — 45m"
        );
        assert!(view.quiet, "45 minutes of silence is quiet");
        assert!(!view.stalled);
    }

    /// Refinement: the same dispatched run with a durable operation row is
    /// marked active from the row's start time even with zero evidence,
    /// and the dispatch counts as the latest signal (not quiet).
    #[test]
    fn dispatched_with_open_operation_row_shows_the_running_stage() {
        let summary = summary(
            "execute",
            Queue::InFlight,
            SubStatus::DispatchedAwaitingEvidence,
            BASE,
        );
        let ops = [op("code", 1, None, BASE + 60, None)];
        let view = run_progress(&summary, &[], &ops, None, at(BASE + 2760)).expect("exec strip");
        let code = seg(&view, "code");
        assert_eq!(code.state, "active");
        assert!(code.pulse);
        assert_eq!(view.stage_note, "in code for 45m");
        assert!(
            view.quiet,
            "45m since the dispatch marker with nothing after it is quiet"
        );
        assert!(!view.stalled);
        assert!(view.show_bar);
        assert_eq!(view.elapsed_pct, 60, "45m of the 75m ceiling");
    }

    /// The fingerprint signature changes on material transitions and is
    /// stable across pure clock advancement.
    #[test]
    fn signature_tracks_material_change_only() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Planning, BASE + 600);
        let facts = [fact("architect", "report", 1, BASE + 300)];
        let first = run_progress(&summary, &facts, &[], None, at(BASE + 700)).expect("strip");
        let later = run_progress(&summary, &facts, &[], None, at(BASE + 760)).expect("strip");
        assert_eq!(first.signature, later.signature, "clock-only advance");
        let with_hold = [
            fact("architect", "report", 1, BASE + 300),
            fact("critique", "hold", 1, BASE + 650),
        ];
        let changed = run_progress(&summary, &with_hold, &[], None, at(BASE + 760)).expect("strip");
        assert_ne!(first.signature, changed.signature);
        // Crossing into quiet is a material change too (the badge appears).
        let quiet = run_progress(&summary, &facts, &[], None, at(BASE + 1300)).expect("strip");
        assert_ne!(first.signature, quiet.signature);
    }

    // -- 2026-12-06 amendment (gap #94): action banners (AC7). --

    const REQUEST_ID: &str = "01900000-0000-7000-8000-000000000001";

    /// AC2 fixture 1 — a planning run mid-critique is working, naming the
    /// pulsing stage; no command is owed.
    #[test]
    fn banner_in_flight_planning_names_the_active_stage() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Planning, BASE + 600);
        let facts = [
            fact("architect", "report", 1, BASE + 300),
            fact("critique", "hold", 1, BASE + 600),
        ];
        let view = run_progress(&summary, &facts, &[], None, at(BASE + 900)).expect("plan strip");
        let banner = action_banner(&summary, Some(&view));
        assert_eq!(banner.family, "working");
        assert_eq!(
            banner.text,
            "system working — in critique (plan plane); no action needed"
        );
        assert!(banner.command.is_empty());
        // Without a strip (no known pipeline) the phase names the work.
        let bare = action_banner(&summary, None);
        assert_eq!(bare.family, "working");
        assert_eq!(bare.text, "system working — planning; no action needed");
    }

    /// AC2 fixture 2 — a converged plan waits on the operator with the
    /// concrete ratify-and-dispatch command carrying the real request id.
    #[test]
    fn banner_awaiting_ratification_carries_the_execute_command() {
        let summary = summary(
            "plan",
            Queue::AwaitingRatification,
            SubStatus::Converged,
            BASE + 900,
        );
        let banner = action_banner(&summary, None);
        assert_eq!(banner.family, "waiting");
        assert_eq!(
            banner.text,
            "waiting on operator — plan converged; ratify and dispatch:"
        );
        assert_eq!(banner.command, format!("mambo execute {REQUEST_ID}"));
    }

    /// AC2 fixture 3 — an execution run mid-review is working, naming the
    /// open stage from the durable operation row.
    #[test]
    fn banner_execution_mid_review_is_working() {
        let summary = summary(
            "execute",
            Queue::InFlight,
            SubStatus::DispatchedAwaitingEvidence,
            BASE + 300,
        );
        let ops = [
            op("code", 1, Some("report"), BASE, Some(BASE + 300)),
            op("review", 2, None, BASE + 710, None),
        ];
        let view = run_progress(&summary, &[], &ops, None, at(BASE + 1010)).expect("exec strip");
        let banner = action_banner(&summary, Some(&view));
        assert_eq!(banner.family, "working");
        assert_eq!(
            banner.text,
            "system working — in review (execution plane); no action needed"
        );
        assert!(banner.command.is_empty());
    }

    /// AC2 fixture 4 — an escalated run waits on the operator with the
    /// gate named and the concrete resolve command carrying the real
    /// request id.
    #[test]
    fn banner_escalated_names_gate_and_carries_the_resolve_command() {
        let summary = summary(
            "execute",
            Queue::Escalated,
            SubStatus::EscalationGate("review".to_owned()),
            BASE + 900,
        );
        let banner = action_banner(&summary, None);
        assert_eq!(banner.family, "waiting");
        assert_eq!(
            banner.text,
            "waiting on operator — escalated at gate review; review defects and resolve:"
        );
        assert_eq!(
            banner.command,
            format!("mambo escalation resolve {REQUEST_ID} --decision accept|reject ...")
        );
    }

    /// Terminal runs end with the recorded outcome word.
    #[test]
    fn banner_terminal_states_the_recorded_outcome() {
        for sub_status in [
            SubStatus::Completed,
            SubStatus::Rejected,
            SubStatus::Abandoned,
        ] {
            let label = sub_status.label().to_owned();
            let summary = summary("plan", Queue::Terminal, sub_status, BASE + 900);
            let banner = action_banner(&summary, None);
            assert_eq!(banner.family, "ended");
            assert_eq!(banner.text, format!("ended — {label}"));
            assert!(banner.command.is_empty());
        }
    }

    /// An escalated run RESUMED by an accepted disposition reads as
    /// working — the operator already resolved it; repeating the resolve
    /// command would be wrong guidance.
    #[test]
    fn banner_resumed_escalation_reads_as_working() {
        let summary = summary(
            "execute",
            Queue::Escalated,
            SubStatus::EscalationGate("review".to_owned()),
            BASE + 900,
        );
        let facts = [fact("review", "hold", 3, BASE + 900)];
        let ops = [op("fix", 3, None, BASE + 1000, None)];
        let view = run_progress(&summary, &facts, &ops, None, at(BASE + 1120)).expect("exec strip");
        assert!(view.resumed);
        let banner = action_banner(&summary, Some(&view));
        assert_eq!(banner.family, "working");
        assert_eq!(
            banner.text,
            "system working — resumed, in fix (execution plane); no action needed"
        );
        assert!(banner.command.is_empty());
    }

    // -- MAMBO-5-10: chip links and next-step guidance. --

    /// Stages with durable operation rows link to their latest attempt's
    /// per-stage view; facts-only and pending stages render unlinked.
    #[test]
    fn segments_link_only_stages_with_operation_rows() {
        let summary = summary(
            "execute",
            Queue::InFlight,
            SubStatus::DispatchedAwaitingEvidence,
            BASE + 300,
        );
        let facts = [fact("code", "report", 1, BASE + 300)];
        let ops = [
            op("code", 1, Some("report"), BASE, Some(BASE + 300)),
            op("review", 1, Some("hold"), BASE + 310, Some(BASE + 500)),
            op("review", 2, None, BASE + 710, None),
        ];
        let view = run_progress(&summary, &facts, &ops, None, at(BASE + 1010)).expect("exec strip");
        let review_link = seg(&view, "review").link.as_ref().expect("review links");
        assert_eq!(review_link.request_id, REQUEST_ID);
        assert_eq!(review_link.attempt, 2, "the latest recorded attempt");
        assert_eq!(seg(&view, "code").link.as_ref().expect("code").attempt, 1);
        assert!(
            seg(&view, "fix").link.is_none(),
            "pending stages render unlinked"
        );
        // Facts-only stages (no durable operation row) stay unlinked:
        // there is no addressable attempt to drill into.
        let facts_only = run_progress(&summary, &facts, &[], None, at(BASE + 1010)).expect("strip");
        assert!(facts_only.segments.iter().all(|s| s.link.is_none()));
    }

    /// AC5 fixture 1 — a running review names both next transitions with
    /// the real remaining fix budget (the frozen contract's $40.00 minus
    /// recorded fix spend) and the upcoming fix attempt number.
    #[test]
    fn next_step_for_a_running_review_names_both_transitions() {
        assert_eq!(
            next_step_note("review", 0, 0.0),
            "next: on go → test gate; on hold → fix (attempt 1, $40.00 remaining)"
        );
        assert_eq!(
            next_step_note("review", 1, 12.5),
            "next: on go → test gate; on hold → fix (attempt 2, $27.50 remaining)"
        );
        // Overspend floors at zero — never a negative claim.
        assert_eq!(
            next_step_note("review", 3, 45.0),
            "next: on go → test gate; on hold → fix (attempt 4, $0.00 remaining)"
        );
    }

    /// AC5 fixture 2 — a running fix names re-review; the other
    /// execution stages name their own successors; non-execution stages
    /// stay quiet.
    #[test]
    fn next_step_for_the_other_stages() {
        assert_eq!(next_step_note("fix", 1, 5.0), "next: re-review");
        assert_eq!(next_step_note("code", 0, 0.0), "next: review");
        assert_eq!(
            next_step_note("test", 0, 0.0),
            "next: on pass → publication; on fail → fix"
        );
        assert_eq!(next_step_note("architect", 0, 0.0), "");
        assert_eq!(next_step_note("", 0, 0.0), "");
    }

    /// In-flight sub-statuses parked on an operator verb are honest:
    /// waiting on operator, never "working".
    #[test]
    fn banner_parked_sub_statuses_wait_on_the_operator() {
        let parked = summary(
            "plan",
            Queue::InFlight,
            SubStatus::PublicationParked,
            BASE + 900,
        );
        let banner = action_banner(&parked, None);
        assert_eq!(banner.family, "waiting");
        assert!(banner.text.contains("parked on publication"));
        let gated = summary(
            "plan",
            Queue::InFlight,
            SubStatus::GateParked("gate-parked:merge-window".to_owned()),
            BASE + 900,
        );
        let banner = action_banner(&gated, None);
        assert_eq!(banner.family, "waiting");
        assert_eq!(
            banner.text,
            "waiting on operator — parked at gate merge-window awaiting release"
        );
    }

    /// MAMBO-6-02 (AC2): the banner mapping, enumerated over EVERY
    /// queue/sub-status combination the classifier can emit — exactly one
    /// of the three families per combination, and every owed command
    /// carries the literal request id.
    ///
    /// The reachable set, from `crates/runs` (`classify_envelope`,
    /// `summarize_run`, `refine_parked`):
    /// - `in-flight`: `planning`, `dispatched-awaiting-evidence`,
    ///   `ratified`, `execution-dispatched`, `resolution-accepted`, and
    ///   the SALSA-3-24 refinements `publication-parked` /
    ///   `gate-parked:<gate>`.
    /// - `awaiting-ratification`: `converged`,
    ///   `awaiting-prd-ratification`.
    /// - `escalated`: `<gate>` (`EscalationGate`), `unknown` (a v0
    ///   escalation without a gate), `unreadable`, and the MAMBO-5-07
    ///   refinement `execution-killed`.
    /// - `terminal`: `abandoned`, `rejected`, `completed`.
    ///
    /// Unreachable combinations (documented, not enumerated): every other
    /// queue × sub-status pairing — e.g. `terminal/planning`,
    /// `awaiting-ratification/<gate>`, `in-flight/converged`,
    /// `escalated/completed` — is never produced: the classifier assigns
    /// queue and sub-status together in one match, and the refinements
    /// only ever emit the pairs listed above. The mapping is nonetheless
    /// total over `Queue` (every match arm returns exactly one banner),
    /// so even an impossible pair could never render zero or two banners.
    #[test]
    fn banner_mapping_covers_every_reachable_queue_sub_status_combination() {
        let cases: Vec<(Queue, SubStatus, &str)> = vec![
            (Queue::InFlight, SubStatus::Planning, "working"),
            (
                Queue::InFlight,
                SubStatus::DispatchedAwaitingEvidence,
                "working",
            ),
            (Queue::InFlight, SubStatus::Ratified, "working"),
            (Queue::InFlight, SubStatus::ExecutionDispatched, "working"),
            (Queue::InFlight, SubStatus::ResolutionAccepted, "working"),
            (Queue::InFlight, SubStatus::PublicationParked, "waiting"),
            (
                Queue::InFlight,
                SubStatus::GateParked("gate-parked:merge-window".to_owned()),
                "waiting",
            ),
            (Queue::AwaitingRatification, SubStatus::Converged, "waiting"),
            (
                Queue::AwaitingRatification,
                SubStatus::AwaitingPrdRatification,
                "waiting",
            ),
            (
                Queue::Escalated,
                SubStatus::EscalationGate("review".to_owned()),
                "waiting",
            ),
            (Queue::Escalated, SubStatus::Unknown, "waiting"),
            (Queue::Escalated, SubStatus::Unreadable, "waiting"),
            (Queue::Escalated, SubStatus::ExecutionKilled, "waiting"),
            (Queue::Terminal, SubStatus::Abandoned, "ended"),
            (Queue::Terminal, SubStatus::Rejected, "ended"),
            (Queue::Terminal, SubStatus::Completed, "ended"),
        ];
        for (queue, sub_status, family) in cases {
            let label = sub_status.label().to_owned();
            let run = summary("plan", queue, sub_status, BASE + 900);
            let banner = action_banner(&run, None);
            assert_eq!(
                banner.family,
                family,
                "family for {}/{label}",
                queue.as_str()
            );
            assert!(
                ["working", "waiting", "ended"].contains(&banner.family),
                "exactly one of the three families for {}/{label}",
                queue.as_str()
            );
            assert!(
                !banner.text.is_empty(),
                "a banner sentence for {}/{label}",
                queue.as_str()
            );
            // Working and ended banners never owe a command; every owed
            // command embeds the literal request id, never a placeholder.
            if banner.family == "working" || banner.family == "ended" {
                assert!(banner.command.is_empty(), "{}/{label}", queue.as_str());
            }
            if !banner.command.is_empty() {
                assert!(
                    banner.command.contains(REQUEST_ID),
                    "literal request id in the command for {}/{label}: {}",
                    queue.as_str(),
                    banner.command
                );
            }
        }
        // The owed-command set: ratification (both spellings) and the
        // resolvable escalations carry a concrete command.
        for (queue, sub_status) in [
            (Queue::AwaitingRatification, SubStatus::Converged),
            (
                Queue::AwaitingRatification,
                SubStatus::AwaitingPrdRatification,
            ),
            (
                Queue::Escalated,
                SubStatus::EscalationGate("review".to_owned()),
            ),
            (Queue::Escalated, SubStatus::Unknown),
            (Queue::Escalated, SubStatus::Unreadable),
        ] {
            let run = summary("plan", queue, sub_status, BASE + 900);
            assert!(
                !action_banner(&run, None).command.is_empty(),
                "an owed command for {}",
                queue.as_str()
            );
        }
    }

    /// MAMBO-6-02 honest edge case: a killed execution does not repeat
    /// the resolve verb (the plan's latest record is not an escalation) —
    /// the specific line states the fact and owes no command.
    #[test]
    fn banner_execution_killed_states_the_fact_without_a_command() {
        let run = summary(
            "plan",
            Queue::Escalated,
            SubStatus::ExecutionKilled,
            BASE + 900,
        );
        let banner = action_banner(&run, None);
        assert_eq!(banner.family, "waiting");
        assert_eq!(
            banner.text,
            "waiting on operator — the dispatched execution was killed; the plan \
             cannot progress until a fresh execution is dispatched"
        );
        assert!(banner.command.is_empty());
    }

    /// MAMBO-5-12 (AC1): the plan plane spans every planning stage the
    /// pipeline recorded — the canonical six in frozen order, with
    /// intake-classify / prd-lint / revise chips inserted from envelope
    /// facts when (and only when) those stages actually ran.
    #[test]
    fn plan_plane_spans_every_recorded_planning_stage() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Ratified, BASE + 300);
        let facts = vec![
            fact("intake-classify", "pass", 1, BASE + 10),
            fact("architect", "pass", 1, BASE + 60),
            fact("critique", "hold", 1, BASE + 90),
            fact("revise", "pass", 2, BASE + 120),
            fact("critique", "go", 2, BASE + 150),
        ];
        let canonical = run_progress(&summary, &facts, &[], None, at(BASE + 300))
            .expect("plan strip")
            .segments;
        let plane = plan_plane_segments(&canonical, &facts);
        let names: Vec<&str> = plane.iter().map(|segment| segment.name).collect();
        assert_eq!(
            names,
            [
                "intake-classify",
                "architect",
                "critique",
                "revise",
                "pm",
                "tickets",
                "happy-gate",
                "product"
            ],
            "recorded extras slot into frozen order; prd-lint never ran, so no chip"
        );
        let revise = plane
            .iter()
            .find(|segment| segment.name == "revise")
            .expect("revise chip");
        assert_eq!(revise.state, "done");
        assert_eq!(revise.label, "attempt 2");
        assert!(revise.link.is_none(), "extra chips never fabricate links");
        let intake = plane
            .iter()
            .find(|segment| segment.name == "intake-classify")
            .expect("intake chip");
        assert_eq!(intake.state, "done");
        assert!(intake.label.is_empty());
    }

    /// MAMBO-5-12 (AC1): with no extra facts the plan plane IS the
    /// canonical strip — a plan-only page's segments are unchanged.
    #[test]
    fn plan_plane_without_extras_is_the_canonical_strip() {
        let summary = summary("plan", Queue::InFlight, SubStatus::Planning, BASE + 60);
        let facts = vec![fact("architect", "pass", 1, BASE + 60)];
        let canonical = run_progress(&summary, &facts, &[], None, at(BASE + 120))
            .expect("plan strip")
            .segments;
        let plane = plan_plane_segments(&canonical, &facts);
        let canonical_names: Vec<&str> = canonical.iter().map(|segment| segment.name).collect();
        let plane_names: Vec<&str> = plane.iter().map(|segment| segment.name).collect();
        assert_eq!(plane_names, canonical_names);
        // A held extra renders held.
        let facts = vec![
            fact("architect", "pass", 1, BASE + 60),
            fact("prd-lint", "hold", 1, BASE + 30),
        ];
        let plane = plan_plane_segments(&canonical, &facts);
        let lint = plane
            .iter()
            .find(|segment| segment.name == "prd-lint")
            .expect("prd-lint chip");
        assert_eq!(lint.state, "held");
    }
}
