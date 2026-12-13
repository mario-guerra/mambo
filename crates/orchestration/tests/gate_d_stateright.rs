//! MAMBO-3-61 — implementation-level model check of the Gate-D
//! decomposition machine (`orchestration::decomposition`), with Stateright.
//!
//! This is the second layer of the layered verification the operator
//! directed on 2026-12-08. MAMBO-3-54 model-checked the *design*
//! (`specs/tla/GateD.tla`, eight safety invariants after MAMBO-3-65
//! added `MixedHistoryTerminalsDurable`, plus `Termination`,
//! 80 distinct states at `specs/tla/GateD.cfg`'s bounds); the link from
//! that abstraction to the Rust was `specs/tla/REFINEMENT.md`, a prose map
//! that nothing mechanically enforced. This module closes the gap: the
//! state it explores is produced *only* by the production
//! `DecompositionMachine`, driven through its public API, so a behavioral
//! change in `crates/orchestration/src/decomposition.rs` fails
//! `cargo test --workspace` immediately.
//!
//! Audit contract (AC1): the transition function (`Model::next_state`)
//! contains no transition logic of its own — no `match` over stage names,
//! no shadow machine. It replays the journal into a fresh production
//! machine, hands it one stage response through `apply_response`, and
//! *reads back* `next_stage()` (and, at a terminal, the envelope that
//! `finish()` assembles and independently validates). The only stage-name
//! conditionals in this file are in the response *fixtures* (§ "stage
//! response alphabet"): the shapes the production stage runner hands the
//! machine, which are inputs to the machine, not transitions of it.
//!
//! Measured exploration (Apple M-series, debug profile, 2026-12-08):
//! 80 distinct states, depth 12, in 72 ms on a cold run and ~12 ms warm —
//! three orders of magnitude inside the ticket's single-digit-second
//! budget, so the check runs un-ignored in the default `cargo test
//! --workspace` tier. The measurement is printed by the test itself
//! (`cargo test -p orchestration --test gate_d_stateright -- --nocapture`).

use chrono::Utc;
use contracts::{
    Accounting, ModelInvocation, OutcomeStatus, ProgramRequestEnvelope, RiskTier, StageKind,
    StageName, StageRecord, StageVerdict, VerdictKind,
};
use orchestration::decomposition::{
    ARCHITECTURE_SPEC_ARTIFACT, DECOMPOSITION_LINT_GATE, DECOMPOSITION_TREE_ARTIFACT,
    DecompositionMachine, DecompositionRequest, DecompositionStageExecutionRequest,
    DecompositionStageExecutionResponse, DecompositionStageExecutionResult, GATE_D_MACHINE_GATE,
    GATE_D_VIOLATIONS_ARTIFACT, SelfLintExhaustion, decomposition_fallback_failed_stage,
};
use orchestration::workflow::TrustedRuntimeConfig;
use stateright::{Checker, Model, Property};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;
use uuid::Uuid;

/// `GateD.cfg`'s `CONSTANT MaxCritiqueLoops = 3`, which at implementation
/// level is the critique stage contract's `max_loops`.
const MAX_CRITIQUE_LOOPS: u8 = 3;

const TICKETS: &str = StageName::Tickets.as_str();
const CRITIQUE: &str = StageName::Critique.as_str();
const REVISE: &str = StageName::Revise.as_str();

// ---------------------------------------------------------------------
// Model state — the mirror of GateD.tla's state variables.
// ---------------------------------------------------------------------

/// `GateD.tla`'s record `Classes`: how the terminal validator's
/// `tickets_gate_d_state` later reads an applied response.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Class {
    /// A completed non-Tickets, non-Critique stage.
    Ok,
    /// A completed critique with a GO verdict.
    Go,
    /// A completed critique with a HOLD verdict.
    Hold,
    /// A Gate-D pass: empty defects, the validated tree-index digest
    /// recorded first.
    Pass,
    /// A Gate-D failure: canonical defects, the exact `[tree, violations]`
    /// artifact pair.
    Fail,
    /// A self-lint-exhausted Tickets response (empty recorded artifacts).
    Exhausted,
    /// An encoding `decode_gate_d_outcome` refuses (here: the stale
    /// `gate-d-violations.v1` key with empty defects, one of the `Err`
    /// branches `REFINEMENT.md` enumerates). Never appended by the
    /// machine, so it never appears in a journal.
    Malformed,
    /// A transport-failed stage (`apply_response`'s `Failed` branch).
    Failed,
}

/// One applied response, mirroring `GateD.tla`'s `Rec(name, cls)`. The
/// `stage` is not chosen by the model: it is read from the production
/// machine's own `stage_request()`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Record {
    stage: &'static str,
    class: Class,
}

/// Mirrors `GateD.tla`'s `phase`, observed through the public API:
/// `Awaiting` is `next_stage()`'s answer (the Rust `Phase` enum's
/// non-terminal arms), `Terminal` is `next_stage() == None`, and
/// `Rejected`/`Done` are the spec's two model extensions.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Phase {
    Awaiting(&'static str),
    Terminal,
    /// `apply_response` returned `Err`: the workflow aborts, no envelope.
    Rejected,
    /// `finish()` has run.
    Done,
}

/// What `finish()` reported — `GateD.tla`'s `outcome` and `accepted`,
/// as far as the public API exposes them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Terminal {
    /// `finish()` returned `Ok`: the terminal envelope passed
    /// `validate_terminal_decomposition_envelope`, and this is the
    /// outcome it carries.
    Accepted {
        status: &'static str,
        gate: Option<String>,
    },
    /// `finish()` returned `Err`: the independent terminal validator
    /// refused the envelope (fail closed — the run aborts with a
    /// `PlanningError` instead of recording a terminal envelope). The
    /// machine's `outcome` is not observable through the public API on
    /// this path, so the refusal reason stands in for it.
    Refused(String),
}

impl Terminal {
    /// The outcome of an accepted terminal envelope, as `(status, gate)`.
    /// `None` for a refused one — `finish()` returned `Err`, so the
    /// machine's outcome never became observable.
    fn accepted(&self) -> Option<(&str, Option<&str>)> {
        match self {
            Self::Accepted { status, gate } => Some((status, gate.as_deref())),
            Self::Refused(_) => None,
        }
    }
}

/// The explored state. Every field is either chosen by the action
/// alphabet (`journal`'s classes) or read back from the production
/// machine (`journal`'s stage names, `phase`, `terminal`).
///
/// Parity note (AC4): `GateD.tla` additionally carries `outcome`,
/// `critiqueHolds` and `gateDRetryRequested` as separate variables. In the
/// landed machine all three are pure functions of (`phase`, `stages`) —
/// the retry flag is reconstructed by replaying the journal (MAMBO-3-46
/// §0.11), the hold count is the number of HOLD records, and the outcome
/// is fixed by the terminal's Tickets history — so folding them in
/// splits no state and the distinct-state counts of the two layers are
/// identical rather than merely proportional. Payloads (digests,
/// timestamps, spend, risk) are folded away exactly as the spec's
/// "deliberate abstractions" section records.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct GateDState {
    journal: Vec<Record>,
    phase: Phase,
    terminal: Option<Terminal>,
}

/// The model's alphabet: hand the machine one stage response, or finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Respond(Class),
    Finish,
}

// ---------------------------------------------------------------------
// Stage response alphabet — fixtures, not transitions.
//
// These build the response shapes the production stage runner hands the
// machine (`execute_*_stage` + `transform_tickets_response`). They are
// the model's *inputs*; no state transition is decided here.
// ---------------------------------------------------------------------

/// Which response shapes a requested stage can produce — `GateD.tla`'s
/// per-phase action preconditions. Transport failure is possible at every
/// stage (`ApplyStageFailed`).
fn response_alphabet(stage: &str) -> &'static [Class] {
    if stage == TICKETS {
        &[
            Class::Pass,
            Class::Fail,
            Class::Exhausted,
            Class::Malformed,
            Class::Failed,
        ]
    } else if stage == CRITIQUE {
        &[Class::Go, Class::Hold, Class::Failed]
    } else {
        &[Class::Ok, Class::Failed]
    }
}

fn digest(seed: u8) -> String {
    format!("sha256:{}", format!("{seed:02x}").repeat(32))
}

/// The single canonical (sorted, deduplicated) Gate-D finding the modeled
/// failure encoding carries.
fn violations() -> Vec<String> {
    vec!["GATE D: a recorded ticket member is absent from the store".to_owned()]
}

fn stage_record(request: &DecompositionStageExecutionRequest, class: Class) -> StageRecord {
    let deterministic =
        request.name == StageName::IntakeClassify || request.name == StageName::ContextSnapshot;
    let kind = if deterministic {
        StageKind::Deterministic
    } else {
        StageKind::Probabilistic
    };
    let verdict_kind = if request.name == StageName::Critique {
        VerdictKind::GoHold
    } else {
        VerdictKind::ReportOnly
    };
    let verdict = if class == Class::Go {
        StageVerdict::Go
    } else if class == Class::Hold {
        StageVerdict::Hold
    } else {
        StageVerdict::Report
    };
    let at = Utc::now();
    StageRecord {
        stage_id: Uuid::parse_str("01900000-0000-7000-8000-000000000361").expect("fixture uuid"),
        name: request.name,
        kind,
        verdict_kind,
        verdict,
        defects: if class == Class::Hold {
            Some(vec!["DEFECT: the spec lacks a data-flow story".to_owned()])
        } else if class == Class::Fail {
            Some(violations())
        } else {
            None
        },
        started_at: at,
        ended_at: at,
        attempts: 1,
        format_repairs: None,
        execution_plane: None,
        artifacts: Some(vec![digest(0xaa)]),
        pre_invocation_failure: None,
        // Probabilistic stages must record their model invocation (frozen
        // evidence invariant shared with the planning workflow).
        model_invocations: (kind == StageKind::Probabilistic).then(|| {
            vec![ModelInvocation {
                provider: "fixture".to_owned(),
                model: "scripted".to_owned(),
                input_tokens: 10,
                cached_input_tokens: None,
                output_tokens: 10,
                cost_usd: Some(0.25),
                accounting: Accounting::GatewayMetered,
                imputation_method: None,
            }]
        }),
    }
}

/// Builds the response for `class` against the stage the machine just
/// requested. Artifact maps carry forward the running map the machine
/// handed out in `request.artifacts`, exactly as every `execute_*_stage`
/// returns its own (augmented) copy.
fn response(
    request: &DecompositionStageExecutionRequest,
    class: Class,
) -> DecompositionStageExecutionResponse {
    if class == Class::Failed {
        // The production failed-stage builder (the contract-free fallback
        // `run_decomposition_local` uses when a stage dispatch fails).
        return DecompositionStageExecutionResponse::Failed(decomposition_fallback_failed_stage(
            request,
            "modeled transport failure".to_owned(),
        ));
    }

    let mut record = stage_record(request, class);
    let mut artifacts = request.artifacts.clone();
    let mut self_lint_exhaustion = None;

    if request.name == StageName::IntakeClassify {
        artifacts.insert("program-request.v0".to_owned(), digest(0x01));
        artifacts.insert("prd.v1".to_owned(), request.prd_ref.clone());
        artifacts.insert("happy-gate.v1".to_owned(), digest(0x0e));
    } else if request.name == StageName::ContextSnapshot {
        artifacts.insert("repomap.v2".to_owned(), digest(0x02));
        artifacts.insert("source-context.v1".to_owned(), digest(0x03));
    } else if request.name == StageName::Architect || request.name == StageName::Revise {
        artifacts.insert("plan.v1".to_owned(), digest(0x04));
        artifacts.insert(ARCHITECTURE_SPEC_ARTIFACT.to_owned(), digest(0x04));
    } else if request.name == StageName::Tickets {
        tickets_encoding(
            class,
            &mut artifacts,
            &mut record,
            &mut self_lint_exhaustion,
        );
    }

    DecompositionStageExecutionResponse::Completed(Box::new(DecompositionStageExecutionResult {
        record,
        artifacts,
        policy_decision: None,
        classified_risk: (request.name == StageName::IntakeClassify).then_some(RiskTier::T1),
        route_on_hold: (class == Class::Hold).then_some(StageName::Revise),
        max_loops: (request.name == StageName::Critique).then_some(MAX_CRITIQUE_LOOPS),
        self_lint_exhaustion,
    }))
}

/// The four Tickets response encodings, written exactly as
/// `transform_tickets_response` (and the self-lint exhaustion branch of
/// `execute_tickets_stage`) encode them — `decode_gate_d_outcome` is the
/// strict reader this fixture must satisfy, and it is production code.
fn tickets_encoding(
    class: Class,
    artifacts: &mut BTreeMap<String, String>,
    record: &mut StageRecord,
    self_lint_exhaustion: &mut Option<SelfLintExhaustion>,
) {
    let tree_ref = digest(0x06);
    // The violations reference is the real repository digest of the
    // canonical JSON encoding of the defects array, exactly as
    // `transform_tickets_response`'s `put_json(&findings)` computes it —
    // never a placeholder sentinel.
    let violations_ref =
        artifact_store::digest(&serde_json::to_vec(&violations()).expect("violations serialize"));
    if class == Class::Exhausted {
        // Nothing refusable is emitted, so the record carries no
        // artifacts; `tickets_gate_d_state` reads this as "no Gate-D
        // state at all".
        record.artifacts = Some(Vec::new());
        *self_lint_exhaustion = Some(SelfLintExhaustion {
            iterations: 3,
            defects: vec!["TKT001: the emitted tree does not lint clean".to_owned()],
        });
    } else if class == Class::Fail {
        artifacts.insert(DECOMPOSITION_TREE_ARTIFACT.to_owned(), tree_ref.clone());
        artifacts.insert(
            GATE_D_VIOLATIONS_ARTIFACT.to_owned(),
            violations_ref.clone(),
        );
        record.artifacts = Some(vec![tree_ref, violations_ref]);
    } else if class == Class::Pass {
        // A passing (re)emission consumes and removes the persisted
        // violation reference from its own copy of the artifact map, and
        // that removal must stick.
        artifacts.remove(GATE_D_VIOLATIONS_ARTIFACT);
        artifacts.insert("tickets.v1".to_owned(), tree_ref.clone());
        artifacts.insert(DECOMPOSITION_TREE_ARTIFACT.to_owned(), tree_ref.clone());
        record.artifacts = Some(vec![tree_ref]);
    } else {
        // Malformed: a stale `gate-d-violations.v1` key left behind by a
        // bypassed transformer with `StageRecord.defects` left empty —
        // decodes to neither variant, so `apply` refuses it before any
        // record is appended.
        artifacts.insert(DECOMPOSITION_TREE_ARTIFACT.to_owned(), tree_ref.clone());
        artifacts.insert(GATE_D_VIOLATIONS_ARTIFACT.to_owned(), violations_ref);
        record.artifacts = Some(vec![tree_ref]);
    }
}

// ---------------------------------------------------------------------
// Journal projections used by the properties (read-only; the production
// machine owns every transition).
// ---------------------------------------------------------------------

fn tickets_history(journal: &[Record]) -> Vec<Class> {
    journal
        .iter()
        .filter(|entry| entry.stage == TICKETS)
        .map(|entry| entry.class)
        .collect()
}

/// `GateD.tla`'s `FirstTicketsRuleOK` — mirrors
/// `validate_terminal_decomposition_envelope`'s "the *first* tickets
/// stage must immediately follow critique GO" (ADR-0012: no standalone
/// human gate).
fn first_tickets_rule_ok(journal: &[Record]) -> bool {
    journal
        .iter()
        .position(|entry| entry.stage == TICKETS)
        .is_none_or(|first| {
            first > 0
                && journal[first - 1].stage == CRITIQUE
                && journal[first - 1].class == Class::Go
        })
}

/// `GateD.tla`'s `ReviseRuleOK` — the same function's "revise must be
/// followed by critique".
fn revise_rule_ok(journal: &[Record]) -> bool {
    journal.iter().enumerate().all(|(index, entry)| {
        entry.stage != REVISE
            || journal
                .get(index + 1)
                .is_some_and(|next| next.stage == CRITIQUE)
    })
}

/// `GateD.tla`'s `GateDTableRow`: the MAMBO-3-46 §0.10 topology table as
/// superseded by MAMBO-3-65 §2.1, encoded declaratively over the Tickets
/// class history and deliberately independent of the operational
/// `validate_gate_d_topology` it is cross-checked against by
/// `topology_table_checked`. The outcome conjunct of each row is
/// discharged separately by `machine_terminal_table`, so this encoding
/// keys on the history alone.
fn gate_d_table_row(history: &[Class]) -> bool {
    matches!(
        history,
        []                                     // no tickets record
            | [Class::Pass]                    // pass -> Pending
            | [Class::Fail, Class::Pass]       // round-11 row: fail -> retry-pass -> Pending
            | [Class::Fail, Class::Fail]       // fail -> retry-fail -> Escalated
            | [Class::Exhausted]               // lone self-lint exhaustion
            | [Class::Failed]                  // lone failed tickets stage (abandoned run)
            // MAMBO-3-65 §2.1: the two mixed histories, each now durably
            // recorded with the terminal the machine already computed for
            // it instead of refused by `finish()`.
            | [Class::Fail, Class::Exhausted]  // fail -> retry-exhausted -> Escalated at lint
            | [Class::Fail, Class::Failed] // fail -> retry-failed -> Abandoned
    )
}

/// `GateD.tla`'s `DeclarativeAccepts`.
fn declarative_accepts(journal: &[Record]) -> bool {
    first_tickets_rule_ok(journal)
        && revise_rule_ok(journal)
        && gate_d_table_row(&tickets_history(journal))
}

/// The outcome a §0.10 row specifies.
#[derive(Debug, PartialEq, Eq)]
enum Expected {
    Pending,
    Abandoned,
    Escalated(&'static str),
    /// `th = <<>>`: a run that never recorded a Tickets response is either
    /// abandoned at the failed stage or escalated at the critique gate.
    AbandonedOrCritiqueEscalation,
}

impl Expected {
    fn matches(&self, status: &str, gate: Option<&str>) -> bool {
        match self {
            Self::Pending => status == OutcomeStatus::Pending.as_str() && gate.is_none(),
            Self::Abandoned => status == OutcomeStatus::Abandoned.as_str() && gate.is_none(),
            Self::Escalated(expected) => {
                status == OutcomeStatus::Escalated.as_str() && gate == Some(*expected)
            }
            Self::AbandonedOrCritiqueEscalation => {
                (status == OutcomeStatus::Abandoned.as_str() && gate.is_none())
                    || (status == OutcomeStatus::Escalated.as_str() && gate == Some(CRITIQUE))
            }
        }
    }
}

/// `GateD.tla`'s `MachineTerminalTable`: the machine-side MAMBO-3-46
/// §0.10 terminal-topology table (as superseded by MAMBO-3-65 §2.1),
/// row for row. `None` means "no row covers this Tickets history", which
/// is itself a violation — the machine reached a terminal the frozen
/// table does not describe.
///
/// This table is AC2's mutation target: changing one expected terminal
/// here must make the checker report a counterexample trace.
fn machine_terminal_row(history: &[Class]) -> Option<Expected> {
    Some(match history {
        [] => Expected::AbandonedOrCritiqueEscalation,
        [Class::Pass] => Expected::Pending,
        // Round-11 row (the critique's genuine catch): a Gate-D failure
        // followed by a passing retry parks at awaiting-ratification.
        [Class::Fail, Class::Pass] => Expected::Pending,
        [Class::Fail, Class::Fail] => Expected::Escalated(GATE_D_MACHINE_GATE),
        // MAMBO-3-65 §2.1 made the two mixed rows durable: the terminal
        // the machine computes here is now recorded, not refused.
        [Class::Exhausted] | [Class::Fail, Class::Exhausted] => {
            Expected::Escalated(DECOMPOSITION_LINT_GATE)
        }
        [Class::Failed] | [Class::Fail, Class::Failed] => Expected::Abandoned,
        _ => return None,
    })
}

// ---------------------------------------------------------------------
// The model.
// ---------------------------------------------------------------------

struct GateDModel {
    runtime: TrustedRuntimeConfig,
    program: ProgramRequestEnvelope,
    prd_ref: String,
}

impl GateDModel {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        Self {
            runtime: TrustedRuntimeConfig {
                checkout_root: root.clone(),
                repository_root: root.clone(),
                contract_root: root.join("contracts/stages"),
                artifact_database_url: String::new(),
                local_publish_repository: None,
            },
            program: serde_json::from_value(serde_json::json!({
                "schema_version": "program-request.v0",
                "id": "01900000-0000-7000-8000-000000000361",
                "created_at": "2026-12-08T12:00:00Z",
                "type": "program",
                "requester": {"principal": "operator", "kind": "human"},
                "purpose": "Produce a PRD",
                "targets": [{"repo": "fixture/repo", "ref": "HEAD", "paths": ["docs/epics/epic.md"]}],
                "outcome": "A ratified PRD",
                "risk": {"tier": "T1", "reversibility": "reversible"},
                "authority": {"max_credential_ttl_seconds": 300},
                "budgets": {"wall_time_seconds": 3600, "cost_usd": 40.0},
                "execution_profile": {"plane_requirements": ["linux-container"]},
                "rollout_profile": "plan-only"
            }))
            .expect("typed program envelope"),
            prd_ref: digest(0x0d),
        }
    }

    /// Reconstructs the production machine for a state by replaying its
    /// journal through `apply_response`, exactly as Restate replay
    /// re-applies recorded responses (MAMBO-3-46 §0.11). The machine is
    /// the only thing that computes a transition here.
    fn replay(&self, journal: &[Record]) -> DecompositionMachine {
        let mut machine = DecompositionMachine::new(
            DecompositionRequest {
                request: self.program.clone(),
                target_refs: vec![
                    "fixture/repo@0123456789abcdef0123456789abcdef01234567".to_owned(),
                ],
                checkout_ref: "fixture".to_owned(),
                context_budget_bytes: 1_000_000,
                prd_ref: self.prd_ref.clone(),
                prior_model_spend_usd: 0.0,
                rejection_note: None,
            },
            &self.runtime,
        )
        .expect("decomposition machine");
        for entry in journal {
            let request = machine
                .stage_request()
                .expect("a journaled response has a requested stage");
            machine
                .apply_response(response(&request, entry.class))
                .expect("the machine accepted this journal when the state was first reached");
        }
        machine
    }
}

impl Model for GateDModel {
    type State = GateDState;
    type Action = Action;

    fn init_states(&self) -> Vec<Self::State> {
        let machine = self.replay(&[]);
        vec![GateDState {
            journal: Vec::new(),
            phase: observe(&machine),
            terminal: None,
        }]
    }

    fn actions(&self, state: &Self::State, actions: &mut Vec<Self::Action>) {
        match &state.phase {
            Phase::Awaiting(stage) => actions.extend(
                response_alphabet(stage)
                    .iter()
                    .copied()
                    .map(Action::Respond),
            ),
            Phase::Terminal => actions.push(Action::Finish),
            // Sinks. `GateD.tla` self-loops here only to keep TLC from
            // reporting a deadlock; the self-loop generates no state.
            Phase::Rejected | Phase::Done => {}
        }
    }

    fn next_state(&self, last_state: &Self::State, action: Self::Action) -> Option<Self::State> {
        let mut machine = self.replay(&last_state.journal);
        match action {
            Action::Finish => Some(GateDState {
                journal: last_state.journal.clone(),
                phase: Phase::Done,
                // `finish()` assembles the terminal envelope and runs the
                // independent terminal validator; an `Err` is the
                // fail-closed refusal (no envelope is ever recorded).
                terminal: Some(match machine.finish() {
                    Ok(envelope) => Terminal::Accepted {
                        status: envelope.outcome.status.as_str(),
                        gate: envelope
                            .outcome
                            .escalation
                            .as_ref()
                            .map(|escalation| escalation.gate.clone()),
                    },
                    Err(error) => Terminal::Refused(error.to_string()),
                }),
            }),
            Action::Respond(class) => {
                let request = machine.stage_request()?;
                let stage = request.name.as_str();
                if machine.apply_response(response(&request, class)).is_err() {
                    // Refused before any record was appended: the run
                    // aborts with no envelope.
                    return Some(GateDState {
                        journal: last_state.journal.clone(),
                        phase: Phase::Rejected,
                        terminal: None,
                    });
                }
                let mut journal = last_state.journal.clone();
                journal.push(Record { stage, class });
                Some(GateDState {
                    journal,
                    phase: observe(&machine),
                    terminal: None,
                })
            }
        }
    }

    fn properties(&self) -> Vec<Property<Self>> {
        vec![
            // GateD.tla `TypeOK`. The Rust type system discharges most of
            // it statically; what remains checkable is the shape of what
            // the machine produced — every journaled record is a response
            // its own stage can emit, the critique loop never exceeds the
            // contract's `max_loops` (MAMBO-3-46 critique arm), and every
            // accepted envelope's outcome is one of the six the
            // decomposition workflow can write (`Outcomes`).
            Property::always("type_ok", |_, state: &GateDState| {
                state
                    .journal
                    .iter()
                    .all(|entry| response_alphabet(entry.stage).contains(&entry.class))
                    && u8::try_from(
                        state
                            .journal
                            .iter()
                            .filter(|entry| entry.class == Class::Hold)
                            .count(),
                    )
                    .is_ok_and(|holds| holds <= MAX_CRITIQUE_LOOPS)
                    && state
                        .terminal
                        .as_ref()
                        .and_then(Terminal::accepted)
                        .is_none_or(|(status, gate)| {
                            [
                                OutcomeStatus::Pending.as_str(),
                                OutcomeStatus::Abandoned.as_str(),
                                OutcomeStatus::Escalated.as_str(),
                            ]
                            .contains(&status)
                                && gate.is_none_or(|gate| {
                                    [CRITIQUE, DECOMPOSITION_LINT_GATE, GATE_D_MACHINE_GATE]
                                        .contains(&gate)
                                })
                        })
            }),
            // GateD.tla `PendingOnlyFromWellFormedPass` (ADR-0012 §5): no
            // corrupted or noncanonical Gate-D outcome ever reaches the
            // parked awaiting-ratification terminal. Implementation-level
            // reading: the outcome is observable only through an accepted
            // envelope, which is precisely the one that reaches the
            // ratification queue.
            Property::always(
                "pending_only_from_well_formed_pass",
                |_, state: &GateDState| {
                    state
                        .terminal
                        .as_ref()
                        .and_then(Terminal::accepted)
                        .is_none_or(|(status, _)| {
                            status != OutcomeStatus::Pending.as_str()
                                || matches!(
                                    tickets_history(&state.journal).as_slice(),
                                    [Class::Pass] | [Class::Fail, Class::Pass]
                                )
                        })
                },
            ),
            // GateD.tla `RejectedRunsYieldNoOutcome`: a refused Gate-D
            // encoding errors out of `apply` *before* `self.stages.push`,
            // so no record is appended anywhere, and the aborted run never
            // reaches `finish()` — no outcome, no envelope.
            Property::always("rejected_runs_yield_no_outcome", |_, state: &GateDState| {
                !state
                    .journal
                    .iter()
                    .any(|entry| entry.class == Class::Malformed)
                    && (state.phase != Phase::Rejected || state.terminal.is_none())
            }),
            // GateD.tla `SingleRetry` (MAMBO-3-46 §0.11): at most one
            // durable retry per failure. Implementation-level reading of
            // `gate_d_retry_requested`: the machine re-requests Tickets
            // exactly when the replayed history is a single Gate-D
            // failure, and never a third time.
            Property::always("single_retry", |_, state: &GateDState| {
                let history = tickets_history(&state.journal);
                history.len() <= 2
                    && (state.phase != Phase::Awaiting(TICKETS)
                        || history.is_empty()
                        || history == [Class::Fail])
            }),
            // GateD.tla `EscalationRequiresCompletedRetry` — the §0.10
            // round-9 ruling: a `gate-d-machine` escalation exists only
            // behind two adjacent Gate-D failures.
            Property::always(
                "escalation_requires_completed_retry",
                |_, state: &GateDState| {
                    state
                        .terminal
                        .as_ref()
                        .and_then(Terminal::accepted)
                        .is_none_or(|(_, gate)| {
                            gate != Some(GATE_D_MACHINE_GATE)
                                || tickets_history(&state.journal) == [Class::Fail, Class::Fail]
                        })
                },
            ),
            // GateD.tla `MachineTerminalTable`: every terminal the machine
            // produces pairs its Tickets history with exactly the outcome
            // the MAMBO-3-46 §0.10 table specifies.
            //
            // Abstraction difference from the design layer (AC4): a
            // refused terminal's `outcome` is not reachable through the
            // public API — `finish()` returns `Err` and consumes the
            // machine without yielding an envelope — so for those rows
            // this property checks that the history is a table row at all,
            // and `topology_table_checked` below checks that the refusal
            // itself is the specified behavior. Since MAMBO-3-65 §2.1 made
            // the two mixed-history terminals durable, no machine-reachable
            // terminal is refused any more, so every row's outcome is in
            // fact checked; the weaker clause is kept for the fail-closed
            // histories the validator still refuses but the machine cannot
            // reach (e.g. ⟨exhausted, pass⟩).
            Property::always("machine_terminal_table", |_, state: &GateDState| {
                let Some(terminal) = state.terminal.as_ref() else {
                    return true;
                };
                let Some(row) = machine_terminal_row(&tickets_history(&state.journal)) else {
                    return false;
                };
                terminal
                    .accepted()
                    .is_none_or(|(status, gate)| row.matches(status, gate))
            }),
            // GateD.tla `TopologyTableChecked`: the independent terminal
            // validator (`validate_terminal_decomposition_envelope` +
            // `validate_gate_d_topology` + `tickets_gate_d_state`) accepts
            // exactly the declaratively encoded §0.10 table — every
            // allowed history is accepted, every disallowed one is refused
            // fail-closed.
            Property::always("topology_table_checked", |_, state: &GateDState| {
                state.terminal.as_ref().is_none_or(|terminal| {
                    terminal.accepted().is_some() == declarative_accepts(&state.journal)
                })
            }),
            // GateD.tla `MixedHistoryTerminalsDurable` (MAMBO-3-65 §2.1,
            // registered in GateD.cfg): the two mixed histories the
            // machine can reach — a Gate-D failure followed by a
            // self-lint-exhausted retry, and one followed by a failed
            // (transport-level) retry — finish ACCEPTED, so the evidence
            // chain carries the terminal the machine computed instead of
            // a no-envelope abort. Implementation-level reading: at a
            // `Done` phase with either history, `finish()` returned the
            // envelope rather than `Err` (MAMBO-3-54 §8's audit blind
            // spot, closed).
            Property::always(
                "mixed_history_terminals_durable",
                |_, state: &GateDState| {
                    state.phase != Phase::Done
                        || !matches!(
                            tickets_history(&state.journal).as_slice(),
                            [Class::Fail, Class::Exhausted] | [Class::Fail, Class::Failed]
                        )
                        || state
                            .terminal
                            .as_ref()
                            .is_some_and(|terminal| terminal.accepted().is_some())
                },
            ),
            // GateD.tla `Termination` (PROPERTY in GateD.cfg, liveness
            // under weak fairness). Bounded-alphabet reading: every
            // maximal path reaches a terminal (`finish()` ran) or the
            // fail-closed rejection of a malformed encoding.
            Property::eventually("termination", |_, state: &GateDState| {
                matches!(state.phase, Phase::Done | Phase::Rejected)
            }),
            // AC3 / `GateD_round11.cfg`'s positive check: the round-11
            // near-miss path fail -> retry-pass -> Pending is reachable
            // AND accepted by the terminal validator. The round-11
            // critique's genuine catch was a topology rule that
            // over-rejected exactly this path.
            Property::sometimes(
                "round_eleven_retry_pass_reaches_pending",
                |_, state: &GateDState| {
                    state
                        .terminal
                        .as_ref()
                        .and_then(Terminal::accepted)
                        .is_some_and(|(status, gate)| {
                            status == OutcomeStatus::Pending.as_str()
                                && gate.is_none()
                                && tickets_history(&state.journal) == [Class::Fail, Class::Pass]
                        })
                },
            ),
        ]
    }
}

/// Reads `GateD.tla`'s `phase` back out of the production machine.
fn observe(machine: &DecompositionMachine) -> Phase {
    machine
        .next_stage()
        .map_or(Phase::Terminal, |stage| Phase::Awaiting(stage.as_str()))
}

/// MAMBO-3-61: the whole Gate-D machine, explored exhaustively against the
/// `GateD.cfg` invariant list at the same bounds the TLA+ layer uses.
#[test]
fn gate_d_machine_model_check() {
    let started = Instant::now();
    let checker = GateDModel::new().checker().spawn_bfs().join();
    let elapsed = started.elapsed();

    // AC2/AC6: every `GateD.cfg` invariant analog holds, and the AC3
    // `sometimes` property has an example.
    checker.assert_properties();

    // AC3: the round-11 witness path, recorded action by action —
    // seed, snapshot, architect, critique GO, Gate-D failure, the one
    // durable retry passing, then the accepted `Pending` envelope. This
    // is the design layer's `GateD_round11.cfg` violation trace, replayed
    // against the real machine.
    checker.assert_discovery(
        "round_eleven_retry_pass_reaches_pending",
        vec![
            Action::Respond(Class::Ok),   // intake-classify
            Action::Respond(Class::Ok),   // context-snapshot
            Action::Respond(Class::Ok),   // architect
            Action::Respond(Class::Go),   // critique GO
            Action::Respond(Class::Fail), // tickets: Gate-D failure
            Action::Respond(Class::Pass), // the one durable retry, passing
            Action::Finish,
        ],
    );

    // AC4: cross-layer parity. TLC reports 80 distinct states and a
    // complete-state-graph depth of 12 for `GateD.cfg`
    // (docs/reports/phase-3/MAMBO-3-54-verified-facts.md §3). The
    // implementation-level exploration must agree exactly: a divergence
    // means the design model and the landed machine no longer describe
    // the same system. See `GateDState`'s parity note for why the two
    // state encodings fold identically.
    assert_eq!(
        checker.unique_state_count(),
        80,
        "distinct-state parity with TLC's GateD.cfg run (80) broke"
    );
    assert_eq!(
        checker.max_depth(),
        12,
        "state-graph depth parity with TLC's GateD.cfg run (12) broke"
    );

    // AC5: the measured exploration time, documented in the module header.
    println!(
        "MAMBO-3-61: explored {} distinct states ({} generated, depth {}) in {:?}",
        checker.unique_state_count(),
        checker.state_count(),
        checker.max_depth(),
        elapsed
    );
}
