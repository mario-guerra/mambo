//! MAMBO-8-01 factory-floor shaping — presentation only.
//!
//! Everything here is a pure function of facts the read models already
//! hand the templates: no clock, no I/O, no database (the `source_guard`
//! tripwires scan this file too). The signed-off mockup
//! `docs/design/mambo-8-01-mockup.html` is the binding ground truth;
//! this module translates the existing view models into exactly the
//! vocabulary that mockup renders.
//!
//! Semantic locks (§2.2.4): the only class names this module can emit on
//! emerald surfaces are verified states (`pass`, `verified`, `merged`)
//! plus the dimmed `done` (completed work — operator palette decision
//! 2026-12: green means done, amber means working, vermilion means
//! stopped; full-strength emerald stays reserved for verified claims),
//! and on vermilion surfaces refusals (`hold`, `rejected`, `escalated`,
//! `refused`, `unreadable`). `tests/fidelity.rs` lints that invariant
//! against the stylesheet, the templates and this file's mapping tables.

use crate::present;
use crate::progress::SegmentView;

// ---------------------------------------------------------------------------
// Ticket identity.
// ---------------------------------------------------------------------------

/// The ticket's display identity, derived (never invented) from the
/// recorded `ticket_path`: the id as filed and a humanized title from the
/// remainder of the file stem. The read model stores no ticket title, so
/// the stem IS the title — the nearest truthful equivalent of the
/// mockup's headline (recorded as a data gap in the stage report).
pub(crate) struct TicketName {
    pub(crate) id: String,
    pub(crate) title: String,
}

/// Splits `docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md`
/// into `MAMBO-8-01` and `factory floor dashboard`. A stem that does not
/// carry a `<PROJECT>-<n>-<nn>` prefix keeps the whole stem as the id and
/// renders no title.
pub(crate) fn ticket_name(path: &str) -> TicketName {
    let stem = present::ticket_stem(path);
    let parts: Vec<&str> = stem.split('-').collect();
    // `MAMBO`, `8`, `01`, …rest — the id is the first three fields when
    // the middle two are numeric.
    if parts.len() > 3
        && !parts[0].is_empty()
        && parts[1].chars().all(|c| c.is_ascii_digit())
        && !parts[1].is_empty()
        && parts[2].chars().all(|c| c.is_ascii_digit())
        && !parts[2].is_empty()
    {
        return TicketName {
            id: format!("{}-{}-{}", parts[0], parts[1], parts[2]),
            title: parts[3..].join(" "),
        };
    }
    TicketName {
        id: stem,
        title: String::new(),
    }
}

// ---------------------------------------------------------------------------
// Row state — the five index states the mockup renders (§2.3, AC2).
// ---------------------------------------------------------------------------

/// One index row's state vocabulary: the `data-state` the filters key
/// off, the pill the row shows, and whether the MERGED stamp applies.
pub(crate) struct RowState {
    /// `inflight` | `yourmove` | `merged` | `terminal`.
    pub(crate) key: &'static str,
    /// Pill modifier class — allowlisted semantic colors only.
    pub(crate) pill_class: &'static str,
    /// The mockup's state word, capitalized exactly as signed off.
    pub(crate) label: &'static str,
    /// Whether the pill carries a dot, and whether that dot pulses — the
    /// mockup pulses only the working state.
    pub(crate) dot: bool,
    pub(crate) pulse: bool,
    /// The tilted MERGED stamp (the one rotated element in the design).
    pub(crate) merged: bool,
}

/// Derives the row state from the frozen queue/sub-status classification
/// and the run's single action banner. The banner is what already decides
/// "is a human owed something", so `yourmove` is exactly the waiting
/// family — including escalations, which the mockup renders as a
/// your-move row carrying a vermilion `Escalated` pill.
pub(crate) fn row_state(queue: &str, sub_status: &str, banner_family: &str) -> RowState {
    if queue == "terminal" {
        return match sub_status {
            "completed" => RowState {
                key: "merged",
                pill_class: "merged",
                label: "MERGED",
                dot: false,
                pulse: false,
                merged: true,
            },
            _ => RowState {
                key: "terminal",
                pill_class: "rejected",
                label: "Rejected",
                dot: false,
                pulse: false,
                merged: false,
            },
        };
    }
    if banner_family == "waiting" {
        if queue == "escalated" {
            return RowState {
                key: "yourmove",
                pill_class: "escalated",
                label: "Escalated",
                dot: true,
                pulse: false,
                merged: false,
            };
        }
        return RowState {
            key: "yourmove",
            pill_class: "yourmove",
            label: "Ratification",
            dot: true,
            pulse: false,
            merged: false,
        };
    }
    RowState {
        key: "inflight",
        pill_class: "working",
        label: "Working",
        dot: true,
        pulse: true,
        merged: false,
    }
}

/// MAMBO-8-01 D1: one recorded stop — the queue classification of a run
/// (the page's own, or an execution generation it dispatched) that is no
/// longer moving.
pub(crate) struct StatusStop<'a> {
    /// `escalated` | `terminal` — the stopped run's queue.
    pub(crate) queue: &'a str,
    /// The sub-status it stopped at (an escalation gate, `rejected`, …).
    pub(crate) sub_status: &'a str,
    /// 1-based execution generation; `None` when the stop is the page
    /// run's own classification rather than a dispatched generation's.
    pub(crate) generation: Option<usize>,
}

/// MAMBO-8-01 D1: every fact that can disagree about one pipeline's
/// status — the frozen queue classification, the action banner derived
/// from it, the newest generation's recorded stop, and liveness.
pub(crate) struct StatusFacts<'a> {
    pub(crate) queue: &'a str,
    pub(crate) sub_status: &'a str,
    pub(crate) banner_family: &'a str,
    /// The newest stop recorded anywhere in the pipeline, if any.
    pub(crate) stop: Option<StatusStop<'a>>,
    pub(crate) stalled: bool,
    pub(crate) quiet: bool,
    /// Relative age of the last recorded signal (`26h`); empty when the
    /// read model recorded none.
    pub(crate) silent_for: &'a str,
}

/// MAMBO-8-01 D1: the single reconciled status headline. Exactly one
/// badge renders per run, and the one supporting note states whatever
/// the badge had to subordinate — so the page can never tell two
/// stories in the same color.
pub(crate) struct StatusHeadline {
    /// MAMBO-8-01 D9: the reconciled row-state key the index filters,
    /// tabs and counts key off — `inflight` | `yourmove` | `merged` |
    /// `terminal`. The index row and the run header read it from the
    /// same reconciliation, so a row can never tell a different story
    /// than the page it links to.
    pub(crate) key: &'static str,
    pub(crate) pill_class: &'static str,
    pub(crate) label: &'static str,
    /// The continuation after the em dash (`stalled, silent 26h`).
    pub(crate) detail: String,
    pub(crate) dot: bool,
    pub(crate) pulse: bool,
    pub(crate) merged: bool,
    /// The one supporting sentence under the header; empty when the
    /// badge already says everything.
    pub(crate) note: String,
    /// True when the "system working — …; no action needed" banner
    /// would contradict the headline and must not render.
    pub(crate) suppress_working: bool,
    /// True when the headline reports a recorded stop (terminal,
    /// escalated, or a stopped newest generation) rather than liveness.
    pub(crate) stopped: bool,
}

/// Reconciles the status facts into one headline.
///
/// Precedence, operator-ordered: recorded terminal/escalated evidence
/// beats stalled liveness, which beats quiet liveness, which beats the
/// queue's "working". A stop recorded against the newest execution
/// generation outranks an in-flight queue row, because the generation's
/// evidence is the newer fact.
pub(crate) fn reconcile_status(facts: &StatusFacts<'_>) -> StatusHeadline {
    let base = row_state(facts.queue, facts.sub_status, facts.banner_family);
    let silence = silence_clause(facts.stalled, facts.quiet, facts.silent_for);
    let headline = |key,
                    pill_class,
                    label: &'static str,
                    detail: String,
                    dot,
                    pulse,
                    merged,
                    note,
                    stopped| {
        StatusHeadline {
            key,
            pill_class,
            label,
            // MAMBO-8-01 D6/D7: a sub-status that merely echoes the
            // state word says nothing twice ("Rejected — rejected").
            // The badge states it once; the two-part form survives only
            // where the second half carries a fact of its own.
            detail: if detail.eq_ignore_ascii_case(label) {
                String::new()
            } else {
                detail
            },
            dot,
            pulse,
            merged,
            note,
            // Every recorded stop silences the working banner; so does a
            // stall, which contradicts "no action needed" outright.
            suppress_working: stopped || facts.stalled,
            stopped,
        }
    };
    // 1a. Merged is the end of the line: no liveness signal re-opens it.
    if base.merged {
        return headline(
            base.key,
            base.pill_class,
            base.label,
            facts.sub_status.to_owned(),
            false,
            false,
            true,
            String::new(),
            true,
        );
    }
    // 1b. The run's own classification already records a stop. An
    //     escalation the factory resumed is *not* a stop — its banner
    //     is back in the working family — so it falls through.
    if base.key == "terminal" || (facts.queue == "escalated" && base.key == "yourmove") {
        return headline(
            base.key,
            base.pill_class,
            base.label,
            facts.sub_status.to_owned(),
            base.dot,
            false,
            false,
            facts
                .stop
                .as_ref()
                .filter(|stop| stop.generation.is_some())
                .map_or_else(String::new, stop_note),
            true,
        );
    }
    // 1c. The queue still reports the pipeline in flight, but the newest
    //     generation has stopped: the generation's evidence is newer.
    if let Some(stop) = facts.stop.as_ref() {
        // The stopped generation's own classification decides which
        // bucket the pipeline belongs in: an escalation is the
        // operator's move, a completed generation is merged, anything
        // else has ended.
        let (key, pill_class, label) = if stop.queue == "escalated" {
            ("yourmove", "escalated", "Escalated")
        } else if stop.sub_status == "completed" {
            ("merged", "merged", "MERGED")
        } else {
            ("terminal", "rejected", "Rejected")
        };
        let mut note = stop_note(stop);
        if !silence.is_empty() {
            note.push_str(&format!(" Silent since: {silence}."));
        }
        return headline(
            key,
            pill_class,
            label,
            stop.sub_status.to_owned(),
            pill_class != "merged",
            false,
            pill_class == "merged",
            note,
            true,
        );
    }
    // 1d. Ratification is an intentional pause on the operator, not a
    //     stall: liveness never overrides it.
    if base.key == "yourmove" {
        return headline(
            base.key,
            base.pill_class,
            base.label,
            facts.sub_status.to_owned(),
            base.dot,
            false,
            false,
            String::new(),
            false,
        );
    }
    // 2/3. Liveness contradicts the queue's "working": the badge says so.
    if !silence.is_empty() {
        return headline(
            base.key,
            base.pill_class,
            base.label,
            silence,
            base.dot,
            false,
            false,
            format!(
                "The queue still records {}, but no evidence has been written since then. No \
                 operator gate is open — check the newest agent transcript for the last output \
                 before intervening.",
                facts.sub_status
            ),
            false,
        );
    }
    // 4. Nothing disagrees: the queue classification stands.
    headline(
        base.key,
        base.pill_class,
        base.label,
        facts.sub_status.to_owned(),
        base.dot,
        base.pulse,
        false,
        String::new(),
        false,
    )
}

/// `stalled, silent 26h` / `quiet, last signal 9m` — empty when the run
/// is signalling normally. Stalled outranks quiet.
pub(crate) fn silence_clause(stalled: bool, quiet: bool, age: &str) -> String {
    if stalled {
        if age.is_empty() {
            "stalled".to_owned()
        } else {
            format!("stalled, silent {age}")
        }
    } else if quiet {
        if age.is_empty() {
            "quiet".to_owned()
        } else {
            format!("quiet, last signal {age}")
        }
    } else {
        String::new()
    }
}

/// The supporting sentence for a stop the badge had to compress.
fn stop_note(stop: &StatusStop<'_>) -> String {
    let what = if stop.queue == "escalated" {
        format!("escalated at {}", stop.sub_status)
    } else {
        stop.sub_status.to_owned()
    };
    match stop.generation {
        Some(generation) => {
            format!("Execution generation {generation} has stopped: {what}.")
        }
        None => format!("This pipeline has stopped: {what}."),
    }
}

/// `tier-2` → `T2`: the mockup's tier column is the compact form. An
/// unrecognized tier string is rendered verbatim rather than guessed at.
pub(crate) fn tier_label(risk_tier: &str) -> String {
    risk_tier
        .strip_prefix("tier-")
        .map_or_else(|| risk_tier.to_owned(), |rank| format!("T{rank}"))
}

/// One segmented-filter button: a real link (no-JS fallback) that the
/// interaction layer upgrades to in-place filtering.
pub(crate) struct FilterSeg {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) href: String,
    pub(crate) count: usize,
    pub(crate) active: bool,
}

/// The five filter segments with their live counts over the rendered
/// rows, in the mockup's order.
pub(crate) fn filter_segments(
    states: &[&'static str],
    queue_filter: Option<&str>,
    active: &str,
) -> Vec<FilterSeg> {
    const SEGMENTS: [(&str, &str); 5] = [
        ("all", "All"),
        ("inflight", "In flight"),
        ("yourmove", "Your move"),
        ("merged", "Merged"),
        ("terminal", "Terminal"),
    ];
    SEGMENTS
        .into_iter()
        .map(|(key, label)| {
            let count = if key == "all" {
                states.len()
            } else {
                states.iter().filter(|state| **state == key).count()
            };
            let mut href = String::from("/runs?");
            if let Some(queue) = queue_filter {
                href.push_str("queue=");
                href.push_str(queue);
                href.push('&');
            }
            if key == "all" {
                href.push_str("view=all");
            } else {
                href.push_str("view=");
                href.push_str(key);
            }
            FilterSeg {
                key,
                label,
                href,
                count,
                active: key == active,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Mini stage strips (§2.3 index rows).
// ---------------------------------------------------------------------------

/// One dot of an index row's mini stage strip.
pub(crate) struct DotView {
    /// `verified` | `done` | `active` | `refused` | `pending`.
    pub(crate) state: &'static str,
    pub(crate) tip: String,
}

/// Maps the existing progress segments onto the mockup's dot vocabulary.
/// `settled_verified` is set only for a pipeline that reached the merged
/// terminal state: its completed stages are the verified ones. Everything
/// else keeps the quieter neutral `done` — the read model records no
/// per-stage verification signal beyond the verdicts already in the
/// segment titles.
pub(crate) fn dots(segments: &[SegmentView], settled_verified: bool) -> Vec<DotView> {
    segments
        .iter()
        .map(|segment| DotView {
            state: match segment.state {
                "done" => {
                    if settled_verified {
                        "verified"
                    } else {
                        "done"
                    }
                }
                "active" => "active",
                "held" | "escalated" => "refused",
                _ => "pending",
            },
            tip: if segment.title.is_empty() {
                segment.name.to_owned()
            } else {
                segment.title.clone()
            },
        })
        .collect()
}

// ---------------------------------------------------------------------------
// KPI band (§2.3 index).
// ---------------------------------------------------------------------------

/// One KPI card. `class` is an allowlisted semantic modifier or empty;
/// `unmeasured` marks a figure the read model genuinely cannot supply, so
/// the card renders an honest em dash instead of a fabricated number.
pub(crate) struct KpiCard {
    pub(crate) label: &'static str,
    pub(crate) value: String,
    pub(crate) unit: String,
    pub(crate) note: String,
    pub(crate) class: &'static str,
    pub(crate) dot: bool,
    pub(crate) unmeasured: bool,
    /// The mockup's spend meter. `Some(pct)` fills the track; `None`
    /// renders no track at all, and the empty track the unmeasured card
    /// keeps is the honest statement that no ratio exists to draw.
    pub(crate) meter: Option<u8>,
    /// Whether the card carries the mockup's meter track at all.
    pub(crate) track: bool,
}

/// Evidence-chain health, the honest stand-in for the mockup's
/// "chain verified" readout: the read model records envelope
/// *readability* (`unreadable` sub-status), not a chain verification, so
/// the pill states readability and says so.
pub(crate) struct ChainHealth {
    pub(crate) class: &'static str,
    /// The nav pill's text — the mockup's "Chain verified · seq 312"
    /// slot, filled with the claim this factory can actually make.
    pub(crate) label: String,
    /// The KPI card's one-word figure.
    pub(crate) value: &'static str,
    pub(crate) note: String,
}

/// Derives the chain-health readout from the rendered rows.
pub(crate) fn chain_health(unreadable: usize, records: i64, pipelines: usize) -> ChainHealth {
    let records = present::group_i64(records);
    if unreadable == 0 {
        ChainHealth {
            // Neutral on purpose: the read model proves the envelopes
            // are *readable*, and emerald is reserved for a recorded
            // verification. Claiming one with color would be the exact
            // lie §2.2 forbids.
            class: "",
            label: format!("Envelopes readable · {records} records"),
            value: "Readable",
            note: format!(
                "{records} records across {pipelines} pipelines · no chain verification recorded"
            ),
        }
    } else {
        ChainHealth {
            class: "unreadable",
            label: format!("{unreadable} unreadable · {records} records"),
            value: "Unreadable",
            note: format!("{unreadable} of {pipelines} pipelines carry an unreadable envelope"),
        }
    }
}

// ---------------------------------------------------------------------------
// Run view: the stage flow and its inspector (§2.3, AC3).
// ---------------------------------------------------------------------------

/// One stage node in the run view's two-plane flow.
pub(crate) struct FlowStage {
    /// Stable key: `<plane>-<stage>`; also the inspector panel's id.
    pub(crate) key: String,
    pub(crate) name: String,
    /// `verified` | `done` | `current` | `refused` | `pending`.
    pub(crate) state: &'static str,
    /// The connector drawn to this node's left: `verified` | `done` | ``.
    pub(crate) track: &'static str,
    /// Short annotation under the name (verdict or attempt counter).
    pub(crate) sub: String,
    /// The node's full tooltip: the segment's recorded detail, plus the
    /// live stage's elapsed-against-ceiling fact when it is the one
    /// running. The sublabel stays short; the tooltip stays complete.
    pub(crate) tip: String,
    /// The node's address with scripting off: the per-stage inspection
    /// page when the stage has a recorded attempt, otherwise the
    /// server-rendered panel's anchor.
    pub(crate) href: String,
    /// Whether the node is operable (has a panel to open).
    pub(crate) linked: bool,
    pub(crate) panel: Option<StagePanel>,
}

/// One line of an inspector panel's artifact body.
pub(crate) struct PanelLine {
    /// `fact` | `defect` | `resolved`.
    pub(crate) kind: &'static str,
    pub(crate) tag: String,
    pub(crate) text: String,
}

/// A `name: value` fact in an inspector panel's meta row.
pub(crate) struct PanelFact {
    pub(crate) name: &'static str,
    pub(crate) value: String,
}

/// A link in an inspector panel's footer.
pub(crate) struct PanelLink {
    pub(crate) label: String,
    pub(crate) href: String,
}

/// The stage inspector's payload (§2.3): stage identity, the semantic
/// verdict pill, attempt provenance, a meta row, the recorded evidence
/// rendered as real markup, and deep links out. Rendered server-side as
/// a `<details>` panel so the surface is complete without scripting; the
/// interaction layer lifts the very same markup into the flow card.
pub(crate) struct StagePanel {
    pub(crate) title: String,
    pub(crate) verdict: String,
    pub(crate) verdict_class: &'static str,
    /// `attempt 2 of 2` — empty when no operation row exists.
    pub(crate) attempt: String,
    pub(crate) meta: Vec<PanelFact>,
    pub(crate) lines: Vec<PanelLine>,
    pub(crate) links: Vec<PanelLink>,
}

/// One plane of the run view's flow: its label, the bridge caption drawn
/// before it (plan → execution), and its stage nodes.
pub(crate) struct FlowPlane {
    /// `Planning plane` / `Execution plane` — the mockup's plane caption.
    pub(crate) label: &'static str,
    /// The monospace identity beside the caption: the plane's run id,
    /// plus its generation when the pipeline re-armed.
    pub(crate) id: String,
    /// The connector caption drawn before this plane (`dispatch`); empty
    /// on the first plane.
    pub(crate) bridge: &'static str,
    pub(crate) stages: Vec<FlowStage>,
}

/// Maps a progress segment onto the flow node's state vocabulary.
pub(crate) fn flow_state(segment: &SegmentView, verdict: Option<&str>) -> &'static str {
    match segment.state {
        "done" => match verdict {
            Some("pass" | "go") => "verified",
            Some("hold" | "fail" | "error" | "no-go") => "refused",
            _ => "done",
        },
        "active" => "current",
        "held" | "escalated" => "refused",
        _ => "pending",
    }
}

/// The connector class drawn to a node's left: a verified or merely
/// completed predecessor draws a solid track, anything else leaves the
/// default.
pub(crate) fn track_for(previous: Option<&'static str>) -> &'static str {
    match previous {
        Some("verified") => "verified",
        Some("done" | "current" | "refused") => "done",
        _ => "",
    }
}

// ---------------------------------------------------------------------------
// Index: the per-row status preview (D10).
// ---------------------------------------------------------------------------

/// Decision colors are claims: an accepted resolution is a verified
/// outcome (emerald), a rejection is a refusal (vermilion), and anything
/// the read model does not recognize stays neutral.
pub(crate) fn decision_class(decision: &str) -> &'static str {
    match decision {
        "accept" | "accepted" | "resolution-accepted" => "resolved",
        "reject" | "rejected" => "rejected",
        _ => "",
    }
}

/// One `label value` pair in a preview panel's fact row.
pub(crate) struct PreviewFact {
    pub(crate) label: &'static str,
    pub(crate) value: String,
}

/// MAMBO-8-01 D10 — the facts a row's preview panel explains itself
/// from. Every one of them is already on the index: the reconciled
/// state, the newest stored envelope's recorded outcome (read by the
/// same batched query the stage strip uses), the progress view and the
/// attributed spend. Nothing here costs a per-row query.
pub(crate) struct PreviewFacts<'a> {
    /// The reconciled row-state key (`inflight` | `yourmove` | `merged`
    /// | `terminal`), so the panel explains the state the row shows.
    pub(crate) state: &'a str,
    /// The reconciled state label the row's pill renders (`Working`,
    /// `Ratification`, …). The panel opens on the same word the row
    /// shows, so a preview can never contradict the row above it.
    pub(crate) label: &'a str,
    pub(crate) sub_status: &'a str,
    /// `outcome.escalation` of the newest stored envelope.
    pub(crate) escalation: Option<PreviewEscalation<'a>>,
    /// `outcome.status` of that envelope (`accepted`, `rejected`, …).
    pub(crate) outcome_status: &'a str,
    /// `outcome.disposition.author`, when one is recorded.
    pub(crate) disposition_author: &'a str,
    /// Whether a disposition record exists at all.
    pub(crate) disposed: bool,
    /// `in <stage> for <duration>`; empty when nothing is running.
    pub(crate) stage_note: &'a str,
    /// The stage the strip shows as the frontier, with its attempt and
    /// hold annotation; empty when none is running.
    pub(crate) active_stage: &'a str,
    pub(crate) stalled: bool,
    pub(crate) quiet: bool,
    /// Relative age of the last recorded signal (`26h`).
    pub(crate) silent_for: &'a str,
    /// The pipeline's attributed spend as rendered in the row.
    pub(crate) cost: &'a str,
    /// Relative age of the pipeline's last activity.
    pub(crate) updated: &'a str,
    /// The disposition command an unanswered escalation owes; the
    /// dashboard states it, it never runs it.
    pub(crate) command: &'a str,
    /// MAMBO-8-01 D11 — the head of the disposition rationale document,
    /// joined in by the listing's one batched query. Empty when the
    /// disposition names no artifact or the store does not have it.
    pub(crate) rationale: &'a str,
    /// MAMBO-8-03 — `outcome.disposition.summary`: the author's own
    /// one-line reason, carried by v3 records. Empty on pre-v3 history,
    /// where the document excerpt is the only reason available.
    pub(crate) summary: &'a str,
}

/// The recorded escalation a preview explains.
pub(crate) struct PreviewEscalation<'a> {
    pub(crate) gate: &'a str,
    pub(crate) iterations: u32,
    pub(crate) defects: &'a [String],
    /// The ruling folded into the escalation record; empty while open.
    pub(crate) ruling: &'a str,
}

/// MAMBO-8-01 D10 — one index row's preview panel: a concise, state-
/// matched answer to "where does this run stand?", never a second run
/// page. Rendered inside a `<details>` so it works with scripting off.
pub(crate) struct RowPreview {
    /// `escalated` | `disposed` | `working` | `settled` — the panel's
    /// shape, and the lint's handle on state-matching.
    pub(crate) kind: &'static str,
    /// The one-line answer.
    pub(crate) title: String,
    /// The recorded ruling, when the panel reports one.
    pub(crate) pill: String,
    pub(crate) pill_class: &'static str,
    /// MAMBO-8-01 D11 — the reason itself: the head of the recorded
    /// rationale, shaped for a few lines. A single `—` when the store
    /// has no document to quote.
    pub(crate) rationale: Vec<String>,
    /// Recorded defect strings, verbatim but clipped to two lines each.
    pub(crate) defects: Vec<String>,
    /// `and N more` when defects were withheld; empty otherwise.
    pub(crate) more: String,
    pub(crate) facts: Vec<PreviewFact>,
    /// A standing honesty note (e.g. where the rationale text lives).
    pub(crate) note: String,
    /// The disposition command an open escalation owes.
    pub(crate) command: String,
}

/// Roughly two rendered lines of a defect string.
const DEFECT_CLIP: usize = 160;

/// The most defects a preview shows before counting the rest.
const DEFECT_PREVIEW: usize = 2;

/// An empty fact is a dash, never a blank — the standing honesty rule.
fn or_dash(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() {
        "—".to_owned()
    } else {
        value.to_owned()
    }
}

/// The visible budget one quoted line spends (D12: a preview carries a
/// title and at most one reason, so the budget is a sentence, not a
/// paragraph).
const RATIONALE_CHARS: usize = 200;

/// The fewest words a fragment needs before it reads as a reason. Below
/// this it is a heading, a label or a stub, and D12 forbids those.
const REASON_WORDS: usize = 3;

/// Line prefixes a rationale document uses for structure, not meaning.
const MARKDOWN_MARKERS: [char; 5] = ['#', '-', '*', '+', '>'];

/// Rationale fields the panel already states in its own metadata row, or
/// that name machinery rather than a reason. Quoting them back would
/// spend the preview's few lines on nothing.
const RESTATED_FIELDS: [&str; 16] = [
    "author",
    "approver",
    "approved by",
    "operator",
    "date",
    "when",
    "recorded",
    "recorded at",
    "timestamp",
    "request",
    "request id",
    "run",
    "run id",
    "evidence seq",
    "record hash",
    "artifact digest",
];

/// Labels a rationale document puts in front of the ruling it records.
const RULING_LABELS: [&str; 4] = ["decision", "verdict", "ruling", "disposition"];

/// Headings and labels that introduce the ruling and its reasoning.
/// D12 reads these first: they carry the sentence the operator wrote to
/// explain the call.
const VERDICT_LABELS: [&str; 4] = ["verdict", "decision", "assessment", "summary"];

/// Headings and labels that introduce the reason on their own.
const REASON_LABELS: [&str; 4] = ["escalation", "reason", "why", "findings"];

/// Sentence ends, in the order a cut prefers them.
const SENTENCE_ENDS: [char; 3] = ['.', '?', ';'];

/// Inline emphasis a renderer would consume. Underscores are left alone
/// between word characters, where they belong to an identifier
/// (`evidence_records`) rather than to emphasis.
fn strip_emphasis(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    for (index, ch) in chars.iter().enumerate() {
        let drop = match ch {
            '*' | '`' => true,
            '_' => {
                let before = index
                    .checked_sub(1)
                    .and_then(|prev| chars.get(prev))
                    .is_some_and(|prev| prev.is_alphanumeric());
                let after = chars
                    .get(index + 1)
                    .is_some_and(|next| next.is_alphanumeric());
                !(before && after)
            }
            _ => false,
        };
        if !drop {
            out.push(*ch);
        }
    }
    out
}

/// True when a word is a recorded identifier rather than a word: a UUID,
/// a `sha256:` digest, or a long hex run that mixes digits and hex
/// letters (so a plain number or an ordinary word is never mistaken for
/// one).
fn is_identifier(word: &str) -> bool {
    let word = word.trim_matches(|ch: char| !ch.is_ascii_alphanumeric() && ch != '-' && ch != ':');
    if word.to_ascii_lowercase().starts_with("sha256:") {
        return true;
    }
    let groups: Vec<&str> = word.split('-').collect();
    let hex = |text: &str| !text.is_empty() && text.chars().all(|ch| ch.is_ascii_hexdigit());
    if groups.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&groups)
            .all(|(width, group)| group.len() == *width && hex(group))
    {
        return true;
    }
    word.len() >= 7
        && hex(word)
        && word.chars().any(|ch| ch.is_ascii_digit())
        && word.chars().any(|ch| ch.is_ascii_alphabetic())
}

/// MAMBO-8-01 (D12c): a line that carries a recorded identifier is
/// machinery, not a reason — wherever in the line it sits.
fn names_an_identifier(line: &str) -> bool {
    line.split_whitespace().any(is_identifier)
}

/// True when the word is the panel's own ruling, in any of the forms a
/// rationale writes it (`reject`, `rejected`, `REJECT`).
fn echoes_ruling(word: &str, ruling: &str) -> bool {
    let word = word
        .trim_matches(|ch: char| !ch.is_alphanumeric())
        .to_ascii_lowercase();
    let ruling = ruling.trim().to_ascii_lowercase();
    if word.is_empty() || ruling.is_empty() {
        return false;
    }
    word == ruling
        || ruling
            .strip_suffix('d')
            .is_some_and(|stem| word == stem || Some(word.as_str()) == stem.strip_suffix('e'))
}

/// MAMBO-8-01 (D12d): the panel already wears the ruling as a pill, so a
/// body line that only says it again is an echo, not a reason (the D7
/// defect in another surface). Returns the line with the echo removed,
/// or `None` when the echo was all the line said.
fn without_ruling_echo(line: &str, ruling: &str) -> Option<String> {
    let body = match line.split_once(':') {
        Some((label, rest))
            if RULING_LABELS.contains(&label.trim().to_ascii_lowercase().as_str()) =>
        {
            rest.trim()
        }
        _ => line,
    };
    let mut words = body.split_whitespace();
    let first = words.next()?;
    if !echoes_ruling(first, ruling) {
        // Not an echo: the line keeps every word it was written with.
        return Some(line.to_owned());
    }
    let rest = body[first.len()..].trim_start();
    let rest = rest
        .trim_start_matches(|ch: char| !ch.is_alphanumeric() && ch != '(' && ch != '"')
        .trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_owned())
}

/// True when a line opens a new markdown block rather than continuing
/// the previous one.
fn starts_block(line: &str) -> bool {
    if line.starts_with(['#', '-', '*', '+', '>', '|']) {
        return true;
    }
    // An ordered-list item: `1. ` or `1) `.
    line.split_once(['.', ')']).is_some_and(|(ordinal, rest)| {
        !ordinal.is_empty()
            && ordinal.chars().all(|ch| ch.is_ascii_digit())
            && rest.starts_with(' ')
    })
}

/// MAMBO-8-01 (D12a): rationale documents hard-wrap their bullets across
/// physical lines. Filtering physical lines lets the tail of a skipped
/// bullet survive as a dangling fragment, so the physical lines are
/// rejoined into the logical ones the author wrote before anything is
/// judged. A blank line, a rule or a heading closes the block.
fn logical_lines(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut open = false;
    for physical in text.lines() {
        let physical = physical.trim();
        if physical.is_empty() || is_structural(physical) {
            open = false;
            continue;
        }
        if open && !starts_block(physical) {
            let last = lines.last_mut().expect("an open block has a line");
            last.push(' ');
            last.push_str(physical);
            continue;
        }
        // A heading is its own line: the prose under it is a new block
        // even when no blank line separates them.
        open = !physical.starts_with('#');
        lines.push(physical.to_owned());
    }
    lines
}

/// Lines made only of rule/table punctuation carry no words.
fn is_structural(line: &str) -> bool {
    !line.is_empty()
        && line
            .chars()
            .all(|ch| matches!(ch, '-' | '=' | '*' | '_' | '|' | ' '))
}

/// True when a rationale line only restates metadata the panel shows, or
/// quotes a digest.
fn is_restated(line: &str) -> bool {
    let Some((field, _)) = line.split_once(':') else {
        return false;
    };
    let field = field.trim().to_ascii_lowercase();
    if field.len() > 24 {
        // A prose sentence with a colon in it, not a field.
        return false;
    }
    RESTATED_FIELDS
        .iter()
        .any(|restated| field == *restated || field.ends_with(restated))
        || field.starts_with("sha256")
}

/// Splits `Label: value` when the label is short enough to be one. A
/// colon inside a sentence is punctuation, not a field name.
fn split_label(line: &str) -> Option<(&str, &str)> {
    let (label, value) = line.split_once(':')?;
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 24 || label.contains(". ") {
        return None;
    }
    Some((label, value.trim()))
}

/// The first whole sentence of a line. A boundary that leaves a stub
/// behind (`e.g.`) is not a boundary, so the scan keeps going until the
/// sentence carries words.
fn first_sentence(line: &str) -> &str {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    for (position, (offset, ch)) in chars.iter().enumerate() {
        if *ch != '.' && *ch != '?' {
            continue;
        }
        let ends = chars
            .get(position + 1)
            .is_none_or(|(_, next)| next.is_whitespace());
        if !ends {
            continue;
        }
        let candidate = &line[..offset + ch.len_utf8()];
        if candidate.split_whitespace().count() >= REASON_WORDS {
            return candidate;
        }
    }
    line
}

/// Holds a quoted line to its budget. A cut lands on a sentence end
/// when one is in reach — an ellipsis is for a sentence cut mid-thought,
/// not for one the document itself finished.
fn clip_quote(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() <= RATIONALE_CHARS {
        return text.to_owned();
    }
    let budget: String = text.chars().take(RATIONALE_CHARS).collect();
    if let Some(end) = budget.rfind(SENTENCE_ENDS)
        && budget[..end].split_whitespace().count() >= REASON_WORDS
    {
        return budget[..=end].trim_end().to_owned();
    }
    let kept = match budget.rsplit_once(char::is_whitespace) {
        Some((head, _)) => head,
        None => budget.as_str(),
    };
    format!(
        "{}…",
        kept.trim_end_matches(|ch: char| !ch.is_alphanumeric())
    )
}

/// The double quotes a document opens and closes a quotation with.
const DOUBLE_QUOTES: [char; 3] = ['"', '\u{201c}', '\u{201d}'];

/// MAMBO-8-01 (D14b) — a cut never leaves a quotation hanging open.
///
/// When the clip lands inside a quotation, the quoted words either
/// close where the cut fell (they already say something) or go with the
/// quotation mark that opened them. Nothing is reworded either way.
fn balance_quotes(text: &str) -> String {
    let open = text.chars().filter(|ch| DOUBLE_QUOTES.contains(ch)).count();
    if open.is_multiple_of(2) {
        return text.to_owned();
    }
    let Some(at) = text.rfind(DOUBLE_QUOTES) else {
        return text.to_owned();
    };
    let mark = text[at..].chars().next().unwrap_or('"');
    let quoted = &text[at + mark.len_utf8()..];
    if quoted.split_whitespace().count() >= REASON_WORDS {
        let closing = if mark == '\u{201c}' { '\u{201d}' } else { '"' };
        return format!("{text}{closing}");
    }
    // Too few words to stand as a quotation: the cut moves back to
    // before the mark that opened it, and says that it was cut.
    let kept = text[..at]
        .trim_end()
        .trim_end_matches([':', ',', ';', '—', '–', '-', ' ']);
    if kept.is_empty() || kept.ends_with(['.', '?', '!', '…']) {
        kept.to_owned()
    } else {
        format!("{kept}…")
    }
}

/// MAMBO-8-01 (D14) — settles the punctuation a cut left behind.
///
/// A sentence that introduces a list ends at a colon the panel has no
/// room to answer, so the colon becomes a full stop; the words are the
/// author's either way.
fn settle_cut(text: &str) -> String {
    let text = balance_quotes(text);
    let text = text.trim_end();
    match text.strip_suffix(':') {
        Some(stated) => format!("{}.", stated.trim_end()),
        None => text.to_owned(),
    }
}

/// One line as the panel shows it: held to the budget, then settled.
fn quote_line(text: &str) -> String {
    settle_cut(&clip_quote(text))
}

/// Clause separators an author writes between the parts of a line.
const CLAUSE_SEPARATORS: [&str; 4] = [" — ", " – ", " -- ", " - "];

/// Separator punctuation left stranded when a clause is removed.
const STRANDED: [(&str, &str); 4] = [("— —", "—"), ("– –", "–"), ("- -", "-"), (", ,", ",")];

/// A line as its author wrote it: prose, and the asides inside it.
enum Clause {
    Prose(String),
    Aside(String),
}

/// Splits a line into its prose and its parentheticals, so an aside can
/// be judged — and removed — on its own.
fn clauses(line: &str) -> Vec<Clause> {
    let mut out = Vec::new();
    let mut held = String::new();
    let mut inside = false;
    for ch in line.chars() {
        match ch {
            '(' if !inside => {
                out.push(Clause::Prose(std::mem::take(&mut held)));
                inside = true;
            }
            ')' if inside => {
                out.push(Clause::Aside(std::mem::take(&mut held)));
                inside = false;
            }
            _ => held.push(ch),
        }
    }
    // An unclosed aside was never an aside; it is the prose it sits in.
    if inside {
        out.push(Clause::Prose(format!("({held}")));
    } else if !held.is_empty() {
        out.push(Clause::Prose(held));
    }
    out
}

/// Drops the dash-delimited segments of a prose run that carry an
/// identifier, keeping the separator so what survives on either side
/// still joins up (D13a ii).
fn drop_identifier_segments(text: &str) -> String {
    let mut parts: Vec<(&str, &str)> = Vec::new();
    let mut separator = "";
    let mut rest = text;
    loop {
        let next = CLAUSE_SEPARATORS
            .iter()
            .filter_map(|candidate| rest.find(candidate).map(|at| (at, *candidate)))
            .min();
        match next {
            Some((at, found)) => {
                parts.push((separator, &rest[..at]));
                separator = found;
                rest = &rest[at + found.len()..];
            }
            None => {
                parts.push((separator, rest));
                break;
            }
        }
    }
    if parts.len() == 1 {
        return text.to_owned();
    }
    let mut out = String::new();
    for (separator, segment) in parts {
        out.push_str(separator);
        if !names_an_identifier(segment) {
            out.push_str(segment);
        }
    }
    out
}

/// True when a line breaks off at a separator, waiting for the clause
/// that used to follow it.
fn ends_open(text: &str) -> bool {
    let text = text.trim_end();
    text.is_empty() || text.ends_with(['—', '–', '-', ':', ','])
}

/// Tidies the punctuation a removed clause left behind (D13a iii).
fn tidy(line: &str) -> String {
    let mut text = line.split_whitespace().collect::<Vec<_>>().join(" ");
    for (doubled, single) in STRANDED {
        while text.contains(doubled) {
            text = text.replace(doubled, single);
        }
    }
    text.trim_matches(|ch: char| matches!(ch, '—' | '–' | ',' | ' '))
        .trim_end_matches(" -")
        .trim()
        .to_owned()
}

/// MAMBO-8-01 (D13a) — removes the clauses that carry a recorded
/// identifier, rather than the line that carries the clause.
///
/// An aside or a dash-delimited segment naming a request, a commit or a
/// digest is machinery the operator did not ask for; the sentence it
/// sits in is the reason they did ask for. Only what the author wrote
/// survives — nothing is reworded, and an identifier that is the line's
/// own subject survives redaction and is caught by the gate instead.
fn redact_identifiers(line: &str) -> String {
    let mut out = String::new();
    for clause in clauses(line) {
        match clause {
            Clause::Prose(text) => out.push_str(&drop_identifier_segments(&text)),
            // An aside of machinery goes; an aside left carrying the
            // clause after a stranded separator loses its brackets.
            Clause::Aside(text) if !names_an_identifier(&text) => {
                if ends_open(&out) {
                    out.push_str(&text);
                } else {
                    out.push('(');
                    out.push_str(&text);
                    out.push(')');
                }
            }
            Clause::Aside(_) => {}
        }
    }
    tidy(&out)
}

/// The reason a candidate line carries, or `None` when it carries none:
/// a label with nothing after it, a recorded identifier, a field the
/// panel already shows, or the ruling word said over again.
///
/// D13a: the identifier clauses are redacted first, so the gate turns
/// away only what is still machinery once they are gone.
fn reason_in(line: &str, ruling: &str) -> Option<String> {
    let line = redact_identifiers(line.trim());
    let line = line.as_str();
    if line.is_empty() || names_an_identifier(line) || is_restated(line) {
        return None;
    }
    if let Some((_, value)) = split_label(line)
        && value.is_empty()
    {
        return None;
    }
    // A line that says only what the pill says is an echo (D12d).
    without_ruling_echo(line, ruling)?;
    let sentence = first_sentence(line);
    if sentence.split_whitespace().count() < REASON_WORDS {
        return None;
    }
    // D14: whatever the cut left behind is settled before the gate's
    // last word — a line that loses its substance to the settling is
    // not a reason either.
    let quoted = quote_line(sentence);
    if quoted.split_whitespace().count() < REASON_WORDS {
        return None;
    }
    Some(quoted)
}

/// Looks for a reason introduced by one of `labels`, written either as
/// a heading with the sentence beneath it or as `Label: sentence`. The
/// label is merged into the quoted line — D12 forbids rendering a
/// heading on its own.
fn labelled_reason(lines: &[(bool, String)], labels: &[&str], ruling: &str) -> Option<String> {
    for (index, (heading, body)) in lines.iter().enumerate() {
        let named = body.trim_end_matches(':').trim();
        if *heading && labels.contains(&named.to_ascii_lowercase().as_str()) {
            let sentence = lines[index + 1..].iter().find_map(|(next_heading, next)| {
                if *next_heading {
                    return None;
                }
                reason_in(next, ruling)
            })?;
            return Some(quote_line(&format!("{named}: {sentence}")));
        }
        let Some((label, value)) = split_label(body) else {
            continue;
        };
        if !labels.contains(&label.to_ascii_lowercase().as_str()) {
            continue;
        }
        if let Some(sentence) = reason_in(value, ruling) {
            return Some(quote_line(&format!("{label}: {sentence}")));
        }
    }
    None
}

/// MAMBO-8-01 (D12) — the one reason the preview shows under its title.
///
/// The operator's ruling: two fragments are worse than one sentence, so
/// the shaper selects rather than filters. It reads the ruling's own
/// section first, then a labelled reason, then the first surviving
/// sentence — and if the document holds none of those, it shows nothing
/// and lets the title answer.
fn best_reason(lines: &[(bool, String)], ruling: &str) -> Option<String> {
    labelled_reason(lines, &VERDICT_LABELS, ruling)
        .or_else(|| labelled_reason(lines, &REASON_LABELS, ruling))
        .or_else(|| {
            lines.iter().find_map(|(heading, body)| {
                if *heading {
                    None
                } else {
                    reason_in(body, ruling)
                }
            })
        })
}

/// MAMBO-8-01 (D11/D12) — the operator's answer to "why was this ruled
/// on?", selected from the recorded rationale document.
///
/// The documents are structured markdown whose first line is the
/// human-written summary, so the title is quoted as written. Beneath it
/// the panel carries at most one sentence: the best reason the document
/// states, never a heading, a label, an identifier or the ruling word
/// repeated. Nothing is rewritten — a preview that paraphrased a ruling
/// would be inventing one.
///
/// `ruling` is the word the panel's own pill carries.
pub(crate) fn rationale_excerpt(text: &str, ruling: &str) -> Vec<String> {
    // D12a/D12b: rejoin the hard-wrapped lines and drop inline emphasis
    // before anything is judged, so a filter never leaves half a line
    // standing or half a marker showing.
    let lines: Vec<(bool, String)> = logical_lines(text)
        .iter()
        .map(|line| {
            let heading = line.starts_with('#');
            let body = strip_emphasis(
                line.trim_start_matches(|ch| MARKDOWN_MARKERS.contains(&ch))
                    .trim(),
            );
            (heading, body.trim().to_owned())
        })
        .filter(|(_, body)| !body.is_empty())
        .collect();
    // D13b: the summary line leads, as the operator reads it — but the
    // title slot holds a line only if it says something. A disqualified
    // H1 does not promote the heading beneath it; the scan falls
    // through under the same gate the reasons answer to, and if no line
    // passes, the reason takes the slot and the body goes empty.
    let Some((at, title)) = lines
        .iter()
        .enumerate()
        .find_map(|(at, (_, body))| reason_in(body, ruling).map(|title| (at, title)))
    else {
        return Vec::new();
    };
    let mut quoted = vec![title];
    if let Some(reason) = best_reason(&lines[at + 1..], ruling) {
        quoted.push(reason);
    }
    quoted
}

/// Clips one defect string to about two rendered lines, marking the cut
/// rather than silently dropping text (the full string is on the run
/// page's escalation card).
fn clip_defect(defect: &str) -> String {
    // D11: a defect that ends at its colon ("agent exited with 137:")
    // recorded nothing after it. Dropping the dangling colon keeps the
    // panel from reading as a rendering fault; the words are untouched.
    let defect = defect.trim().trim_end_matches(':').trim_end();
    if defect.chars().count() <= DEFECT_CLIP {
        return defect.to_owned();
    }
    let kept: String = defect.chars().take(DEFECT_CLIP).collect();
    let kept = kept.trim_end().to_owned();
    format!("{kept}…")
}

/// The liveness clause a working preview ends on.
fn preview_liveness(facts: &PreviewFacts<'_>) -> String {
    let silence = or_dash(facts.silent_for);
    if facts.stalled {
        format!("stalled — silent {silence}")
    } else if facts.quiet {
        format!("quiet — silent {silence}")
    } else if facts.silent_for.trim().is_empty() {
        "—".to_owned()
    } else {
        format!("live — last signal {silence} ago")
    }
}

/// Shapes one row's preview from the facts the index already holds.
///
/// State-matched by construction: a row whose evidence records an
/// escalation explains the escalation; a disposed row states the ruling
/// and who made it; a moving row states the stage it is in, what it has
/// cost and whether it is still breathing. Nothing a read model did not
/// record is invented — every unknown renders an em dash.
pub(crate) fn row_preview(facts: &PreviewFacts<'_>) -> RowPreview {
    if let Some(escalation) = &facts.escalation {
        let total = escalation.defects.len();
        let defects: Vec<String> = escalation
            .defects
            .iter()
            .take(DEFECT_PREVIEW)
            .map(|defect| clip_defect(defect))
            .collect();
        let ruled = !escalation.ruling.trim().is_empty();
        return RowPreview {
            kind: "escalated",
            title: format!("Escalated at gate {}", or_dash(escalation.gate)),
            pill: if ruled {
                escalation.ruling.to_owned()
            } else {
                "escalated".to_owned()
            },
            pill_class: if ruled {
                decision_class(escalation.ruling)
            } else {
                "escalated"
            },
            // The defect strings are the escalation's own why; the
            // rationale document belongs to a disposition.
            rationale: Vec::new(),
            defects,
            more: if total > DEFECT_PREVIEW {
                format!(
                    "and {} more — open the run for every defect",
                    total - DEFECT_PREVIEW
                )
            } else {
                String::new()
            },
            facts: vec![
                PreviewFact {
                    label: "iterations",
                    value: escalation.iterations.to_string(),
                },
                PreviewFact {
                    label: "defects",
                    value: total.to_string(),
                },
                PreviewFact {
                    label: "updated",
                    value: or_dash(facts.updated),
                },
            ],
            note: if total == 0 {
                "the escalation record names no defect".to_owned()
            } else {
                String::new()
            },
            // Only an unanswered escalation owes the operator a verb.
            command: if ruled {
                String::new()
            } else {
                facts.command.to_owned()
            },
        };
    }

    let ruling = facts.outcome_status.trim();
    let disposed = facts.disposed || matches!(ruling, "accepted" | "rejected" | "abandoned");
    if disposed {
        // MAMBO-8-03: when the record states its own reason, the panel
        // shows THAT, verbatim — no shaping, no selection, no second
        // guess. The document excerpt below is the pre-v3 fallback: it
        // runs only when the record carries no summary of its own.
        let summary = facts.summary.trim();
        let (title, why) = if summary.is_empty() {
            // D11: the panel leads with the recorded reason. Its first
            // line is the document's own summary line, so it becomes
            // the title; the rest follows. With no document to quote,
            // the panel says so and points at the run, which can still
            // fetch it.
            let mut excerpt = rationale_excerpt(facts.rationale, ruling);
            let title = if excerpt.is_empty() {
                "Recorded decision".to_owned()
            } else {
                excerpt.remove(0)
            };
            (title, excerpt)
        } else {
            // The stated reason is the whole answer: it takes the title
            // slot and nothing is quoted beneath it.
            (summary.to_owned(), Vec::new())
        };
        let quoted = !why.is_empty() || title != "Recorded decision";
        return RowPreview {
            kind: "disposed",
            title,
            pill: or_dash(ruling),
            pill_class: decision_class(ruling),
            rationale: match (quoted, facts.disposed) {
                (true, _) => why,
                // A disposition whose document the store does not have:
                // the honest dash, and the pointer below it.
                (false, true) => vec!["—".to_owned()],
                // An outcome with no disposition record at all records
                // no rationale to miss.
                (false, false) => Vec::new(),
            },
            defects: Vec::new(),
            more: String::new(),
            facts: vec![
                PreviewFact {
                    label: "author",
                    value: or_dash(facts.disposition_author),
                },
                PreviewFact {
                    label: "recorded",
                    value: or_dash(facts.updated),
                },
                PreviewFact {
                    label: "spend",
                    value: or_dash(facts.cost),
                },
            ],
            // D11: the pointer earns its line only when the panel truly
            // cannot show the why — a disposition the store has no
            // document for. When the reason is quoted above, the row
            // has already answered and says nothing further.
            note: if quoted || !facts.disposed {
                String::new()
            } else {
                "open the run for the full rationale".to_owned()
            },
            command: String::new(),
        };
    }

    if facts.state == "merged" || facts.state == "terminal" {
        return RowPreview {
            kind: "settled",
            title: format!("Finished — {}", or_dash(facts.sub_status)),
            pill: or_dash(ruling),
            pill_class: decision_class(ruling),
            // Nothing ruled here, so there is no rationale document.
            rationale: Vec::new(),
            defects: Vec::new(),
            more: String::new(),
            facts: vec![
                PreviewFact {
                    label: "author",
                    value: or_dash(facts.disposition_author),
                },
                PreviewFact {
                    label: "recorded",
                    value: or_dash(facts.updated),
                },
                PreviewFact {
                    label: "spend",
                    value: or_dash(facts.cost),
                },
            ],
            note: String::new(),
            command: String::new(),
        };
    }

    // The panel opens on the row's own reconciled state word, so the
    // two can never disagree (D1's rule, applied to the index).
    let label = if facts.label.trim().is_empty() {
        "Working"
    } else {
        facts.label.trim()
    };
    RowPreview {
        kind: "working",
        title: if facts.stage_note.trim().is_empty() {
            format!("{label} — {}", or_dash(facts.sub_status))
        } else {
            let note = facts.stage_note.trim();
            format!("{label} — {note}")
        },
        pill: String::new(),
        pill_class: "",
        // A run still moving has not been ruled on.
        rationale: Vec::new(),
        defects: Vec::new(),
        more: String::new(),
        facts: vec![
            PreviewFact {
                label: "stage",
                value: or_dash(facts.active_stage),
            },
            PreviewFact {
                label: "spend",
                value: or_dash(facts.cost),
            },
            PreviewFact {
                label: "liveness",
                value: preview_liveness(facts),
            },
        ],
        note: String::new(),
        command: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segment(name: &'static str, state: &'static str) -> SegmentView {
        SegmentView {
            name,
            state,
            label: String::new(),
            title: format!("{name} · {state}"),
            pulse: false,
            link: None,
        }
    }

    fn facts<'a>(queue: &'a str, sub_status: &'a str, family: &'a str) -> StatusFacts<'a> {
        StatusFacts {
            queue,
            sub_status,
            banner_family: family,
            stop: None,
            stalled: false,
            quiet: false,
            silent_for: "",
        }
    }

    /// MAMBO-8-01 D1 precedence: a stop recorded against the newest
    /// execution generation outranks the queue's in-flight row — the
    /// badge says the pipeline stopped, and the working banner that
    /// would contradict it does not render.
    #[test]
    fn reconcile_status_prefers_generation_stop_over_working_queue() {
        let mut input = facts("in-flight", "execution-dispatched", "working");
        input.stalled = true;
        input.silent_for = "26h";
        input.stop = Some(StatusStop {
            queue: "escalated",
            sub_status: "fix",
            generation: Some(2),
        });
        let status = reconcile_status(&input);
        assert_eq!(status.pill_class, "escalated");
        assert_eq!(status.label, "Escalated");
        assert_eq!(status.detail, "fix");
        assert!(!status.pulse, "a stopped pipeline never pulses");
        assert_eq!(
            status.note,
            "Execution generation 2 has stopped: escalated at fix. Silent since: stalled, \
             silent 26h."
        );
        assert!(status.suppress_working);
    }

    /// Stalled liveness outranks the queue's "working": the one badge
    /// surfaces the stall, and "no action needed" is suppressed.
    #[test]
    fn reconcile_status_surfaces_stall_in_the_working_badge() {
        let mut input = facts("in-flight", "execution-dispatched", "working");
        input.stalled = true;
        input.silent_for = "26h";
        let status = reconcile_status(&input);
        assert_eq!(status.pill_class, "working");
        assert_eq!(status.label, "Working");
        assert_eq!(status.detail, "stalled, silent 26h");
        assert!(status.suppress_working);
        assert!(status.note.contains("no evidence has been written"));
    }

    /// Quiet is the weaker signal: it still reaches the badge, but it
    /// does not contradict "no action needed", so that line stands.
    #[test]
    fn reconcile_status_ranks_stalled_over_quiet_over_working() {
        let mut input = facts("in-flight", "in code", "working");
        input.quiet = true;
        input.silent_for = "9m";
        let quiet = reconcile_status(&input);
        assert_eq!(quiet.detail, "quiet, last signal 9m");
        assert!(!quiet.suppress_working);
        input.stalled = true;
        let stalled = reconcile_status(&input);
        assert_eq!(stalled.detail, "stalled, silent 9m");
        let healthy = reconcile_status(&facts("in-flight", "in code", "working"));
        assert_eq!(healthy.detail, "in code");
        assert!(healthy.pulse);
        assert!(!healthy.suppress_working);
    }

    /// Recorded terminal evidence outranks every liveness signal, and a
    /// merged pipeline never re-opens.
    #[test]
    fn reconcile_status_keeps_terminal_evidence_on_top() {
        let mut input = facts("terminal", "completed", "ended");
        input.stalled = true;
        input.silent_for = "3d";
        let merged = reconcile_status(&input);
        assert!(merged.merged);
        assert_eq!(merged.label, "MERGED");
        assert!(merged.note.is_empty());
        let mut rejected = facts("terminal", "rejected", "ended");
        rejected.quiet = true;
        let rejected = reconcile_status(&rejected);
        assert_eq!(rejected.pill_class, "rejected");
        assert_eq!(rejected.label, "Rejected");
        // D7: the sub-status only echoes the state word, so the badge
        // says it once — "Rejected", never "Rejected — rejected".
        assert_eq!(rejected.detail, "");
        assert!(rejected.suppress_working);
    }

    /// An escalation the operator still owns keeps its own gate, and an
    /// escalation the factory resumed is working again.
    #[test]
    fn reconcile_status_separates_open_escalation_from_resumed() {
        let open = reconcile_status(&facts("escalated", "code", "waiting"));
        assert_eq!(open.pill_class, "escalated");
        assert_eq!(open.detail, "code");
        assert!(open.suppress_working);
        let mut resumed = facts("escalated", "resolution-accepted", "working");
        resumed.silent_for = "4m";
        let resumed = reconcile_status(&resumed);
        assert_eq!(resumed.pill_class, "working");
        assert!(!resumed.suppress_working);
    }

    /// Ratification is an intentional pause on the operator: liveness
    /// never rewrites it into a stall.
    #[test]
    fn reconcile_status_never_calls_ratification_stalled() {
        let mut input = facts("awaiting-ratification", "awaiting-ratification", "waiting");
        input.stalled = true;
        input.silent_for = "2d";
        let status = reconcile_status(&input);
        assert_eq!(status.label, "Ratification");
        assert_eq!(status.detail, "awaiting-ratification");
        assert!(status.note.is_empty());
    }

    #[test]
    fn ticket_name_splits_id_from_humanized_title() {
        let name = ticket_name("docs/tickets/phase-8/MAMBO-8-01-factory-floor-dashboard.md");
        assert_eq!(name.id, "MAMBO-8-01");
        assert_eq!(name.title, "factory floor dashboard");
    }

    #[test]
    fn ticket_name_keeps_an_unrecognized_stem_whole() {
        let name = ticket_name("docs/tickets/notes.md");
        assert_eq!(name.id, "notes");
        assert!(name.title.is_empty());
    }

    #[test]
    fn ticket_name_handles_a_bare_identifier() {
        let name = ticket_name("MAMBO-8-01.md");
        assert_eq!(name.id, "MAMBO-8-01");
        assert!(name.title.is_empty());
    }

    #[test]
    fn completed_terminal_runs_earn_the_merged_stamp() {
        let state = row_state("terminal", "completed", "ended");
        assert_eq!(state.key, "merged");
        assert_eq!(state.pill_class, "merged");
        assert!(state.merged);
    }

    #[test]
    fn rejected_terminal_runs_keep_the_refusal_state_for_the_stamp() {
        let state = row_state("terminal", "rejected", "ended");
        assert_eq!(state.key, "terminal");
        assert_eq!(state.pill_class, "rejected");
        assert_eq!(state.label, "Rejected");
        assert!(!state.merged);
    }

    #[test]
    fn escalated_runs_are_your_move_rows_with_a_refusal_pill() {
        let state = row_state("escalated", "gate-p", "waiting");
        assert_eq!(state.key, "yourmove");
        assert_eq!(state.pill_class, "escalated");
    }

    #[test]
    fn awaiting_ratification_is_your_move_in_the_brand_accent() {
        let state = row_state("awaiting-ratification", "converged", "waiting");
        assert_eq!(state.key, "yourmove");
        assert_eq!(state.pill_class, "yourmove");
        assert_eq!(state.label, "Ratification");
    }

    #[test]
    fn working_runs_are_in_flight() {
        let state = row_state("in-flight", "planning", "working");
        assert_eq!(state.key, "inflight");
        assert_eq!(state.pill_class, "working");
    }

    #[test]
    fn a_parked_in_flight_run_reads_as_your_move() {
        let state = row_state("in-flight", "publication-parked", "waiting");
        assert_eq!(state.key, "yourmove");
        assert_eq!(state.pill_class, "yourmove");
    }

    #[test]
    fn filter_segments_count_every_state_and_keep_the_queue_filter() {
        let states = ["inflight", "yourmove", "yourmove", "merged"];
        let segments = filter_segments(&states, Some("escalated"), "yourmove");
        assert_eq!(segments[0].count, 4);
        assert_eq!(segments[1].count, 1);
        assert_eq!(segments[2].count, 2);
        assert!(segments[2].active);
        assert_eq!(segments[3].count, 1);
        assert_eq!(segments[4].count, 0);
        assert_eq!(segments[2].href, "/runs?queue=escalated&view=yourmove");
        assert_eq!(segments[0].href, "/runs?queue=escalated&view=all");
    }

    #[test]
    fn dots_stay_neutral_until_a_pipeline_merges() {
        let segments = [segment("code", "done"), segment("review", "active")];
        let live = dots(&segments, false);
        assert_eq!(live[0].state, "done");
        assert_eq!(live[1].state, "active");
        let merged = dots(&segments, true);
        assert_eq!(merged[0].state, "verified");
    }

    #[test]
    fn held_and_escalated_segments_are_refusals() {
        let segments = [segment("review", "held"), segment("fix", "escalated")];
        let rendered = dots(&segments, false);
        assert_eq!(rendered[0].state, "refused");
        assert_eq!(rendered[1].state, "refused");
    }

    #[test]
    fn dots_carry_the_segment_tooltip() {
        let rendered = dots(&[segment("code", "done")], false);
        assert_eq!(rendered[0].tip, "code · done");
    }

    #[test]
    fn chain_health_reports_readability_not_a_chain_proof() {
        let healthy = chain_health(0, 1234, 7);
        assert_eq!(
            healthy.class, "",
            "readable is not verified, so the readout stays neutral"
        );
        assert_eq!(healthy.value, "Readable");
        assert_eq!(healthy.label, "Envelopes readable · 1,234 records");
        assert_eq!(
            healthy.note,
            "1,234 records across 7 pipelines · no chain verification recorded"
        );
        let broken = chain_health(2, 10, 3);
        assert_eq!(broken.class, "unreadable");
        assert_eq!(broken.value, "Unreadable");
        assert_eq!(broken.label, "2 unreadable · 10 records");
    }

    #[test]
    fn flow_state_follows_the_recorded_verdict() {
        let done = segment("review", "done");
        assert_eq!(flow_state(&done, Some("go")), "verified");
        assert_eq!(flow_state(&done, Some("hold")), "refused");
        assert_eq!(flow_state(&done, None), "done");
        assert_eq!(flow_state(&segment("code", "active"), None), "current");
        assert_eq!(flow_state(&segment("code", "pending"), None), "pending");
    }

    #[test]
    fn tracks_follow_the_previous_node() {
        assert_eq!(track_for(Some("verified")), "verified");
        assert_eq!(track_for(Some("done")), "done");
        assert_eq!(track_for(Some("pending")), "");
        assert_eq!(track_for(None), "");
    }

    // -----------------------------------------------------------------
    // D10: the per-row status preview.
    // -----------------------------------------------------------------

    fn preview_facts<'a>() -> PreviewFacts<'a> {
        PreviewFacts {
            state: "inflight",
            label: "Working",
            sub_status: "planning",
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
        }
    }

    #[test]
    fn an_escalated_preview_quotes_the_defects_and_owes_a_command() {
        let long = "a".repeat(DEFECT_CLIP + 40);
        let defects = vec![
            "stage-failure (Tooling): provision failed".to_owned(),
            long,
            "scope (Critique): the plan adds a repair path".to_owned(),
        ];
        let preview = row_preview(&PreviewFacts {
            state: "yourmove",
            label: "Escalated",
            escalation: Some(PreviewEscalation {
                gate: "code",
                iterations: 1,
                defects: &defects,
                ruling: "",
            }),
            outcome_status: "escalated",
            command: "mambo escalation resolve 0193c9e4",
            ..preview_facts()
        });
        assert_eq!(preview.kind, "escalated");
        assert_eq!(preview.title, "Escalated at gate code");
        assert_eq!(preview.pill, "escalated");
        assert_eq!(preview.pill_class, "escalated");
        assert_eq!(preview.defects.len(), DEFECT_PREVIEW, "two, then a count");
        assert_eq!(preview.defects[0], defects[0], "quoted verbatim");
        assert!(
            preview.defects[1].ends_with('…')
                && preview.defects[1].chars().count() <= DEFECT_CLIP + 1,
            "a long defect is clipped, and says so"
        );
        assert_eq!(
            preview.more, "and 1 more — open the run for every defect",
            "the withheld defect is counted, never dropped"
        );
        assert_eq!(preview.command, "mambo escalation resolve 0193c9e4");
    }

    #[test]
    fn an_answered_escalation_states_the_ruling_and_owes_nothing() {
        let defects = vec!["scope (Critique): out of scope".to_owned()];
        let preview = row_preview(&PreviewFacts {
            state: "terminal",
            label: "Rejected",
            escalation: Some(PreviewEscalation {
                gate: "code",
                iterations: 2,
                defects: &defects,
                ruling: "rejected",
            }),
            outcome_status: "rejected",
            command: "mambo escalation resolve 0193c9e4",
            ..preview_facts()
        });
        assert_eq!(preview.pill, "rejected");
        assert_eq!(preview.pill_class, "rejected");
        assert!(
            preview.command.is_empty(),
            "a settled escalation never offers a verb the operator already used"
        );
        assert!(preview.more.is_empty(), "one defect withholds nothing");
    }

    #[test]
    fn a_disposed_preview_names_the_ruling_its_author_and_where_the_rationale_lives() {
        let preview = row_preview(&PreviewFacts {
            state: "terminal",
            label: "Rejected",
            sub_status: "rejected",
            outcome_status: "rejected",
            disposition_author: "mario",
            disposed: true,
            updated: "3d",
            cost: "$4.21",
            ..preview_facts()
        });
        assert_eq!(preview.kind, "disposed");
        assert_eq!(preview.title, "Recorded decision");
        assert_eq!(
            preview.rationale,
            vec!["—".to_owned()],
            "no stored document, no quoted reason — the honest dash"
        );
        assert_eq!(preview.pill, "rejected");
        assert_eq!(preview.pill_class, "rejected");
        let facts: Vec<(&str, &str)> = preview
            .facts
            .iter()
            .map(|fact| (fact.label, fact.value.as_str()))
            .collect();
        assert_eq!(
            facts,
            vec![("author", "mario"), ("recorded", "3d"), ("spend", "$4.21")]
        );
        assert_eq!(
            preview.note, "open the run for the full rationale",
            "the pointer earns its line only when the panel cannot show the why"
        );
    }

    // -----------------------------------------------------------------
    // D11: the preview answers "why" from the listing's own query.
    // -----------------------------------------------------------------

    /// The document the live store holds, in shape: a summary line, the
    /// structured reasons, then the fields the panel already shows.
    const RATIONALE: &str = "# Disposition: MAMBO-3-46 round-11 execution take 1 \
         — REJECT (re-arm)\n\n\
         - Gate: review (attempt 3 of 3 exhausted)\n\
         - Decision: reject\n\
         - Approver: operator/mario-guerra\n\
         - Resolves evidence seq: 499\n";

    #[test]
    fn a_disposed_preview_leads_with_the_recorded_reason() {
        let preview = row_preview(&PreviewFacts {
            state: "terminal",
            label: "Rejected",
            sub_status: "rejected",
            outcome_status: "rejected",
            disposition_author: "operator/mario-guerra",
            disposed: true,
            updated: "3d",
            cost: "$4.21",
            rationale: RATIONALE,
            ..preview_facts()
        });
        assert_eq!(preview.kind, "disposed");
        // The document's own summary line leads, without its marker.
        assert_eq!(
            preview.title,
            "Disposition: MAMBO-3-46 round-11 execution take 1 — REJECT (re-arm)"
        );
        // D12d: `Decision: reject` says only what the pill beside it
        // already says, so the panel spends its lines on the reason.
        assert_eq!(
            preview.rationale,
            vec!["Gate: review (attempt 3 of 3 exhausted)".to_owned()]
        );
        // The ruling and its author stay where they were: secondary.
        assert_eq!(preview.pill, "rejected");
        assert_eq!(preview.facts[0].value, "operator/mario-guerra");
        assert!(
            preview.note.is_empty(),
            "the row answered the question; it owes no pointer: {:?}",
            preview.note
        );
    }

    #[test]
    fn an_excerpt_quotes_the_title_and_the_one_reason_under_it() {
        // (d) The document says the ruling twice over and keeps its
        // real sentence further down; the panel takes the sentence.
        let lines = rationale_excerpt(RATIONALE, "rejected");
        assert_eq!(
            lines,
            vec![
                "Disposition: MAMBO-3-46 round-11 execution take 1 — REJECT (re-arm)".to_owned(),
                "Gate: review (attempt 3 of 3 exhausted)".to_owned(),
            ]
        );
        // Markup and rules are structure; the prose under them is the
        // reason. D13b: a one-word heading is not a title, so the
        // reason takes the slot rather than standing under a stub.
        assert_eq!(
            rationale_excerpt(
                "## Rejected\n\n---\n\n> because the plan repairs it\n",
                "rejected"
            ),
            vec!["because the plan repairs it".to_owned()]
        );
        // A document of fields the panel already shows says nothing.
        assert_eq!(
            rationale_excerpt(
                "# Accepted — the audit stands\n- Approver: operator/mario\n",
                "accepted"
            ),
            vec!["Accepted — the audit stands".to_owned()]
        );
        assert!(
            rationale_excerpt(
                "- Approver: operator/mario\n- Recorded: 2026-01-02\n",
                "rejected"
            )
            .is_empty()
        );
        assert!(rationale_excerpt("", "rejected").is_empty());
    }

    /// (a) A ruling written under its own heading — the shape the live
    /// store holds for a considered call.
    const VERDICT_DOC: &str = "# Disposition: MAMBO-3-46 round-11 — REJECT (re-arm)\n\n\
         ## Verdict\n\n\
         Reject this run; both clarification questions are answered by ticket\n\
         amendment.\n\n\
         ## Findings assessment\n\n\
         - Decision: reject\n";

    #[test]
    fn a_heading_is_merged_into_its_sentence_never_rendered_alone() {
        let lines = rationale_excerpt(VERDICT_DOC, "rejected");
        assert_eq!(
            lines,
            vec![
                "Disposition: MAMBO-3-46 round-11 — REJECT (re-arm)".to_owned(),
                "Verdict: Reject this run; both clarification questions are answered by ticket \
                 amendment."
                    .to_owned(),
            ],
            "the panel reads as one sentence, not as a stack of fragments"
        );
    }

    #[test]
    fn a_title_that_already_answers_why_is_padded_with_nothing() {
        // (b) Everything under the summary is machinery, so the title
        // stands alone rather than dragging a fragment behind it.
        let doc = "# Disposition: MAMBO-3-46 round-9 — REJECT (grant boundary reached)\n\n\
             - Decision: reject\n\
             - Approver: operator/mario-guerra\n\
             - Artifact digest: sha256:abc\n\n\
             ## Findings\n";
        assert_eq!(
            rationale_excerpt(doc, "rejected"),
            vec!["Disposition: MAMBO-3-46 round-9 — REJECT (grant boundary reached)".to_owned()]
        );
    }

    /// (c) The shape that leaked live (run 01a255ff): bullets wrapped
    /// across physical lines, inline emphasis, a worktree line carrying
    /// a request id and a base sha, and the ruling written back out.
    const WRAPPED: &str = "# Disposition: MAMBO-3-46 round-11 execution take 1 \
         — REJECT (re-arm)\n\n\
         - Worktree: /Users/mario/Work/sf-wt/mambo-3-46 (request\n  \
         01a255ff-6a34-7625-9317-16137f33acea, base 858bbf9)\n\
         - **Escalation:** review-hold-exhaustion under the extended\n  \
         budget\n\
         - Decision: reject\n\
         - Approver: operator/mario-guerra\n";

    #[test]
    fn a_hard_wrapped_document_leaves_no_fragments_behind() {
        let lines = rationale_excerpt(WRAPPED, "rejected");
        assert_eq!(
            lines,
            vec![
                "Disposition: MAMBO-3-46 round-11 execution take 1 — REJECT (re-arm)".to_owned(),
                "Escalation: review-hold-exhaustion under the extended budget".to_owned(),
            ],
            "the reason survives, unwrapped; the machinery does not"
        );
        let rendered = lines.join("\n");
        // D12a: the tail of the skipped worktree bullet is skipped with it.
        assert!(
            !rendered.contains("base 858bbf9") && !rendered.contains(", base"),
            "a wrapped line's continuation belongs to that line: {rendered}"
        );
        // D12b: no emphasis markers reach the panel.
        assert!(
            !rendered.contains('*') && !rendered.contains('`'),
            "{rendered}"
        );
        // D12c: no identifier reaches it either, wherever it sat.
        assert!(
            !rendered.contains("01a255ff-6a34-7625-9317-16137f33acea"),
            "{rendered}"
        );
        // D12d: the ruling is a pill, not a line.
        assert!(!rendered.contains("Decision: reject"), "{rendered}");
    }

    /// (e) The head of the document the live store holds for run
    /// 01a255f4: an H1 whose subject is a request id, and a verdict
    /// sentence with a commit sha in an aside.
    const REDACTED_DOC: &str = "# Disposition: REJECT — request \
         01a255f4-af20-7cf1-9e0e-2a2b3c4d5e6f (MAMBO-3-46 round 8, \
         product-clarification)\n\n\
         ## Verdict\n\n\
         Reject this run; both clarification questions are answered by ticket\n\
         amendment (commit 858bbf9) and the ticket is resubmitted fresh at the\n\
         new pin.\n\n\
         ## Q1\n\n\
         The pin moves to the amended ticket.\n";

    #[test]
    fn an_identifier_costs_its_clause_not_the_line_that_carries_it() {
        assert_eq!(
            rationale_excerpt(REDACTED_DOC, "rejected"),
            vec![
                "Disposition: REJECT — MAMBO-3-46 round 8, product-clarification".to_owned(),
                "Verdict: Reject this run; both clarification questions are answered by ticket \
                 amendment and the ticket is resubmitted fresh at the new pin."
                    .to_owned(),
            ],
            "D13: the clause goes, the sentence stays, and no heading stands in for a title"
        );
    }

    #[test]
    fn redaction_removes_the_clause_and_tidies_after_itself() {
        // (i) An aside of machinery goes; the sentence closes over it.
        assert_eq!(
            redact_identifiers("answered by ticket amendment (commit 858bbf9) and resubmitted"),
            "answered by ticket amendment and resubmitted"
        );
        // An aside that says something stays, brackets and all.
        assert_eq!(
            redact_identifiers("REJECT (grant boundary reached)"),
            "REJECT (grant boundary reached)"
        );
        // (ii) A dash-delimited segment of machinery goes with its id.
        assert_eq!(
            redact_identifiers(
                "Disposition: REJECT — request 01a255f4-af20-7cf1-9e0e-2a2b3c4d5e6f"
            ),
            "Disposition: REJECT"
        );
        // (iii) The aside left holding the clause loses its brackets.
        assert_eq!(
            redact_identifiers(
                "Disposition: REJECT — request 01a255f4-af20-7cf1-9e0e-2a2b3c4d5e6f (round 8)"
            ),
            "Disposition: REJECT — round 8"
        );
        // An identifier that is the line's own subject survives
        // redaction, and the gate turns the line away instead.
        assert_eq!(
            reason_in("01a255f4-af20-7cf1-9e0e-2a2b3c4d5e6f", "rejected"),
            None
        );
        // Redaction that leaves a stub is not a reason either.
        assert_eq!(
            reason_in("Rebased — base 858bbf9", "rejected"),
            None,
            "two words left standing is a stub, not a reason"
        );
    }

    /// (f) The line that leaked live on run 01a256d0: a sentence that
    /// introduces a list the panel has no room to show.
    const LIST_INTRO_DOC: &str = "# Disposition: REJECT — MAMBO-3-46 round 11\n\n\
         ## Verdict\n\n\
         The final critique hold raised three defects, all substantive:\n\n\
         - the plan repairs the chain\n\
         - the audit is unscoped\n\
         - the budget is spent\n";

    /// (g) The line that leaked live on run 01a255ff: a quotation the
    /// clip cut in half.
    const QUOTED_DOC: &str = "# Disposition: REJECT — MAMBO-3-46 round 10\n\n\
         ## Verdict\n\n\
         Decision: REJECT. The seq-485 grant recorded its own boundary: \
         \"if these 2 loops fail, reject only; the pathology goes to the gap \
         ledger, and the ticket is re-pinned before any further execution is \
         armed against the same plan, which is what this disposition does.\"\n";

    #[test]
    fn a_cut_leaves_no_promise_the_panel_cannot_keep() {
        // D14a: the colon promised a list; the sentence states the
        // reason without it, and the panel never ends on a promise.
        let lines = rationale_excerpt(LIST_INTRO_DOC, "rejected");
        assert_eq!(
            lines[1],
            "Verdict: The final critique hold raised three defects, all substantive."
        );
        assert!(
            !lines.iter().any(|line| line.ends_with(':')),
            "a quoted line that ends at a colon promises what the panel does not show: {lines:?}"
        );
        // D14b: the clip fell inside the quotation, so the quotation
        // closes where the cut fell.
        let lines = rationale_excerpt(QUOTED_DOC, "rejected");
        for line in &lines {
            assert!(
                line.chars().filter(|ch| DOUBLE_QUOTES.contains(ch)).count() % 2 == 0,
                "a cut left a quotation hanging open: {line}"
            );
        }
        let reason = &lines[1];
        assert!(reason.contains("recorded its own boundary:"), "{reason}");
        assert!(
            reason.contains("if these 2 loops fail, reject only"),
            "the operator's own words are quoted, not summarised: {reason}"
        );
    }

    #[test]
    fn a_quotation_too_short_to_stand_goes_with_its_opening_mark() {
        // Closing a two-word fragment would invent a quotation; the cut
        // moves back instead, and says that it was cut.
        assert_eq!(
            balance_quotes("The grant recorded its own boundary: \"if these"),
            "The grant recorded its own boundary…"
        );
        // A quotation with words enough to stand is closed at the cut.
        assert_eq!(
            balance_quotes("The grant said \"reject only, every time"),
            "The grant said \"reject only, every time\""
        );
        // A balanced line is left exactly as the author wrote it.
        assert_eq!(
            balance_quotes("The grant said \"reject only\" and meant it"),
            "The grant said \"reject only\" and meant it"
        );
        // D14a applies to the settled line, whatever path reached it.
        assert_eq!(
            settle_cut("three defects, all substantive:"),
            "three defects, all substantive."
        );
    }

    #[test]
    fn the_shaper_keeps_words_and_drops_machinery() {
        // D12b: emphasis goes, an identifier's underscores stay.
        assert_eq!(
            strip_emphasis("**Escalation:** the `evidence_records` _row_"),
            "Escalation: the evidence_records row"
        );
        // D12c: identifiers, by shape rather than by label.
        assert!(is_identifier("01a255ff-6a34-7625-9317-16137f33acea"));
        assert!(is_identifier("858bbf9"));
        assert!(is_identifier("sha256:abc"));
        assert!(!is_identifier("effaced"), "a word of hex letters is a word");
        assert!(!is_identifier("1234567"), "a plain number is a number");
        assert!(names_an_identifier("re-armed from gen 1 (base 858bbf9)"));
        assert!(!names_an_identifier("the review gate held three times"));
        // D12d: a bare echo says nothing the pill has not said.
        assert_eq!(reason_in("Decision: reject", "rejected"), None);
        assert_eq!(reason_in("Verdict: REJECTED.", "rejected"), None);
        // A label with nothing after it is not a reason.
        assert_eq!(reason_in("Findings:", "rejected"), None);
        assert_eq!(reason_in("Verdict", "rejected"), None);
        // An echo with substance keeps every word it was written with.
        assert_eq!(
            reason_in("reject — the plan repairs the chain", "rejected"),
            Some("reject — the plan repairs the chain".to_owned())
        );
    }

    #[test]
    fn a_quote_stops_at_a_sentence_and_says_when_it_could_not() {
        // The first sentence is taken whole, and the rest is left.
        let doc = "# Disposition: MAMBO-3-46 — REJECT (re-arm)\n\n\
             The gate held three times. The fix never landed.\n";
        assert_eq!(
            rationale_excerpt(doc, "rejected"),
            vec![
                "Disposition: MAMBO-3-46 — REJECT (re-arm)".to_owned(),
                "The gate held three times.".to_owned()
            ]
        );
        // A sentence too long for the panel is cut at a word, marked.
        let long = format!(
            "# Disposition: MAMBO-3-46 — REJECT\n\n{}end\n",
            "word ".repeat(80)
        );
        let lines = rationale_excerpt(&long, "rejected");
        assert_eq!(lines.len(), 2);
        let reason = &lines[1];
        assert!(reason.ends_with('…'), "{reason}");
        assert!(reason.chars().count() <= RATIONALE_CHARS + 1, "{reason}");
        // A cut that lands on a sentence end is not an ellipsis.
        let two = format!(
            "# Disposition: MAMBO-3-46 — REJECT\n\n{}done; {}\n",
            "word ".repeat(30),
            "tail ".repeat(40)
        );
        let lines = rationale_excerpt(&two, "rejected");
        assert!(lines[1].ends_with("done;"), "{}", lines[1]);
    }

    #[test]
    fn a_defect_that_ends_at_its_colon_does_not_read_as_a_fault() {
        let preview = row_preview(&PreviewFacts {
            state: "yourmove",
            label: "Escalated",
            sub_status: "fix",
            escalation: Some(PreviewEscalation {
                gate: "fix",
                iterations: 1,
                defects: &["stage-failure (Tooling): agent exited with 137:".to_owned()],
                ruling: "",
            }),
            ..preview_facts()
        });
        assert_eq!(
            preview.defects,
            vec!["stage-failure (Tooling): agent exited with 137".to_owned()]
        );
    }

    #[test]
    fn an_unrecorded_fact_is_a_dash_not_a_guess() {
        let preview = row_preview(&PreviewFacts {
            state: "terminal",
            label: "Rejected",
            sub_status: "rejected",
            outcome_status: "rejected",
            disposed: true,
            ..preview_facts()
        });
        for fact in &preview.facts {
            assert_eq!(fact.value, "—", "{} was invented", fact.label);
        }
    }

    #[test]
    fn a_working_preview_states_the_stage_the_spend_and_the_silence() {
        let preview = row_preview(&PreviewFacts {
            stage_note: "in critique for 12m",
            active_stage: "critique · 2/4 · 1 hold",
            cost: "$1.57",
            stalled: true,
            silent_for: "26h",
            ..preview_facts()
        });
        assert_eq!(preview.kind, "working");
        assert_eq!(preview.title, "Working — in critique for 12m");
        let facts: Vec<(&str, &str)> = preview
            .facts
            .iter()
            .map(|fact| (fact.label, fact.value.as_str()))
            .collect();
        assert_eq!(
            facts,
            vec![
                ("stage", "critique · 2/4 · 1 hold"),
                ("spend", "$1.57"),
                ("liveness", "stalled — silent 26h"),
            ]
        );
        assert!(
            preview.defects.is_empty() && preview.command.is_empty(),
            "a moving run owes no defect list and no disposition verb"
        );
    }

    #[test]
    fn a_preview_opens_on_the_row_state_word() {
        let preview = row_preview(&PreviewFacts {
            state: "yourmove",
            label: "Ratification",
            sub_status: "converged",
            stage_note: "",
            ..preview_facts()
        });
        assert_eq!(
            preview.title, "Ratification — converged",
            "the panel never calls a ratifying run `Working` while the row calls it `Ratification`"
        );
    }
}
