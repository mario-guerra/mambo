//! SALSA-3-17: the read-only runs index library.
//!
//! One question, answered from the database alone: *what is every run in
//! the factory, and which operator queue is it in?* The crate owns the
//! queue-derivation rules (ticket §5 plus the §7 Amendment rulings E1–E3)
//! and exposes them as a reusable library so later consumers (SALSA-3-18
//! status detail, SALSA-3-19 watch, SALSA-3-20 dashboards) call
//! [`RunsStore::list`] directly instead of shelling out to the CLI.
//!
//! Hard invariants:
//! - **Read-only.** Every SQL statement in this crate is a `SELECT`; a
//!   regression test scans the production sources for write verbs.
//! - **Total.** Every run (any request id in `evidence_records`,
//!   `intake_records`, or — SALSA-3-33 — `execution_dispatches`) lands in
//!   exactly one queue. A malformed envelope never panics, never
//!   disappears, and never fails the whole listing — it classifies as
//!   `escalated/unreadable`.
//! - **Ticket path provenance.** `ticket_path` comes only from declared
//!   values: `intake_records.declared_ticket_path`, falling back to the
//!   dispatch-time `execution_dispatches.ticket_path` (itself copied from
//!   the planning run's declared value at dispatch; SALSA-3-33) — never
//!   derived from pins, artifacts, target refs, or filenames. Absent
//!   column/table, absent row, NULL, or empty ⇒ `"unknown"`. The workflow
//!   type of a no-evidence run reads the same way from the admission's
//!   recorded `policy_rule` (`intake.<kind>.…`) — declared, never guessed.
//! - **Deterministic order.** Most recent activity first, then request id
//!   ascending as the tie-break; the ordering is produced by SQL and
//!   preserved verbatim by consumers.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;

use chrono::{DateTime, Utc};
use contracts::{
    EVIDENCE_SCHEMA_VERSION, EVIDENCE_SCHEMA_VERSION_V1, EVIDENCE_SCHEMA_VERSION_V2,
    EVIDENCE_SCHEMA_VERSION_V3, EvidenceConsumptionV2, EvidenceEnvelope, EvidenceEnvelopeV1,
    EvidenceEnvelopeV2, EvidenceRequestTypeV1, EvidenceSchemaVersionProbe, ModelInvocation,
    OutcomeStatus, PROGRAM_EVIDENCE_SCHEMA_VERSION, ProgramEvidenceEnvelope,
};
use evidence::{EvidenceError, EvidenceRecord, EvidenceStore};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row};

/// Spelling for every metadata field whose source is missing or unusable.
pub const UNKNOWN: &str = "unknown";

/// The four operator queues of the runs index (ticket §5). Every run is in
/// exactly one queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queue {
    /// Work is still moving: planning, ratified, execution-dispatched, or
    /// resolution-accepted.
    InFlight,
    /// A converged plan is waiting for the operator's ratification grant.
    AwaitingRatification,
    /// Blocked on a human: an escalation gate, or an unreadable record.
    Escalated,
    /// Nothing left to do: completed, rejected, or abandoned.
    Terminal,
}

impl Queue {
    /// The frozen wire spelling (CLI `--queue` values and JSON output).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InFlight => "in-flight",
            Self::AwaitingRatification => "awaiting-ratification",
            Self::Escalated => "escalated",
            Self::Terminal => "terminal",
        }
    }
}

impl fmt::Display for Queue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Queue {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Queue {
    /// Inverse of the frozen wire spelling (SALSA-3-18: typed DTO consumers
    /// round-trip `RunDetail`/`RunSummary` JSON). Serialization bytes are
    /// untouched.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "in-flight" => Ok(Self::InFlight),
            "awaiting-ratification" => Ok(Self::AwaitingRatification),
            "escalated" => Ok(Self::Escalated),
            "terminal" => Ok(Self::Terminal),
            other => Err(serde::de::Error::unknown_variant(
                other,
                &[
                    "in-flight",
                    "awaiting-ratification",
                    "escalated",
                    "terminal",
                ],
            )),
        }
    }
}

/// The finer-grained position inside a queue (ticket §5 and §7 Amendment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubStatus {
    /// E3: an intake row admitted the request but no evidence exists yet.
    Planning,
    /// SALSA-3-33: a dispatch-visibility row exists for the execution
    /// request but no evidence does yet — the workflow was submitted or
    /// admitted and its terminal record has not landed.
    DispatchedAwaitingEvidence,
    /// Latest envelope is `pending` without consumptions: the planning loop
    /// converged and the record awaits ratification.
    Converged,
    /// SALSA-3-34: a program chain's latest envelope is `pending` without
    /// consumptions — the PRD awaits Gate P ratification.
    AwaitingPrdRatification,
    /// E2: an accepted grant record — the operator ratified the plan and
    /// execution has not been dispatched yet.
    Ratified,
    /// Latest envelope is `pending` with a non-empty `consumptions` array
    /// (a v2 consumption narration): execution was dispatched.
    ExecutionDispatched,
    /// SALSA-3-24: the dispatched member's execution was accepted but its
    /// result tree has no exact-match publication record yet — plan
    /// progression is parked on `mambo publish`.
    PublicationParked,
    /// SALSA-3-24: the dispatched member is accepted and published but
    /// declares a gate awaiting its gate-GO release. Carries the FULL
    /// prerendered label `gate-parked:<gate>` verbatim (EscalationGate
    /// style), so the serde round-trip is lossless.
    GateParked(String),
    /// MAMBO-5-07 (gap #78): the dispatched member's execution terminated
    /// abandoned (`mambo kill`'s terminal record), so the parent plan is
    /// blocked on a human decision — escalated, never in-flight forever.
    ExecutionKilled,
    /// E2: an accepted disposition-resolution record — the operator resolved
    /// an escalation and the run re-enters the pipeline.
    ResolutionAccepted,
    /// The latest program-control narration is an operator pause. The
    /// program is deliberately blocked until an explicit resume.
    Paused,
    /// Escalated with a diagnosis: the gate string verbatim from
    /// `outcome.escalation.gate`.
    EscalationGate(String),
    /// The stored envelope fails declared-version validation.
    Unreadable,
    /// Escalated without a diagnosis (a v0 validator gap): the queue is
    /// certain, the gate is not.
    Unknown,
    Abandoned,
    Rejected,
    Completed,
}

impl SubStatus {
    /// The frozen wire spelling. `EscalationGate` renders its gate verbatim.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Planning => "planning",
            Self::DispatchedAwaitingEvidence => "dispatched-awaiting-evidence",
            Self::Converged => "converged",
            Self::AwaitingPrdRatification => "awaiting-prd-ratification",
            Self::Ratified => "ratified",
            Self::ExecutionDispatched => "execution-dispatched",
            Self::PublicationParked => "publication-parked",
            Self::GateParked(label) => label,
            Self::ExecutionKilled => "execution-killed",
            Self::ResolutionAccepted => "resolution-accepted",
            Self::Paused => "paused",
            Self::EscalationGate(gate) => gate,
            Self::Unreadable => "unreadable",
            Self::Unknown => UNKNOWN,
            Self::Abandoned => "abandoned",
            Self::Rejected => "rejected",
            Self::Completed => "completed",
        }
    }
}

impl fmt::Display for SubStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

impl Serialize for SubStatus {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.label())
    }
}

impl<'de> Deserialize<'de> for SubStatus {
    /// Inverse of the frozen wire spelling (SALSA-3-18): the reserved
    /// labels map to their variants; any other string is an escalation gate
    /// verbatim (`EscalationGate` renders its gate as the label, so the
    /// round-trip is lossless for every value the library emits except a
    /// gate that collides with a reserved label — impossible for the
    /// factory's gate constants). Serialization bytes are untouched.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Ok(match value.as_str() {
            "planning" => Self::Planning,
            "dispatched-awaiting-evidence" => Self::DispatchedAwaitingEvidence,
            "converged" => Self::Converged,
            "awaiting-prd-ratification" => Self::AwaitingPrdRatification,
            "ratified" => Self::Ratified,
            "execution-dispatched" => Self::ExecutionDispatched,
            "publication-parked" => Self::PublicationParked,
            value if value.starts_with("gate-parked:") => Self::GateParked(value.to_owned()),
            "execution-killed" => Self::ExecutionKilled,
            "resolution-accepted" => Self::ResolutionAccepted,
            "paused" => Self::Paused,
            "unreadable" => Self::Unreadable,
            UNKNOWN => Self::Unknown,
            "abandoned" => Self::Abandoned,
            "rejected" => Self::Rejected,
            "completed" => Self::Completed,
            _ => Self::EscalationGate(value),
        })
    }
}

/// Operator-facing identity of the newest durable program planning
/// generation. The run-state row is a projection, not evidence; callers use
/// it to explain active work while the parent evidence chain still ends in a
/// rejected disposition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramActivity {
    pub run_key: String,
    pub label: String,
    pub workflow: String,
    pub status: String,
    pub step: String,
    pub updated_at: DateTime<Utc>,
}

/// Shared spelling for a program-family run key. Dashboard board and the
/// runs projection use this one mapping so `--decomposition-retry-N` cannot
/// acquire competing operator labels.
#[must_use]
pub fn program_generation_label(run_key: &str, program_id: &str) -> String {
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

/// Whether a family key is one of the engine's derived planning generations.
fn is_program_generation(run_key: &str, program_id: &str) -> bool {
    run_key
        .strip_prefix(program_id)
        .and_then(|rest| rest.strip_prefix("--"))
        .is_some_and(|suffix| {
            suffix.starts_with("prd-retry-")
                || suffix.starts_with("decomposition-")
                || suffix.starts_with("decomposition-retry-")
        })
}

/// One run in the index. Serde field order is the frozen JSON key order —
/// do not reorder fields. (`Deserialize` added by SALSA-3-18 for typed DTO
/// consumers; the serialization bytes are unchanged.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunSummary {
    pub request_id: String,
    /// The newest durable planning-generation row in this program family.
    /// Serde-skipped: it enriches in-process readers without changing the
    /// frozen CLI JSON DTO. Queue/status/timestamps below are reconciled from
    /// this activity when it is both active and newer than terminal evidence.
    #[serde(skip)]
    pub program_activity: Option<ProgramActivity>,
    /// Lineage: the planning request that dispatched this execution run,
    /// from the durable `execution_dispatches` row (`None` for planning
    /// runs and when the connected schema predates dispatch rows).
    /// Serde-skipped: the SALSA-3-18 JSON DTO shape is frozen; lineage is
    /// an in-process reader concern (dashboard), not a wire field.
    #[serde(skip)]
    pub parent_request_id: Option<String>,
    pub workflow_type: String,
    pub ticket_path: String,
    pub risk_tier: String,
    pub queue: Queue,
    pub sub_status: SubStatus,
    pub first_activity_at: DateTime<Utc>,
    pub last_activity_at: DateTime<Utc>,
    pub evidence_record_count: i64,
}

/// Listing filter. `queue: None` lists every run. `orphans` (SALSA-3-33)
/// restricts the listing to runs whose ticket path is genuinely unknown.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunsFilter {
    pub queue: Option<Queue>,
    pub orphans: bool,
}

/// Pure filter predicate, applied after classification.
fn filter_matches(filter: &RunsFilter, summary: &RunSummary) -> bool {
    filter.queue.is_none_or(|queue| queue == summary.queue)
        && (!filter.orphans || summary.ticket_path == UNKNOWN)
}

/// Errors surfaced by [`RunsStore::list`].
#[derive(Debug)]
pub enum RunsError {
    Database(sqlx::Error),
    /// A row shape the queries guarantee impossible (e.g. a run with
    /// neither evidence nor intake timestamps). Malformed *envelopes* are
    /// never errors — they classify as `escalated/unreadable`.
    Corrupt(String),
}

impl fmt::Display for RunsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database(error) => write!(f, "database error: {error}"),
            Self::Corrupt(detail) => write!(f, "corrupt runs row: {detail}"),
        }
    }
}

impl std::error::Error for RunsError {}

impl From<sqlx::Error> for RunsError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

/// Schema-generation capability probe: does the connected database have
/// `intake_records.declared_ticket_path`, (SALSA-3-33) the
/// `execution_dispatches` table, `execution_operations`, and `run_state`?
/// One query answering all four, checked once per [`RunsStore`] entry point —
/// never cached across calls — so the same binary works against every
/// schema generation.
const CAPABILITY_SQL: &str = "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_attribute WHERE attrelid = pg_catalog.to_regclass('public.intake_records') AND attname = 'declared_ticket_path' AND attnum > 0 AND NOT attisdropped) AS has_declared_ticket_path, (pg_catalog.to_regclass('public.execution_dispatches') IS NOT NULL) AS has_execution_dispatches, (pg_catalog.to_regclass('public.execution_operations') IS NOT NULL) AS has_execution_operations, (pg_catalog.to_regclass('public.run_state') IS NOT NULL) AS has_run_state";

/// What the connected schema generation supports.
#[derive(Debug, Clone, Copy)]
struct Capabilities {
    declared_ticket_path: bool,
    execution_dispatches: bool,
    execution_operations: bool,
    run_state: bool,
}

/// Batch approval load: one query for the whole listing (never per-run),
/// bound as a single text array cast to `uuid[]`. Deterministic order.
const APPROVALS_SQL: &str = "SELECT request_id::text AS request_id, gate, state, (extract(epoch FROM granted_at) * 1000000)::bigint AS granted_at_us FROM approvals WHERE request_id = ANY($1::uuid[]) ORDER BY granted_at ASC, approval_id ASC";

/// Program-family run-state generations for the shared read projection.
/// The SQL deliberately fetches the small family superset; the Rust helper
/// below owns the exact engine suffix vocabulary also used by the board.
const PROGRAM_GENERATIONS_SQL: &str = "SELECT run_key, workflow, status, step, (extract(epoch FROM enqueued_at) * 1000000)::bigint AS enqueued_us, (extract(epoch FROM updated_at) * 1000000)::bigint AS updated_us FROM run_state WHERE split_part(run_key, '--', 1) = ANY($1) AND workflow IN ('program', 'program-decomposition') ORDER BY enqueued_at ASC, run_key ASC";

#[derive(Debug, Clone)]
struct ProgramGeneration {
    activity: ProgramActivity,
    enqueued_at: DateTime<Utc>,
}

/// Reconciles one program parent with its newest generation. Generation
/// order, not `updated_at`, chooses the winner so a noisy stale generation
/// cannot eclipse a later take. Evidence wins ties and every later timestamp;
/// only a newer non-terminal generation re-opens the parent projection.
fn reconcile_program_generation(summary: &mut RunSummary, generations: &[ProgramGeneration]) {
    let Some(newest) = generations.iter().max_by(|left, right| {
        left.enqueued_at
            .cmp(&right.enqueued_at)
            .then_with(|| left.activity.run_key.cmp(&right.activity.run_key))
    }) else {
        return;
    };
    summary.program_activity = Some(newest.activity.clone());
    if newest.activity.status != "terminal" && newest.activity.updated_at > summary.last_activity_at
    {
        summary.last_activity_at = newest.activity.updated_at;
        match newest.activity.status.as_str() {
            "in_flight" => {
                summary.queue = Queue::InFlight;
                summary.sub_status = SubStatus::Planning;
            }
            "awaiting_human" | "parked" => {
                summary.queue = Queue::Escalated;
                summary.sub_status = SubStatus::EscalationGate(newest.activity.step.clone());
            }
            _ => {}
        }
    }
}

/// SALSA-3-24 parked-state refinement, batch 1: publication ledger rows for
/// the dispatched execution requests of every candidate planning run — one
/// query for the whole listing (never per-run). `SELECT` only.
const PARK_PUBLICATIONS_SQL: &str = "SELECT request_id::text AS request_id, result_tree_digest FROM publication_records WHERE request_id = ANY($1::uuid[])";

/// SALSA-3-24 parked-state refinement, batch 2: the member-ticket bytes
/// (CAS content) for every published candidate's `admission.ticket_digest`
/// measure — one query for the whole listing. `SELECT` only.
const PARK_ARTIFACTS_SQL: &str = "SELECT digest, content FROM artifacts WHERE digest = ANY($1)";

/// SALSA-3-24 parked-state refinement in [`RunsStore::show`]: the dispatched
/// execution request's latest envelope (same latest-record semantics as the
/// run-universe query). `SELECT` only.
const PARK_EXEC_ENVELOPE_SQL: &str =
    "SELECT envelope FROM evidence_records WHERE request_id = $1::uuid ORDER BY seq DESC LIMIT 1";

/// SALSA-3-24 parked-state refinement in [`RunsStore::show`]: single-row
/// variants of the batched listing queries.
const PARK_PUBLICATION_ONE_SQL: &str =
    "SELECT result_tree_digest FROM publication_records WHERE request_id = $1::uuid";
const PARK_ARTIFACT_ONE_SQL: &str = "SELECT content FROM artifacts WHERE digest = $1";

/// The run-universe query, parameterized by the ticket-path projection and
/// by whether the connected schema has `execution_dispatches` (SALSA-3-33).
/// Absent-capability variants must not name the column/table anywhere, or
/// the whole statement fails to prepare.
fn runs_query(ticket_path_projection: &str, with_dispatches: bool) -> String {
    let legs = dispatch_query_legs(with_dispatches, "");
    format!(
        "SELECT u.request_id::text AS request_id, \
         (extract(epoch FROM {first}) * 1000000)::bigint AS first_activity_at_us, \
         (extract(epoch FROM {last}) * 1000000)::bigint AS last_activity_at_us, \
         COALESCE(agg.evidence_record_count, 0)::bigint AS evidence_record_count, \
         latest.envelope AS latest_envelope, \
         first_record.envelope AS first_envelope, \
         i.risk_tier AS intake_risk_tier, \
         i.policy_rule AS intake_policy_rule, \
         {ticket_path_projection}, \
         (i.request_id IS NOT NULL) AS has_intake, \
         {fields} \
         FROM (SELECT request_id FROM evidence_records UNION SELECT request_id FROM intake_records{union}) AS u \
         LEFT JOIN (SELECT request_id, min(inserted_at) AS first_activity_at, max(inserted_at) AS last_activity_at, count(*)::bigint AS evidence_record_count, max(seq) AS latest_seq, min(seq) AS first_seq FROM evidence_records GROUP BY request_id) AS agg ON agg.request_id = u.request_id \
         LEFT JOIN evidence_records AS latest ON latest.seq = agg.latest_seq \
         LEFT JOIN evidence_records AS first_record ON first_record.seq = agg.first_seq \
         LEFT JOIN intake_records AS i ON i.request_id = u.request_id \
         {join}\
         ORDER BY {last} DESC NULLS LAST, u.request_id ASC",
        first = legs.first_activity,
        last = legs.last_activity,
        fields = legs.fields,
        union = legs.universe_union,
        join = legs.join,
    )
}

const TICKET_PATH_PRESENT_PROJECTION: &str = "i.declared_ticket_path AS ticket_path";
const TICKET_PATH_ABSENT_PROJECTION: &str = "NULL::text AS ticket_path";

/// The dispatch-aware legs of the run-universe queries. `universe_filter`
/// narrows the union leg in single-run variants (e.g.
/// `" WHERE request_id = $1::uuid"`); it is empty for listings.
struct DispatchQueryLegs {
    fields: &'static str,
    universe_union: String,
    join: &'static str,
    first_activity: &'static str,
    last_activity: &'static str,
}

fn dispatch_query_legs(with_dispatches: bool, universe_filter: &str) -> DispatchQueryLegs {
    if with_dispatches {
        DispatchQueryLegs {
            fields: "d.ticket_path AS dispatch_ticket_path, d.risk_tier AS dispatch_risk_tier, (d.request_id IS NOT NULL) AS has_dispatch, d.planning_request_id::text AS planning_request_id",
            universe_union: format!(
                " UNION SELECT request_id FROM execution_dispatches{universe_filter}"
            ),
            join: "LEFT JOIN execution_dispatches AS d ON d.request_id = u.request_id ",
            first_activity: "COALESCE(agg.first_activity_at, i.admitted_at, d.dispatched_at)",
            last_activity: "COALESCE(agg.last_activity_at, i.admitted_at, d.dispatched_at)",
        }
    } else {
        DispatchQueryLegs {
            fields: "NULL::text AS dispatch_ticket_path, NULL::text AS dispatch_risk_tier, FALSE AS has_dispatch, NULL::text AS planning_request_id",
            universe_union: String::new(),
            join: "",
            first_activity: "COALESCE(agg.first_activity_at, i.admitted_at)",
            last_activity: "COALESCE(agg.last_activity_at, i.admitted_at)",
        }
    }
}

/// One approvals-ledger row, grouped per request and fed into
/// classification as a corroborating signal.
#[derive(Debug, Clone)]
struct ApprovalRecord {
    #[allow(dead_code)]
    gate: String,
    #[allow(dead_code)]
    state: String,
}

/// What classification derives from the latest envelope.
struct EnvelopeClassification {
    queue: Queue,
    sub_status: SubStatus,
    /// `None` when the envelope is unreadable.
    workflow_type: Option<String>,
    /// `None` when the envelope is unreadable.
    risk_tier: Option<String>,
}

/// The latest envelope, decoded by its declared schema version. Built only
/// after [`evidence::validate_declared`] accepted the exact bytes.
enum LatestEnvelope {
    V0(Box<EvidenceEnvelope>),
    V1(Box<EvidenceEnvelopeV1>),
    V2(Box<EvidenceEnvelopeV2>),
    Program(Box<ProgramEvidenceEnvelope>),
}

impl LatestEnvelope {
    fn parse(bytes: &[u8]) -> Option<Self> {
        let probe: EvidenceSchemaVersionProbe = serde_json::from_slice(bytes).ok()?;
        match probe.schema_version.as_str() {
            EVIDENCE_SCHEMA_VERSION => {
                Some(Self::V0(Box::new(serde_json::from_slice(bytes).ok()?)))
            }
            EVIDENCE_SCHEMA_VERSION_V1 => {
                Some(Self::V1(Box::new(serde_json::from_slice(bytes).ok()?)))
            }
            // MAMBO-8-03: v3 is v2 plus the disposition summary, so it
            // reads through the same typed view. Dispatch stays on the
            // declared version; shape is never inferred.
            EVIDENCE_SCHEMA_VERSION_V2 | EVIDENCE_SCHEMA_VERSION_V3 => {
                Some(Self::V2(Box::new(serde_json::from_slice(bytes).ok()?)))
            }
            PROGRAM_EVIDENCE_SCHEMA_VERSION => {
                Some(Self::Program(Box::new(serde_json::from_slice(bytes).ok()?)))
            }
            _ => None,
        }
    }

    fn outcome_status(&self) -> OutcomeStatus {
        match self {
            Self::V0(envelope) => envelope.outcome.status,
            Self::V1(envelope) => envelope.outcome.status,
            Self::V2(envelope) => envelope.outcome.status,
            Self::Program(envelope) => envelope.outcome.status,
        }
    }

    fn escalation_gate(&self) -> Option<&str> {
        match self {
            Self::V0(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|escalation| escalation.gate.as_str()),
            Self::V1(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|escalation| escalation.gate.as_str()),
            Self::V2(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|escalation| escalation.gate.as_str()),
            Self::Program(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(|escalation| escalation.gate.as_str()),
        }
    }

    /// Program chains carry their own digest-bound consumption narrations.
    const fn is_program(&self) -> bool {
        matches!(self, Self::Program(_))
    }

    /// v2 consumption narration: `consumptions` present and non-empty.
    fn has_consumptions(&self) -> bool {
        match self {
            Self::V0(_) | Self::V1(_) => false,
            Self::V2(envelope) => envelope
                .consumptions
                .as_ref()
                .is_some_and(|consumptions| !consumptions.is_empty()),
            Self::Program(envelope) => envelope
                .consumptions
                .as_ref()
                .is_some_and(|consumptions| !consumptions.is_empty()),
        }
    }

    /// v2 consumption entries, latest-record order preserved. Empty for
    /// v0/v1 envelopes (the field does not exist there).
    fn consumptions(&self) -> &[EvidenceConsumptionV2] {
        match self {
            Self::V0(_) | Self::V1(_) => &[],
            Self::V2(envelope) => envelope.consumptions.as_deref().unwrap_or(&[]),
            Self::Program(envelope) => envelope.consumptions.as_deref().unwrap_or(&[]),
        }
    }

    /// `outcome.measures`, empty when absent.
    fn measures(&self) -> &[String] {
        let measures = match self {
            Self::V0(envelope) => &envelope.outcome.measures,
            Self::V1(envelope) => &envelope.outcome.measures,
            Self::V2(envelope) => &envelope.outcome.measures,
            Self::Program(envelope) => &envelope.outcome.measures,
        };
        measures.as_deref().unwrap_or(&[])
    }

    /// The operator control narrated by this program record, when present.
    /// The CLI depends on orchestration, so runs intentionally matches the
    /// frozen measure strings instead of importing the producer constant.
    fn program_control(&self) -> Option<&str> {
        if !self.is_program() {
            return None;
        }
        self.measures().iter().rev().find_map(|measure| {
            measure
                .strip_prefix("program-dispatch control ")
                .filter(|control| matches!(*control, "pause" | "resume"))
        })
    }

    /// v2 disposition resolution: `outcome.disposition` present.
    fn has_disposition(&self) -> bool {
        match self {
            Self::V0(_) | Self::V1(_) | Self::Program(_) => false,
            Self::V2(envelope) => envelope.outcome.disposition.is_some(),
        }
    }

    /// v0 envelopes predate `request_type` and are plan-era by definition.
    fn request_type(&self) -> EvidenceRequestTypeV1 {
        match self {
            // Program chains fall back to the plan request type for the
            // closed v1 enum; their workflow type reports `program`.
            Self::V0(_) | Self::Program(_) => EvidenceRequestTypeV1::Plan,
            Self::V1(envelope) => envelope.request_type,
            Self::V2(envelope) => envelope.request_type,
        }
    }

    fn workflow_type(&self) -> &'static str {
        if self.is_program() {
            "program"
        } else {
            self.request_type().as_str()
        }
    }

    fn risk_tier(&self) -> &'static str {
        match self {
            Self::V0(envelope) => envelope.policy.risk_tier.as_str(),
            Self::V1(envelope) => envelope.policy.risk_tier.as_str(),
            Self::V2(envelope) => envelope.policy.risk_tier.as_str(),
            Self::Program(envelope) => envelope.policy.risk_tier.as_str(),
        }
    }

    /// The envelope's own digest-bound approvals (grant corroboration).
    fn has_envelope_approvals(&self) -> bool {
        match self {
            Self::V0(_) => false,
            Self::V1(envelope) => envelope
                .approvals
                .as_ref()
                .is_some_and(|approvals| !approvals.is_empty()),
            Self::V2(envelope) => envelope
                .approvals
                .as_ref()
                .is_some_and(|approvals| !approvals.is_empty()),
            Self::Program(envelope) => envelope
                .approvals
                .as_ref()
                .is_some_and(|approvals| !approvals.is_empty()),
        }
    }

    // --- SALSA-3-18 timeline accessors ---------------------------------

    /// The declaring record's `schema_version` string, verbatim.
    fn schema_version(&self) -> &str {
        match self {
            Self::V0(envelope) => &envelope.schema_version,
            Self::V1(envelope) => &envelope.schema_version,
            Self::V2(envelope) => &envelope.schema_version,
            Self::Program(envelope) => &envelope.schema_version,
        }
    }

    /// Every stage record as a [`TimelineEvent::Stage`] with `spend: None`
    /// (attribution attaches later) and this record's version label (§6.7).
    fn stage_events(&self) -> Vec<TimelineEvent> {
        let schema_version = self.schema_version().to_owned();
        match self {
            Self::V0(envelope) => envelope
                .stages
                .iter()
                .map(|stage| TimelineEvent::Stage {
                    at: stage.started_at,
                    stage_id: stage.stage_id.to_string(),
                    name: stage.name.as_str().to_owned(),
                    stage_kind: stage.kind.as_str().to_owned(),
                    verdict: stage.verdict.as_str().to_owned(),
                    verdict_kind: stage.verdict_kind.as_str().to_owned(),
                    attempts: stage.attempts,
                    started_at: stage.started_at,
                    ended_at: stage.ended_at,
                    execution_plane: stage.execution_plane.clone(),
                    defects: stage.defects.clone().unwrap_or_default(),
                    artifacts: stage.artifacts.clone().unwrap_or_default(),
                    model_invocations: stage.model_invocations.clone().unwrap_or_default(),
                    spend: None,
                    schema_version: schema_version.clone(),
                })
                .collect(),
            Self::V1(envelope) => stage_events_v1(&envelope.stages, &schema_version),
            Self::V2(envelope) => stage_events_v1(&envelope.stages, &schema_version),
            Self::Program(envelope) => envelope
                .stages
                .iter()
                .map(|stage| TimelineEvent::Stage {
                    at: stage.started_at,
                    stage_id: stage.stage_id.to_string(),
                    name: stage.name.as_str().to_owned(),
                    stage_kind: stage.kind.as_str().to_owned(),
                    verdict: stage.verdict.as_str().to_owned(),
                    verdict_kind: stage.verdict_kind.as_str().to_owned(),
                    attempts: stage.attempts,
                    started_at: stage.started_at,
                    ended_at: stage.ended_at,
                    execution_plane: stage.execution_plane.clone(),
                    defects: stage.defects.clone().unwrap_or_default(),
                    artifacts: stage.artifacts.clone().unwrap_or_default(),
                    model_invocations: stage.model_invocations.clone().unwrap_or_default(),
                    spend: None,
                    schema_version: schema_version.clone(),
                })
                .collect(),
        }
    }

    /// v2 consumption narration entries ([] for v0/v1).
    fn consumption_entries(&self) -> &[EvidenceConsumptionV2] {
        match self {
            Self::V0(_) | Self::V1(_) => &[],
            Self::V2(envelope) => envelope.consumptions.as_deref().unwrap_or(&[]),
            Self::Program(envelope) => envelope.consumptions.as_deref().unwrap_or(&[]),
        }
    }

    /// `outcome.escalation`, normalized across versions (v0 carries no
    /// inline disposition).
    fn escalation_parts(
        &self,
    ) -> Option<(String, u32, Vec<String>, Option<EscalationDisposition>)> {
        match self {
            Self::V0(envelope) => envelope.outcome.escalation.as_ref().map(|escalation| {
                (
                    escalation.gate.clone(),
                    escalation.iterations,
                    escalation.defects.clone(),
                    None,
                )
            }),
            Self::V1(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(escalation_parts_v1),
            Self::V2(envelope) => envelope
                .outcome
                .escalation
                .as_ref()
                .map(escalation_parts_v1),
            Self::Program(envelope) => envelope.outcome.escalation.as_ref().map(|escalation| {
                (
                    escalation.gate.clone(),
                    escalation.iterations,
                    escalation.defects.clone(),
                    None,
                )
            }),
        }
    }

    /// v2 `outcome.disposition` (None for v0/v1).
    fn disposition_resolution(&self) -> Option<&contracts::DispositionResolutionV2> {
        match self {
            Self::V0(_) | Self::V1(_) | Self::Program(_) => None,
            Self::V2(envelope) => envelope.outcome.disposition.as_ref(),
        }
    }

    /// `outcome.measures`, normalized across versions ([] when absent).
    fn outcome_measures(&self) -> &[String] {
        match self {
            Self::V0(envelope) => envelope.outcome.measures.as_deref().unwrap_or(&[]),
            Self::V1(envelope) => envelope.outcome.measures.as_deref().unwrap_or(&[]),
            Self::V2(envelope) => envelope.outcome.measures.as_deref().unwrap_or(&[]),
            Self::Program(envelope) => envelope.outcome.measures.as_deref().unwrap_or(&[]),
        }
    }

    /// The maximum `ended_at` over this record's own stage records (§6.4
    /// escalation `at` rule).
    fn max_stage_ended_at(&self) -> Option<DateTime<Utc>> {
        match self {
            Self::V0(envelope) => envelope.stages.iter().map(|stage| stage.ended_at).max(),
            Self::V1(envelope) => envelope.stages.iter().map(|stage| stage.ended_at).max(),
            Self::V2(envelope) => envelope.stages.iter().map(|stage| stage.ended_at).max(),
            Self::Program(envelope) => envelope.stages.iter().map(|stage| stage.ended_at).max(),
        }
    }
}

/// Shared v1/v2 stage-event mapping (both versions carry `StageRecordV1`).
fn stage_events_v1(
    stages: &[contracts::StageRecordV1],
    schema_version: &str,
) -> Vec<TimelineEvent> {
    stages
        .iter()
        .map(|stage| TimelineEvent::Stage {
            at: stage.started_at,
            stage_id: stage.stage_id.to_string(),
            name: stage.name.as_str().to_owned(),
            stage_kind: stage.kind.as_str().to_owned(),
            verdict: stage.verdict.as_str().to_owned(),
            verdict_kind: stage.verdict_kind.as_str().to_owned(),
            attempts: stage.attempts,
            started_at: stage.started_at,
            ended_at: stage.ended_at,
            execution_plane: stage.execution_plane.clone(),
            defects: stage.defects.clone().unwrap_or_default(),
            artifacts: stage.artifacts.clone().unwrap_or_default(),
            model_invocations: stage.model_invocations.clone().unwrap_or_default(),
            spend: None,
            schema_version: schema_version.to_owned(),
        })
        .collect()
}

/// Shared v1/v2 escalation normalization.
fn escalation_parts_v1(
    escalation: &contracts::EscalationRecordV1,
) -> (String, u32, Vec<String>, Option<EscalationDisposition>) {
    (
        escalation.gate.clone(),
        escalation.iterations,
        escalation.defects.clone(),
        escalation
            .disposition
            .as_ref()
            .map(|disposition| EscalationDisposition {
                text: disposition.text.clone(),
                author: disposition.author.clone(),
                ruling: disposition.ruling.as_str().to_owned(),
                defect_digests: disposition.defect_digests.clone(),
            }),
    )
}

const fn unreadable() -> EnvelopeClassification {
    EnvelopeClassification {
        queue: Queue::Escalated,
        sub_status: SubStatus::Unreadable,
        workflow_type: None,
        risk_tier: None,
    }
}

/// The stage-name placeholder [`tolerate_unknown_stage_names`] substitutes:
/// present in every schema generation's vocabulary (v0 [`StageName`], v1/v2
/// [`contracts::StageNameV1`], program [`contracts::ProgramStageName`]) and
/// never name-constrained by the validators (`is_execution()` is false, so
/// it is valid under both plan and execute request types).
const TOLERATED_STAGE_NAME_PLACEHOLDER: &str = "context-snapshot";

/// Reader-side stage-name tolerance: the typed stage enums close each
/// schema generation's vocabulary, so a record written by a newer factory
/// (e.g. carrying the `product` stage before this reader learned it) would
/// otherwise poison the whole record into `unreadable`. Unknown
/// `stages[*].name` strings are rewritten to a placeholder the strict
/// decoder accepts, and the raw names are returned keyed by the stage's
/// lowercased `stage_id` so rendering can show them verbatim. Bytes that do
/// not fit the probed JSON shape pass through untouched — the strict path
/// then reports its own error.
fn tolerate_unknown_stage_names(bytes: &[u8]) -> (Cow<'_, [u8]>, HashMap<String, String>) {
    let untouched = (Cow::Borrowed(bytes), HashMap::new());
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return untouched;
    };
    let known: Vec<&str> = match value
        .get("schema_version")
        .and_then(serde_json::Value::as_str)
    {
        Some(EVIDENCE_SCHEMA_VERSION) => contracts::StageName::ALL
            .iter()
            .map(|name| name.as_str())
            .collect(),
        Some(
            EVIDENCE_SCHEMA_VERSION_V1 | EVIDENCE_SCHEMA_VERSION_V2 | EVIDENCE_SCHEMA_VERSION_V3,
        ) => contracts::StageNameV1::ALL
            .iter()
            .map(|name| name.as_str())
            .collect(),
        Some(PROGRAM_EVIDENCE_SCHEMA_VERSION) => contracts::ProgramStageName::ALL
            .iter()
            .map(|name| name.as_str())
            .collect(),
        _ => return untouched,
    };
    let mut raw_names = HashMap::new();
    if let Some(stages) = value
        .get_mut("stages")
        .and_then(serde_json::Value::as_array_mut)
    {
        for stage in stages {
            let Some(name) = stage.get("name").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if known.contains(&name) {
                continue;
            }
            let Some(stage_id) = stage.get("stage_id").and_then(serde_json::Value::as_str) else {
                continue;
            };
            // `Uuid::to_string` renders lowercase; key the raw name the
            // same way so the patch-back lookup matches.
            raw_names.insert(stage_id.to_ascii_lowercase(), name.to_owned());
            stage["name"] = serde_json::Value::String(TOLERATED_STAGE_NAME_PLACEHOLDER.to_owned());
        }
    }
    if raw_names.is_empty() {
        return untouched;
    }
    match serde_json::to_vec(&value) {
        Ok(normalized) => (Cow::Owned(normalized), raw_names),
        Err(_) => (Cow::Borrowed(bytes), HashMap::new()),
    }
}

/// The closed queue decision table (first match wins; ticket §5 + §7
/// Amendment E1–E3 + the v0 escalated-without-diagnosis defensive row).
/// Never panics; the approvals-ledger rows corroborate the grant branch but
/// decide no verdict at this schema generation.
fn classify_envelope(bytes: &[u8], approvals: &[ApprovalRecord]) -> EnvelopeClassification {
    // Classification reads no stage names, so the raw-name map is unused;
    // the normalization only keeps an unknown stage name from poisoning
    // the whole record.
    let (bytes, _raw_stage_names) = tolerate_unknown_stage_names(bytes);
    if evidence::validate_declared(&bytes).is_err() {
        return unreadable();
    }
    // validate_declared accepted the bytes, so this decode cannot fail;
    // fail closed to unreadable anyway rather than panic.
    let Some(latest) = LatestEnvelope::parse(&bytes) else {
        return unreadable();
    };
    let (queue, sub_status) = match latest.outcome_status() {
        OutcomeStatus::Escalated => match latest.escalation_gate() {
            Some(gate) => (Queue::Escalated, SubStatus::EscalationGate(gate.to_owned())),
            // v0's validator does not force escalated ⇒ escalation present:
            // queue is certain, gate is not.
            None => (Queue::Escalated, SubStatus::Unknown),
        },
        OutcomeStatus::Abandoned => (Queue::Terminal, SubStatus::Abandoned),
        OutcomeStatus::Rejected => (Queue::Terminal, SubStatus::Rejected),
        OutcomeStatus::Pending => {
            if latest.is_program() {
                // Program-control records are pending narrations, not a new
                // Gate P decision. Read their explicit control before the
                // generic pending-program rule or a pause looks like a fresh
                // PRD awaiting ratification.
                match latest.program_control() {
                    Some("pause") => (Queue::Escalated, SubStatus::Paused),
                    Some("resume") => (Queue::InFlight, SubStatus::Ratified),
                    _ if latest.has_consumptions() => (Queue::InFlight, SubStatus::Ratified),
                    _ => (
                        Queue::AwaitingRatification,
                        SubStatus::AwaitingPrdRatification,
                    ),
                }
            } else if latest.has_consumptions() {
                (Queue::InFlight, SubStatus::ExecutionDispatched)
            } else {
                (Queue::AwaitingRatification, SubStatus::Converged)
            }
        }
        OutcomeStatus::Accepted => {
            if latest.has_disposition() {
                // E2: an accepted disposition resolution re-enters the
                // pipeline — never awaiting-ratification, never terminal.
                (Queue::InFlight, SubStatus::ResolutionAccepted)
            } else if latest.request_type() == EvidenceRequestTypeV1::Execute {
                (Queue::Terminal, SubStatus::Completed)
            } else {
                // E2: an accepted plan-chain record without a disposition is
                // the ratification grant. The envelope's digest-bound
                // approvals and the ledger rows corroborate but do not
                // decide — no verdict depends on approvals state here.
                let _grant_corroborated = latest.has_envelope_approvals() || !approvals.is_empty();
                (Queue::InFlight, SubStatus::Ratified)
            }
        }
    };
    EnvelopeClassification {
        queue,
        sub_status,
        workflow_type: Some(latest.workflow_type().to_owned()),
        risk_tier: Some(latest.risk_tier().to_owned()),
    }
}

/// Everything [`summarize_run`] needs about one run, decoded from a
/// run-universe row.
struct RunRow {
    request_id: String,
    first_activity_at_us: Option<i64>,
    last_activity_at_us: Option<i64>,
    evidence_record_count: i64,
    latest_envelope: Option<Vec<u8>>,
    first_envelope: Option<Vec<u8>>,
    intake_risk_tier: Option<String>,
    intake_policy_rule: Option<String>,
    ticket_path: Option<String>,
    has_intake: bool,
    dispatch_ticket_path: Option<String>,
    dispatch_risk_tier: Option<String>,
    has_dispatch: bool,
    planning_request_id: Option<String>,
}

impl RunRow {
    fn decode(row: &PgRow) -> Result<Self, RunsError> {
        Ok(Self {
            request_id: row.try_get("request_id")?,
            first_activity_at_us: row.try_get("first_activity_at_us")?,
            last_activity_at_us: row.try_get("last_activity_at_us")?,
            evidence_record_count: row.try_get("evidence_record_count")?,
            latest_envelope: row.try_get("latest_envelope")?,
            first_envelope: row.try_get("first_envelope")?,
            intake_risk_tier: row.try_get("intake_risk_tier")?,
            intake_policy_rule: row.try_get("intake_policy_rule")?,
            ticket_path: row.try_get("ticket_path")?,
            has_intake: row.try_get("has_intake")?,
            dispatch_ticket_path: row.try_get("dispatch_ticket_path")?,
            dispatch_risk_tier: row.try_get("dispatch_risk_tier")?,
            has_dispatch: row.try_get("has_dispatch")?,
            planning_request_id: row.try_get("planning_request_id")?,
        })
    }
}

fn micros_to_datetime(
    micros: i64,
    field: &str,
    request_id: &str,
) -> Result<DateTime<Utc>, RunsError> {
    DateTime::from_timestamp_micros(micros).ok_or_else(|| {
        RunsError::Corrupt(format!(
            "request {request_id}: {field} out of range: {micros}"
        ))
    })
}

/// E1: `ticket_path` only from declared values — a non-empty
/// `declared_ticket_path`, else (SALSA-3-33) the non-empty dispatch-carried
/// copy of the planning run's declared value, else `"unknown"`; never
/// derived from any other source.
fn ticket_path_value(ticket_path: Option<String>) -> String {
    match ticket_path {
        Some(path) if !path.is_empty() => path,
        _ => UNKNOWN.to_owned(),
    }
}

/// Classifies a no-evidence intake run from the admission's recorded
/// policy rule (`intake.<kind>.<...>@<policy>`), the only declared
/// submission-time source of the workflow kind. An unrecognized rule
/// stays unclassified (`None` ⇒ `"unknown"`) — never guessed.
fn intake_workflow_type(policy_rule: &str) -> Option<String> {
    match policy_rule.strip_prefix("intake.")?.split('.').next()? {
        kind @ ("program" | "plan") => Some(kind.to_owned()),
        _ => None,
    }
}

/// Whether envelope bytes carry the program evidence schema — a cheap
/// version probe, never a full parse (used on the chain's FIRST record to
/// pin the workflow kind for the chain's whole life).
fn is_program_envelope(bytes: &[u8]) -> bool {
    serde_json::from_slice::<EvidenceSchemaVersionProbe>(bytes)
        .is_ok_and(|probe| probe.schema_version == PROGRAM_EVIDENCE_SCHEMA_VERSION)
}

/// Picks the first non-empty declared ticket path: intake, then dispatch.
fn declared_ticket_path(intake: Option<String>, dispatch: Option<String>) -> Option<String> {
    intake
        .filter(|path| !path.is_empty())
        .or_else(|| dispatch.filter(|path| !path.is_empty()))
}

/// Classifies one run-universe row into a [`RunSummary`].
fn summarize_run(row: RunRow, approvals: &[ApprovalRecord]) -> Result<RunSummary, RunsError> {
    let first_activity_at_us = row.first_activity_at_us.ok_or_else(|| {
        RunsError::Corrupt(format!(
            "request {}: no evidence and no intake timestamp",
            row.request_id
        ))
    })?;
    let last_activity_at_us = row.last_activity_at_us.ok_or_else(|| {
        RunsError::Corrupt(format!(
            "request {}: no evidence and no intake timestamp",
            row.request_id
        ))
    })?;
    let first_activity_at =
        micros_to_datetime(first_activity_at_us, "first_activity_at", &row.request_id)?;
    let last_activity_at =
        micros_to_datetime(last_activity_at_us, "last_activity_at", &row.request_id)?;

    let (queue, sub_status, workflow_type, envelope_risk_tier) = if row.evidence_record_count == 0 {
        if row.has_intake {
            // E3: admitted at intake, no evidence yet — planning has not
            // produced its first record. The workflow type still reads
            // from a declared value: the admission's own recorded policy
            // rule names the submission kind, so a fresh run classifies
            // (and the dashboard renders its pipeline) before the first
            // envelope lands.
            let workflow_type = row
                .intake_policy_rule
                .as_deref()
                .and_then(intake_workflow_type);
            (Queue::InFlight, SubStatus::Planning, workflow_type, None)
        } else if row.has_dispatch {
            // SALSA-3-33: dispatched for execution, no evidence yet — the
            // workflow's terminal record has not landed.
            (
                Queue::InFlight,
                SubStatus::DispatchedAwaitingEvidence,
                Some("execute".to_owned()),
                None,
            )
        } else {
            return Err(RunsError::Corrupt(format!(
                "request {}: in the run universe with neither evidence, intake, nor dispatch",
                row.request_id
            )));
        }
    } else {
        let Some(envelope) = row.latest_envelope.as_deref() else {
            return Err(RunsError::Corrupt(format!(
                "request {}: evidence records exist but the latest envelope is missing",
                row.request_id
            )));
        };
        let classification = classify_envelope(envelope, approvals);
        // A chain's KIND is declared by its first record, not its newest:
        // operator dispositions (escalation resolutions, budget grants)
        // land on a program chain in the generic envelope schema, and
        // classifying by the latest record silently reclassified a live
        // program as "plan" — dropping it from the dashboard's program
        // picker (gap #115). Queue and sub-status still read the latest
        // record; only the workflow kind is chain-stable.
        let workflow_type = if row
            .first_envelope
            .as_deref()
            .is_some_and(is_program_envelope)
        {
            Some("program".to_owned())
        } else {
            classification.workflow_type
        };
        (
            classification.queue,
            classification.sub_status,
            workflow_type,
            classification.risk_tier,
        )
    };

    let workflow_type = workflow_type.unwrap_or_else(|| UNKNOWN.to_owned());
    let risk_tier = envelope_risk_tier
        .or(row.intake_risk_tier)
        .or(row.dispatch_risk_tier)
        .unwrap_or_else(|| UNKNOWN.to_owned());
    let ticket_path = ticket_path_value(declared_ticket_path(
        row.ticket_path,
        row.dispatch_ticket_path,
    ));

    Ok(RunSummary {
        request_id: row.request_id,
        program_activity: None,
        parent_request_id: row.planning_request_id,
        workflow_type,
        ticket_path,
        risk_tier,
        queue,
        sub_status,
        first_activity_at,
        last_activity_at,
        evidence_record_count: row.evidence_record_count,
    })
}

// ---------------------------------------------------------------------
// SALSA-3-24: parked-state refinement (display only). A planning run whose
// latest envelope is an execution-dispatch narration (`execution-dispatched`)
// is refined to `publication-parked` or `gate-parked:<gate>` by reading the
// dispatched member's terminal evidence, the publication ledger
// (exact-match on request id + result-tree digest), and the member ticket's
// gate declaration. The refinement never writes and degrades to the
// unrefined sub-status when any input is missing — the normative
// progression decisions stay in `orchestration::execution::closure`. One
// deliberate exception moves the queue (MAMBO-5-07, gap #78): a dispatched
// member whose terminal evidence is an abandoned execute record (a kill)
// closes the parent to `escalated / execution-killed`, from durable
// records only — otherwise the parent would show in-flight indefinitely.
// ---------------------------------------------------------------------

/// The two request identities bound into an execution consumer key.
struct ExecutionKey {
    execution_request_id: String,
    planning_request_id: String,
}

/// Display-only projection of the normative execution consumer-key parser
/// (`orchestration::execution::closure::parse_execution_consumer_key`);
/// kept private here so `runs` stays independent of `orchestration`.
/// Shape: `execution:{execution request id}:{planning request id}:{ticket
/// index}:{plan digest}` with 36-character UUID segments, a decimal index,
/// and a `sha256:<64 hex>` digest.
fn parse_execution_key(consumer_key: &str) -> Option<ExecutionKey> {
    fn split_uuid(rest: &str) -> Option<(&str, &str)> {
        let (uuid, rest) = rest.split_at_checked(36)?;
        if uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            rest.strip_prefix(':').map(|rest| (uuid, rest))
        } else {
            None
        }
    }
    let rest = consumer_key.strip_prefix("execution:")?;
    let (execution_request_id, rest) = split_uuid(rest)?;
    let (planning_request_id, rest) = split_uuid(rest)?;
    let (index, digest) = rest.split_once(':')?;
    if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hex = digest.strip_prefix("sha256:")?;
    (hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then(|| ExecutionKey {
        execution_request_id: execution_request_id.to_owned(),
        planning_request_id: planning_request_id.to_owned(),
    })
}

/// The execution request a planning run's latest envelope dispatched: the
/// last consumption entry whose consumer key is an execution key bound to
/// this planning request. `None` when the latest narration is not an
/// execution dispatch (e.g. a gate-GO release narration).
fn dispatched_execution_id(envelope_bytes: &[u8], planning_request_id: &str) -> Option<String> {
    let envelope = LatestEnvelope::parse(envelope_bytes)?;
    envelope.consumptions().iter().rev().find_map(|entry| {
        let key = parse_execution_key(&entry.consumer_key)?;
        (key.planning_request_id == planning_request_id).then_some(key.execution_request_id)
    })
}

/// MAMBO-5-07 (gap #78): true when the dispatched member's latest envelope
/// is an abandoned execution terminal — the kill switch's evidence record.
/// Derived from durable records only; the parent plan run then closes to
/// `escalated / execution-killed` instead of showing in-flight forever.
fn killed_execution(envelope_bytes: &[u8]) -> bool {
    LatestEnvelope::parse(envelope_bytes).is_some_and(|envelope| {
        envelope.outcome_status() == OutcomeStatus::Abandoned
            && envelope.request_type() == EvidenceRequestTypeV1::Execute
    })
}

/// For an accepted execution terminal: the `(result-tree digest, member
/// ticket digest)` pair from `outcome.measures`. `None` when the latest
/// execution envelope is anything else — the refinement then leaves the
/// planning run's sub-status unrefined.
fn accepted_execution_measures(envelope_bytes: &[u8]) -> Option<(String, String)> {
    let envelope = LatestEnvelope::parse(envelope_bytes)?;
    if envelope.outcome_status() != OutcomeStatus::Accepted
        || envelope.request_type() != EvidenceRequestTypeV1::Execute
    {
        return None;
    }
    let measure = |prefix: &str| {
        envelope
            .measures()
            .iter()
            .find_map(|measure| measure.strip_prefix(prefix))
            .map(str::to_owned)
    };
    Some((
        measure("result-tree.v1=")?,
        measure("admission.ticket_digest=")?,
    ))
}

/// Tolerant envelope walk for the by-stage spend roll-up: the
/// `(stage_id, name)` pairs of `stages[]`, every schema version. Bytes
/// that fail to parse as JSON, a missing/non-array `stages`, and entries
/// lacking either string field all yield nothing — never an error.
fn stage_names_from_envelope(bytes: &[u8]) -> Vec<(String, String)> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return Vec::new();
    };
    let Some(stages) = value.get("stages").and_then(serde_json::Value::as_array) else {
        return Vec::new();
    };
    stages
        .iter()
        .filter_map(|stage| {
            let stage_id = stage.get("stage_id")?.as_str()?;
            let name = stage.get("name")?.as_str()?;
            Some((stage_id.to_owned(), name.to_owned()))
        })
        .collect()
}

/// Display-only projection of the normative fail-closed gate grammar
/// (`orchestration::execution::tickets::member_gate`): exactly one
/// `Gate: <identifier>` line at column 0, identifier non-empty with no
/// whitespace; duplicates, malformed declarations, and near-misses are
/// errors.
fn member_gate_scan(member_bytes: &[u8]) -> Result<Option<String>, ()> {
    let text = std::str::from_utf8(member_bytes).map_err(|_| ())?;
    let mut declared: Option<String> = None;
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(identifier) = line.strip_prefix("Gate: ") {
            if identifier.is_empty()
                || identifier.chars().any(char::is_whitespace)
                || declared.is_some()
            {
                return Err(());
            }
            declared = Some(identifier.to_owned());
        } else if line
            .trim_start()
            .get(..5)
            .is_some_and(|token| token.eq_ignore_ascii_case("gate:"))
        {
            return Err(());
        }
    }
    Ok(declared)
}

/// The gate-side refinement for a published member: `Some(GateParked)` when
/// the member declares a gate, `None` (leave unrefined) when ungated. A
/// missing or malformed member ticket fails closed to
/// `gate-parked:unknown` — the normative parser would refuse execution of
/// such a ticket too.
fn gate_parked_sub_status(member_ticket: Option<&[u8]>) -> Option<SubStatus> {
    match member_ticket.map(member_gate_scan) {
        Some(Ok(Some(gate))) => Some(SubStatus::GateParked(format!("gate-parked:{gate}"))),
        Some(Ok(None)) => None,
        Some(Err(())) | None => Some(SubStatus::GateParked(format!("gate-parked:{UNKNOWN}"))),
    }
}

/// Read-only store over the factory database. Construct with any pool whose
/// role can `SELECT` from `evidence_records`, `intake_records`, and
/// `approvals`; the store never writes.
pub struct RunsStore {
    pool: PgPool,
}

impl RunsStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Lists every run in deterministic order (most recent activity first,
    /// request id ascending as tie-break), classified into exactly one
    /// queue. Library consumers (SALSA-3-18/19/20) call this directly.
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure;
    /// [`RunsError::Corrupt`] on row shapes the queries make impossible.
    /// A malformed envelope is never an error (⇒ `escalated/unreadable`).
    pub async fn list(&self, filter: &RunsFilter) -> Result<Vec<RunSummary>, RunsError> {
        let capabilities = self.capabilities().await?;
        let projection = if capabilities.declared_ticket_path {
            TICKET_PATH_PRESENT_PROJECTION
        } else {
            TICKET_PATH_ABSENT_PROJECTION
        };
        let rows = sqlx::query(&runs_query(projection, capabilities.execution_dispatches))
            .fetch_all(&self.pool)
            .await?;
        let decoded = rows
            .iter()
            .map(RunRow::decode)
            .collect::<Result<Vec<_>, _>>()?;

        let request_ids: Vec<String> = decoded.iter().map(|row| row.request_id.clone()).collect();
        let approvals_by_request = self.load_approvals(&request_ids).await?;
        let no_approvals: Vec<ApprovalRecord> = Vec::new();

        // SALSA-3-24: latest envelopes by request id, so the parked-state
        // refinement can read a dispatched execution's terminal evidence
        // from rows already fetched (never a per-run query).
        let envelopes_by_request: HashMap<String, Vec<u8>> = decoded
            .iter()
            .filter_map(|row| {
                row.latest_envelope
                    .as_ref()
                    .map(|envelope| (row.request_id.clone(), envelope.clone()))
            })
            .collect();

        let mut summaries = Vec::with_capacity(decoded.len());
        let mut candidates: Vec<(usize, String)> = Vec::new();
        for row in decoded {
            let approvals = approvals_by_request
                .get(&row.request_id)
                .unwrap_or(&no_approvals);
            let latest_envelope = row.latest_envelope.clone();
            let summary = summarize_run(row, approvals)?;
            if summary.sub_status == SubStatus::ExecutionDispatched
                && summary.workflow_type == EvidenceRequestTypeV1::Plan.as_str()
                && let Some(envelope) = latest_envelope.as_deref()
                && let Some(execution_id) = dispatched_execution_id(envelope, &summary.request_id)
            {
                candidates.push((summaries.len(), execution_id));
            }
            summaries.push(summary);
        }
        if capabilities.run_state {
            self.reconcile_program_generations(&mut summaries).await?;
        }
        self.refine_parked(&mut summaries, &candidates, &envelopes_by_request)
            .await?;
        // Generation reconciliation can move a rejected program parent back
        // into flight, so filtering must remain the final projection step.
        summaries.retain(|summary| filter_matches(filter, summary));
        Ok(summaries)
    }

    /// One capability probe per entry point (see [`CAPABILITY_SQL`]).
    async fn capabilities(&self) -> Result<Capabilities, RunsError> {
        let row = sqlx::query(CAPABILITY_SQL).fetch_one(&self.pool).await?;
        Ok(Capabilities {
            declared_ticket_path: row.try_get("has_declared_ticket_path")?,
            execution_dispatches: row.try_get("has_execution_dispatches")?,
            execution_operations: row.try_get("has_execution_operations")?,
            run_state: row.try_get("has_run_state")?,
        })
    }

    /// Applies the newest run-state generation to every program parent in
    /// one batch. The projection never invents a new run: only parents that
    /// already exist in the evidence/intake universe participate.
    async fn reconcile_program_generations(
        &self,
        summaries: &mut [RunSummary],
    ) -> Result<(), RunsError> {
        let program_ids: Vec<String> = summaries
            .iter()
            .filter(|summary| summary.workflow_type == "program")
            .map(|summary| summary.request_id.clone())
            .collect();
        if program_ids.is_empty() {
            return Ok(());
        }
        let rows = sqlx::query(PROGRAM_GENERATIONS_SQL)
            .bind(&program_ids)
            .fetch_all(&self.pool)
            .await?;
        let mut by_program: HashMap<String, Vec<ProgramGeneration>> = HashMap::new();
        for row in &rows {
            let run_key: String = row.try_get("run_key")?;
            let Some(program_id) = program_ids
                .iter()
                .find(|program_id| is_program_generation(&run_key, program_id))
            else {
                continue;
            };
            let updated_us: i64 = row.try_get("updated_us")?;
            let enqueued_us: i64 = row.try_get("enqueued_us")?;
            let activity = ProgramActivity {
                label: program_generation_label(&run_key, program_id),
                run_key,
                workflow: row.try_get("workflow")?,
                status: row.try_get("status")?,
                step: row.try_get("step")?,
                updated_at: micros_to_datetime(updated_us, "run_state.updated_at", program_id)?,
            };
            by_program
                .entry(program_id.clone())
                .or_default()
                .push(ProgramGeneration {
                    activity,
                    enqueued_at: micros_to_datetime(
                        enqueued_us,
                        "run_state.enqueued_at",
                        program_id,
                    )?,
                });
        }
        for summary in summaries {
            if let Some(generations) = by_program.get(&summary.request_id) {
                reconcile_program_generation(summary, generations);
            }
        }
        Ok(())
    }

    /// SALSA-3-24: refines `execution-dispatched` planning runs to
    /// `publication-parked` / `gate-parked:<gate>` with at most two batched
    /// queries for the whole listing. Display only, and any missing input
    /// leaves the sub-status unrefined. The queue moves only for a killed
    /// child (MAMBO-5-07): `escalated / execution-killed`.
    async fn refine_parked(
        &self,
        summaries: &mut [RunSummary],
        candidates: &[(usize, String)],
        envelopes_by_request: &HashMap<String, Vec<u8>>,
    ) -> Result<(), RunsError> {
        let mut accepted: Vec<(usize, String, String, String)> = Vec::new();
        for (index, execution_id) in candidates {
            let Some(envelope) = envelopes_by_request.get(execution_id) else {
                continue;
            };
            // MAMBO-5-07 (gap #78): a killed child closes the parent's
            // queue state — the one refinement that moves the queue,
            // because an abandoned child can never progress the plan.
            if killed_execution(envelope) {
                summaries[*index].queue = Queue::Escalated;
                summaries[*index].sub_status = SubStatus::ExecutionKilled;
                continue;
            }
            let Some((result_tree, ticket_digest)) = accepted_execution_measures(envelope) else {
                continue;
            };
            accepted.push((*index, execution_id.clone(), result_tree, ticket_digest));
        }
        if accepted.is_empty() {
            return Ok(());
        }
        let execution_ids: Vec<String> = accepted.iter().map(|(_, id, _, _)| id.clone()).collect();
        let publication_rows = sqlx::query(PARK_PUBLICATIONS_SQL)
            .bind(&execution_ids)
            .fetch_all(&self.pool)
            .await?;
        let mut published: HashMap<String, String> = HashMap::new();
        for row in &publication_rows {
            published.insert(
                row.try_get("request_id")?,
                row.try_get("result_tree_digest")?,
            );
        }
        let mut gate_checks: Vec<(usize, String)> = Vec::new();
        for (index, execution_id, result_tree, ticket_digest) in accepted {
            // Exact-match progression barrier: the ledger row must carry
            // this execution's result-tree digest verbatim.
            if published.get(&execution_id).map(String::as_str) == Some(result_tree.as_str()) {
                gate_checks.push((index, ticket_digest));
            } else {
                summaries[index].sub_status = SubStatus::PublicationParked;
            }
        }
        if gate_checks.is_empty() {
            return Ok(());
        }
        let digests: Vec<String> = gate_checks
            .iter()
            .map(|(_, digest)| digest.clone())
            .collect();
        let artifact_rows = sqlx::query(PARK_ARTIFACTS_SQL)
            .bind(&digests)
            .fetch_all(&self.pool)
            .await?;
        let mut contents: HashMap<String, Vec<u8>> = HashMap::new();
        for row in &artifact_rows {
            contents.insert(row.try_get("digest")?, row.try_get("content")?);
        }
        for (index, ticket_digest) in gate_checks {
            if let Some(sub_status) =
                gate_parked_sub_status(contents.get(&ticket_digest).map(Vec::as_slice))
            {
                summaries[index].sub_status = sub_status;
            }
        }
        Ok(())
    }

    /// One batched query for the whole listing — never a per-run lookup.
    async fn load_approvals(
        &self,
        request_ids: &[String],
    ) -> Result<HashMap<String, Vec<ApprovalRecord>>, RunsError> {
        if request_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query(APPROVALS_SQL)
            .bind(request_ids)
            .fetch_all(&self.pool)
            .await?;
        let mut grouped: HashMap<String, Vec<ApprovalRecord>> = HashMap::new();
        for row in &rows {
            let request_id: String = row.try_get("request_id")?;
            let gate: String = row.try_get("gate")?;
            let state: String = row.try_get("state")?;
            grouped
                .entry(request_id)
                .or_default()
                .push(ApprovalRecord { gate, state });
        }
        Ok(grouped)
    }

    // -----------------------------------------------------------------
    // SALSA-3-18: per-request timeline (`show`) and spend roll-ups
    // (`spend`). Additive only — `list` and its SQL are untouched.
    // -----------------------------------------------------------------

    /// Per-request timeline + spend. `Ok(None)` when the request id is not
    /// in the run universe (evidence ∪ intake — identical to [`Self::list`]'s
    /// universe). Fixed query topology {Q0 capability, Q1 header, Q2 chain,
    /// Q3 approvals, Q4 stage-spend + request total}, plus one batched
    /// `run_state` family read for program parents when that projection exists,
    /// and — only for a dispatched planning run (SALSA-3-24 refinement) — up to
    /// {Q5 execution latest envelope, Q6 publication row, Q7 member ticket
    /// bytes}, all read-only `SELECT`s; not-found executes exactly {Q0, Q1}.
    ///
    /// `request_id` is treated as canonical UUID text and bound to
    /// `$1::uuid` (Q1–Q3) and `$1` TEXT (Q4); a malformed id raises a
    /// PostgreSQL cast error ⇒ [`RunsError::Database`] (fail closed —
    /// adapters pre-validate).
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure (including token
    /// `::bigint` cast overflow — never wrapped or truncated);
    /// [`RunsError::Corrupt`] on row shapes the queries make impossible.
    /// A malformed envelope is never an error — it degrades to an
    /// `unreadable-record` timeline event.
    pub async fn show(&self, request_id: &str) -> Result<Option<RunDetail>, RunsError> {
        // Q0 — capability (checked per call, never cached).
        let capabilities = self.capabilities().await?;
        let projection = if capabilities.declared_ticket_path {
            TICKET_PATH_PRESENT_PROJECTION
        } else {
            TICKET_PATH_ABSENT_PROJECTION
        };
        // Q1 — header. Zero rows ⇒ not in the run universe; Q2–Q4 never run.
        let Some(row) = sqlx::query(&show_run_query(
            projection,
            capabilities.execution_dispatches,
        ))
        .bind(request_id)
        .fetch_optional(&self.pool)
        .await?
        else {
            return Ok(None);
        };
        let run_row = RunRow::decode(&row)?;
        // Q2 — the complete evidence chain, seq ascending.
        let records = EvidenceStore::new(self.pool.clone())
            .get_by_request_id(request_id)
            .await
            .map_err(evidence_error_to_runs)?;
        // Q3 — run-level approvals: one query, two in-memory mappings
        // (classification corroboration + approval events).
        let approval_rows = sqlx::query(SHOW_APPROVALS_SQL)
            .bind(request_id)
            .fetch_all(&self.pool)
            .await?;
        let approvals = approval_rows
            .iter()
            .map(|row| ApprovalDetailRow::decode(row, request_id))
            .collect::<Result<Vec<_>, _>>()?;
        // Q4 — stage spend + SQL-produced request total, one statement with
        // the GROUPING(stage_id) discriminator.
        let spend_rows = sqlx::query(SHOW_SPEND_SQL)
            .bind(request_id)
            .fetch_all(&self.pool)
            .await?;
        let mut stage_spend = Vec::new();
        // Empty attribution: the `()` grouping set still yields exactly one
        // all-zero total row; default defensively anyway rather than panic.
        let mut request_total = RunSpend::zero();
        for row in &spend_rows {
            let is_request_total: i32 = row.try_get("is_request_total")?;
            let spend = RunSpend::decode(row)?;
            if is_request_total == 1 {
                request_total = spend;
            } else {
                let stage_id: Option<String> = row.try_get("stage_id")?;
                let stage_id = stage_id.ok_or_else(|| {
                    RunsError::Corrupt(format!(
                        "request {request_id}: stage-spend row with NULL stage_id"
                    ))
                })?;
                stage_spend.push(StageSpendRow { stage_id, spend });
            }
        }

        let approval_records: Vec<ApprovalRecord> = approvals
            .iter()
            .map(|row| ApprovalRecord {
                gate: row.gate.clone(),
                state: row.state.clone(),
            })
            .collect();
        let latest_envelope = run_row.latest_envelope.clone();
        let mut summary = summarize_run(run_row, &approval_records)?;
        if capabilities.run_state {
            let mut summaries = vec![summary];
            self.reconcile_program_generations(&mut summaries).await?;
            summary = summaries.pop().expect("single summary remains");
        }
        // SALSA-3-24 parked-state refinement (Q5–Q7, dispatched planning
        // runs only): identical decision rules to the listing refinement,
        // single-row queries instead of batches.
        if summary.sub_status == SubStatus::ExecutionDispatched
            && summary.workflow_type == EvidenceRequestTypeV1::Plan.as_str()
            && let Some(envelope) = latest_envelope.as_deref()
            && let Some(execution_id) = dispatched_execution_id(envelope, &summary.request_id)
        {
            let execution_envelope: Option<Vec<u8>> = sqlx::query_scalar(PARK_EXEC_ENVELOPE_SQL)
                .bind(&execution_id)
                .fetch_optional(&self.pool)
                .await?;
            // MAMBO-5-07 (gap #78): a killed child closes the parent's
            // queue state (see `refine_parked` — the same rule on the
            // single-run path).
            if let Some(execution_envelope) = execution_envelope.as_deref()
                && killed_execution(execution_envelope)
            {
                summary.queue = Queue::Escalated;
                summary.sub_status = SubStatus::ExecutionKilled;
            } else if let Some(execution_envelope) = execution_envelope
                && let Some((result_tree, ticket_digest)) =
                    accepted_execution_measures(&execution_envelope)
            {
                let published: Option<String> = sqlx::query_scalar(PARK_PUBLICATION_ONE_SQL)
                    .bind(&execution_id)
                    .fetch_optional(&self.pool)
                    .await?;
                if published.as_deref() == Some(result_tree.as_str()) {
                    let content: Option<Vec<u8>> = sqlx::query_scalar(PARK_ARTIFACT_ONE_SQL)
                        .bind(&ticket_digest)
                        .fetch_optional(&self.pool)
                        .await?;
                    if let Some(sub_status) = gate_parked_sub_status(content.as_deref()) {
                        summary.sub_status = sub_status;
                    }
                } else {
                    summary.sub_status = SubStatus::PublicationParked;
                }
            }
        }
        Ok(Some(assemble_run_detail(
            summary,
            &records,
            approvals,
            stage_spend,
            request_total,
        )))
    }

    /// Factory-wide spend roll-up grouped by declared ticket path, plus
    /// the by-model and by-stage breakdowns. Fixed query topology {Q0
    /// capability, Q5 grouped ticket/request totals, Q6 grand total, the
    /// by-model roll-up, the stage-name sources (envelope scan, plus
    /// `execution_operations` when the schema has it), the by-stage
    /// roll-up} — fixed per capability generation, never per-row. Every
    /// attribution row lands in exactly one group; rows without a durable
    /// ticket identity group under `"unknown"`, always ordered last. All
    /// totals map directly from SQL aggregate rows — Rust never re-sums;
    /// it only builds the `stage_id` → `stage_name` label map.
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure (including token
    /// `::bigint` cast overflow); [`RunsError::Corrupt`] on row shapes the
    /// query makes impossible.
    pub async fn spend(&self) -> Result<SpendReport, RunsError> {
        // Q0 — capability: schemas lacking `declared_ticket_path` never
        // execute SQL naming that column.
        let capabilities = self.capabilities().await?;
        let has_ticket_path = capabilities.declared_ticket_path;
        let groups_sql = if has_ticket_path {
            SPEND_GROUPS_PRESENT_SQL
        } else {
            SPEND_GROUPS_ABSENT_SQL
        };
        // Q5 — grouped ticket/request totals with the GROUPING(request_id)
        // discriminator; SQL produces the frozen ordering.
        let rows = sqlx::query(groups_sql).fetch_all(&self.pool).await?;
        let mut decoded = Vec::with_capacity(rows.len());
        for row in &rows {
            let is_ticket_total: i32 = row.try_get("is_ticket_total")?;
            let ticket_path: String = row.try_get("ticket_path")?;
            let request_id: Option<String> = row.try_get("request_id")?;
            decoded.push(SpendGroupRow {
                is_ticket_total,
                ticket_path,
                request_id,
                spend: RunSpend::decode(row)?,
            });
        }
        let groups = group_spend_rows(decoded)?;
        // Q6 — grand total: identical aggregate expressions to the AC2
        // reconciliation query; one row even over zero input rows.
        let total_row = sqlx::query(SPEND_TOTAL_SQL).fetch_one(&self.pool).await?;
        let total = RunSpend::decode(&total_row)?;
        // By-model breakdown: one SQL aggregate per (provider, model).
        let model_rows = sqlx::query(SPEND_MODELS_SQL).fetch_all(&self.pool).await?;
        let mut models = Vec::with_capacity(model_rows.len());
        for row in &model_rows {
            models.push(ModelSpend {
                provider: row.try_get("provider")?,
                model: row.try_get("model")?,
                totals: RunSpend::decode(row)?,
            });
        }
        // By-stage breakdown: Rust supplies only the stage_id → stage_name
        // label arrays; the aggregates stay in SQL.
        let (stage_ids, stage_names): (Vec<String>, Vec<String>) =
            self.stage_name_map(capabilities).await?.into_iter().unzip();
        let stage_rows = sqlx::query(SPEND_STAGES_SQL)
            .bind(&stage_ids)
            .bind(&stage_names)
            .fetch_all(&self.pool)
            .await?;
        let mut stages = Vec::with_capacity(stage_rows.len());
        for row in &stage_rows {
            stages.push(StageSpend {
                stage_name: row.try_get("stage_name")?,
                totals: RunSpend::decode(row)?,
            });
        }
        Ok(SpendReport {
            groups,
            total,
            models,
            stages,
        })
    }

    /// The `stage_id` → `stage_name` label map for the by-stage spend
    /// roll-up, merged from two sources: `execution_operations` rows (only
    /// when the capability probe confirmed the table exists) and a
    /// tolerant scan of stored evidence envelopes. Deduplicated by stage
    /// id — the first name wins — and never an error on undecodable
    /// envelope bytes (read-side tolerance is a repository invariant).
    async fn stage_name_map(
        &self,
        capabilities: Capabilities,
    ) -> Result<Vec<(String, String)>, RunsError> {
        let mut seen = HashSet::new();
        let mut map = Vec::new();
        if capabilities.execution_operations {
            let rows = sqlx::query(STAGE_NAMES_OPERATIONS_SQL)
                .fetch_all(&self.pool)
                .await?;
            for row in &rows {
                let stage_id: String = row.try_get("stage_id")?;
                let stage_name: String = row.try_get("stage_name")?;
                if seen.insert(stage_id.clone()) {
                    map.push((stage_id, stage_name));
                }
            }
        }
        let rows = sqlx::query(STAGE_NAMES_ENVELOPES_SQL)
            .fetch_all(&self.pool)
            .await?;
        for row in &rows {
            let envelope: Vec<u8> = row.try_get("envelope")?;
            for (stage_id, stage_name) in stage_names_from_envelope(&envelope) {
                if seen.insert(stage_id.clone()) {
                    map.push((stage_id, stage_name));
                }
            }
        }
        Ok(map)
    }

    // -----------------------------------------------------------------
    // SALSA-3-33: ticket-centric rollup (`status`). Additive only.
    // -----------------------------------------------------------------

    /// Ticket-centric rollup: every run for one ticket in dispatch order,
    /// with take numbers, the current run (and its stage/attempt), the
    /// ticket's cumulative spend, and open escalations. `selector` is a
    /// full ticket path or a short id matched against the final path
    /// segment (case-insensitive); an ambiguous short id is refused with
    /// the candidate paths, and an unmatched one reports no runs — neither
    /// is an error.
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] / [`RunsError::Corrupt`] exactly as
    /// [`Self::list`] and [`Self::show`].
    pub async fn ticket_status(&self, selector: &str) -> Result<TicketStatusOutcome, RunsError> {
        let summaries = self.list(&RunsFilter::default()).await?;
        self.ticket_status_in(selector, &summaries).await
    }

    /// [`Self::ticket_status`] over an already-fetched listing, so callers
    /// that need both (e.g. the dashboard's queue-depth header plus the
    /// rollup) classify one snapshot instead of two.
    ///
    /// # Errors
    ///
    /// See [`Self::ticket_status`].
    pub async fn ticket_status_in(
        &self,
        selector: &str,
        summaries: &[RunSummary],
    ) -> Result<TicketStatusOutcome, RunsError> {
        let ticket_path = match resolve_ticket_selector(selector, summaries) {
            TicketSelection::None => {
                return Ok(TicketStatusOutcome::NoRuns {
                    ticket: selector.to_owned(),
                });
            }
            TicketSelection::Ambiguous(candidates) => {
                return Ok(TicketStatusOutcome::Ambiguous {
                    ticket: selector.to_owned(),
                    candidates,
                });
            }
            TicketSelection::Path(path) => path,
        };
        let mut ticket_runs: Vec<RunSummary> = summaries
            .iter()
            .filter(|summary| summary.ticket_path == ticket_path)
            .cloned()
            .collect();
        // Dispatch order: first activity ascending, request id as the tie
        // break (same total order the listing uses, reversed).
        ticket_runs.sort_by(|a, b| {
            (a.first_activity_at, &a.request_id).cmp(&(b.first_activity_at, &b.request_id))
        });
        let (runs, current_index) = assign_takes(ticket_runs);

        let request_ids: Vec<String> = runs
            .iter()
            .map(|run| run.summary.request_id.clone())
            .collect();
        let spend_row = sqlx::query(TICKET_SPEND_SQL)
            .bind(&request_ids)
            .fetch_one(&self.pool)
            .await?;
        let spend = RunSpend::decode(&spend_row)?;

        let mut current = None;
        if let Some(index) = current_index {
            let run = &runs[index];
            let stage = match self.show(&run.summary.request_id).await? {
                Some(detail) => latest_stage(&detail.events),
                None => None,
            };
            current = Some(CurrentRun {
                request_id: run.summary.request_id.clone(),
                take: run.take,
                queue: run.summary.queue,
                sub_status: run.summary.sub_status.clone(),
                stage,
            });
        }

        let open_escalations = runs
            .iter()
            .filter(|run| run.summary.queue == Queue::Escalated)
            .map(|run| OpenEscalation {
                request_id: run.summary.request_id.clone(),
                gate: run.summary.sub_status.label().to_owned(),
            })
            .collect();

        Ok(TicketStatusOutcome::Status(TicketStatus {
            ticket_path,
            runs,
            current,
            spend,
            open_escalations,
        }))
    }

    // -----------------------------------------------------------------
    // Dashboard artifact serving: one CAS row by digest. Additive only.
    // -----------------------------------------------------------------

    /// One content-addressed artifact by its exact `sha256:<64 hex>`
    /// digest: the stored bytes plus the stored media type, or `None` when
    /// no row exists. Callers validate the digest shape before querying;
    /// the store treats the value as an opaque key.
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure.
    pub async fn artifact(&self, digest: &str) -> Result<Option<ArtifactBlob>, RunsError> {
        let row = sqlx::query(ARTIFACT_CONTENT_SQL)
            .bind(digest)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|row| {
            Ok(ArtifactBlob {
                content: row.try_get("content")?,
                media_type: row.try_get("media_type")?,
            })
        })
        .transpose()
    }

    /// Lineage: the execution requests this planning run dispatched, from
    /// the durable `execution_dispatches` rows, dispatch order. Empty when
    /// none were dispatched or when the connected schema predates dispatch
    /// rows (capability probe, same as the run universe).
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure.
    pub async fn dispatched_executions(
        &self,
        planning_request_id: &str,
    ) -> Result<Vec<String>, RunsError> {
        if !self.capabilities().await?.execution_dispatches {
            return Ok(Vec::new());
        }
        let rows = sqlx::query(DISPATCHED_EXECUTIONS_SQL)
            .bind(planning_request_id)
            .fetch_all(&self.pool)
            .await?;
        rows.iter()
            .map(|row| Ok(row.try_get("request_id")?))
            .collect()
    }

    /// MAMBO-5-04 — stage facts from each run's newest stored envelope,
    /// one batched query for the whole listing (never per-run). Decoded
    /// tolerantly: an unreadable envelope or an unexpected stage shape
    /// yields no facts for that run, never an error. Runs with no evidence
    /// are simply absent from the map.
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure.
    pub async fn stage_facts(
        &self,
        request_ids: &[String],
    ) -> Result<HashMap<String, Vec<StageFact>>, RunsError> {
        if request_ids.is_empty() {
            return Ok(HashMap::new());
        }
        Ok(self
            .latest_envelope_facts(request_ids)
            .await?
            .into_iter()
            .map(|(request_id, facts)| (request_id, facts.stages))
            .collect())
    }

    /// MAMBO-8-01 (D10) — the stage facts *and* the recorded outcome of
    /// each run's newest stored envelope, from the one batched query
    /// [`RunsStore::stage_facts`] already issues (never per-run). The
    /// listing's status previews therefore cost no additional read.
    /// Decoded tolerantly: an unreadable envelope contributes empty
    /// facts and an empty outcome, never an error.
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure.
    pub async fn latest_envelope_facts(
        &self,
        request_ids: &[String],
    ) -> Result<HashMap<String, EnvelopeFacts>, RunsError> {
        if request_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query(LATEST_ENVELOPES_SQL)
            .bind(request_ids)
            .fetch_all(&self.pool)
            .await?;
        let mut facts: HashMap<String, EnvelopeFacts> = HashMap::new();
        for row in &rows {
            let request_id: String = row.try_get("request_id")?;
            let envelope: Vec<u8> = row.try_get("envelope")?;
            let rationale: Option<Vec<u8>> = row.try_get("rationale")?;
            let mut outcome = latest_outcome_from_envelope(&envelope);
            if let Some(disposition) = outcome.disposition.as_mut() {
                disposition.rationale = rationale.as_deref().map(excerpt_text).unwrap_or_default();
            }
            facts.insert(
                request_id,
                EnvelopeFacts {
                    stages: stage_facts_from_envelope(&envelope),
                    outcome,
                },
            );
        }
        Ok(facts)
    }

    /// MAMBO-5-04 — durable per-stage operation rows for the requested
    /// runs, grouped by run id, dispatch order. A row appears at dispatch,
    /// before any evidence lands, so a stage in progress is visible with
    /// its start time. Empty when the connected schema predates the
    /// execution plane (capability probe, same as the run universe).
    ///
    /// # Errors
    ///
    /// [`RunsError::Database`] on connection/query failure;
    /// [`RunsError::Corrupt`] on timestamps outside chrono's range.
    pub async fn stage_operations(
        &self,
        request_ids: &[String],
    ) -> Result<HashMap<String, Vec<StageOperation>>, RunsError> {
        if request_ids.is_empty() || !self.capabilities().await?.execution_operations {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query(STAGE_OPERATIONS_SQL)
            .bind(request_ids)
            .fetch_all(&self.pool)
            .await?;
        let mut grouped: HashMap<String, Vec<StageOperation>> = HashMap::new();
        for row in &rows {
            let request_id: String = row.try_get("request_id")?;
            let state: String = row.try_get("state")?;
            let dispatched_at_us: i64 = row.try_get("dispatched_at_us")?;
            let completed_at_us: Option<i64> = row.try_get("completed_at_us")?;
            let operation = StageOperation {
                stage_name: row.try_get("stage_name")?,
                attempt: row.try_get("attempt")?,
                completed: state == "completed",
                stage_verdict: row.try_get("stage_verdict")?,
                dispatched_at: micros_to_datetime(dispatched_at_us, "created_at", &request_id)?,
                completed_at: completed_at_us
                    .map(|micros| micros_to_datetime(micros, "completed_at", &request_id))
                    .transpose()?,
            };
            grouped.entry(request_id).or_default().push(operation);
        }
        Ok(grouped)
    }
}

/// MAMBO-5-04 tolerant stage-fact decode: a plain JSON walk over
/// `stages[]`, independent of the strict schema validators, so every
/// schema generation (and future ones) contributes facts. Entries missing
/// a well-formed name, verdict, or timestamp pair are skipped.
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

/// MAMBO-8-01 (D10) — the newest envelope's recorded outcome, decoded by
/// the same strict schema reader the run page uses, so the index and the
/// run page quote one source. An envelope no validator accepts yields the
/// default outcome (the row then says what it does know and no more).
fn latest_outcome_from_envelope(bytes: &[u8]) -> LatestOutcome {
    let Some(envelope) = LatestEnvelope::parse(bytes) else {
        return LatestOutcome::default();
    };
    LatestOutcome {
        status: envelope.outcome_status().as_str().to_owned(),
        escalation: envelope
            .escalation_parts()
            .map(|(gate, iterations, defects, disposition)| EscalationFacts {
                gate,
                iterations,
                defects,
                ruling: disposition
                    .as_ref()
                    .map(|ruled| ruled.ruling.clone())
                    .unwrap_or_default(),
                ruling_author: disposition
                    .as_ref()
                    .map(|ruled| ruled.author.clone())
                    .unwrap_or_default(),
            }),
        disposition: envelope
            .disposition_resolution()
            .map(|resolution| DispositionFacts {
                author: resolution.author.clone(),
                artifact_digest: resolution.artifact_digest.clone(),
                resolves_evidence_seq: resolution.resolves_evidence_seq,
                // Filled by the listing query's join, when the store has
                // the document; the envelope itself carries no prose.
                rationale: String::new(),
                // MAMBO-8-03: the envelope DOES carry the one line that
                // states why, on v3 records.
                summary: resolution.summary.clone(),
            }),
    }
}

/// MAMBO-8-01 (D11) — text from a byte-bounded artifact excerpt. The
/// slice is cut by the database at a byte count, so its tail may land
/// inside a multi-byte character; the partial tail is dropped rather
/// than rendered as a replacement glyph. Non-text content yields
/// whatever prefix is valid, which the caller is free to show or not.
fn excerpt_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(error) => String::from_utf8_lossy(&bytes[..error.valid_up_to()]).into_owned(),
    }
}

/// RFC 3339 → UTC, or `None` on any malformation (tolerance, not error).
fn parse_stage_timestamp(value: &serde_json::Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value.as_str()?)
        .ok()
        .map(|parsed| parsed.with_timezone(&Utc))
}

/// One CAS artifact as served to a reader: the raw stored bytes plus the
/// stored media type (`artifacts.media_type`, validated at write time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactBlob {
    pub content: Vec<u8>,
    pub media_type: String,
}

/// MAMBO-5-04 — one stage record fact from a run's newest stored envelope
/// (tolerantly decoded; see [`RunsStore::stage_facts`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StageFact {
    pub name: String,
    pub verdict: String,
    pub attempts: u64,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
}

/// MAMBO-8-01 (D10) — the outcome a run's newest stored envelope records,
/// read for the index's per-row status preview. Carried by the same
/// batched envelope read the stage strip already performs, so the index
/// costs no extra query. Every field is the envelope's own text; an
/// unreadable envelope yields the default (all empty), never an error.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct LatestOutcome {
    /// `outcome.status` verbatim (`accepted`, `rejected`, `escalated`, …).
    pub status: String,
    /// `outcome.escalation`, when the record carries one.
    pub escalation: Option<EscalationFacts>,
    /// `outcome.disposition` (v2), when the record carries one.
    pub disposition: Option<DispositionFacts>,
}

/// The escalation an envelope records: the gate it stopped at, how many
/// iterations it took, the defect strings verbatim and — when a human
/// already ruled inside the same record — that ruling.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EscalationFacts {
    pub gate: String,
    pub iterations: u32,
    pub defects: Vec<String>,
    /// The ruling folded into the escalation record; empty while the
    /// escalation is unanswered.
    pub ruling: String,
    pub ruling_author: String,
}

/// The disposition an envelope records: who ruled, the CAS artifact
/// carrying the rationale, and (MAMBO-8-01 D11) the head of that
/// rationale, joined in by the same batched listing query so a row can
/// state *why* without a read of its own. Empty when the disposition
/// names no artifact or the artifact is not in the store — honestly
/// unknown, never guessed.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct DispositionFacts {
    pub author: String,
    pub artifact_digest: String,
    pub resolves_evidence_seq: u64,
    pub rationale: String,
    /// MAMBO-8-03 — the ruling's own one-line reason, taken VERBATIM
    /// from the v3 envelope. `None` on pre-v3 records, where the reason
    /// was never stated and only the rationale document exists.
    pub summary: Option<String>,
}

/// MAMBO-8-01 (D10) — everything one run's newest stored envelope tells
/// the listing: the stage facts the progress strip draws and the outcome
/// the row preview explains.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EnvelopeFacts {
    pub stages: Vec<StageFact>,
    pub outcome: LatestOutcome,
}

/// MAMBO-5-04 — one durable execution-operation row: written at dispatch
/// (before the stage runs), completed one-way when the stage finishes.
/// The read side's only pre-evidence view of a stage in progress.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StageOperation {
    pub stage_name: String,
    pub attempt: i64,
    pub completed: bool,
    pub stage_verdict: Option<String>,
    pub dispatched_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

// ---------------------------------------------------------------------------
// SALSA-3-18 public DTO contract. Serde field order = declaration order =
// frozen JSON key order; do not reorder fields.
// ---------------------------------------------------------------------------

/// One SQL-produced aggregate row (never summed in Rust).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunSpend {
    pub cost_usd: f64,
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub output_tokens: i64,
    pub invocations: i64,
}

impl RunSpend {
    /// The empty-attribution aggregate (what the SQL `()` grouping set
    /// produces over zero input rows).
    #[must_use]
    pub const fn zero() -> Self {
        Self {
            cost_usd: 0.0,
            input_tokens: 0,
            cached_input_tokens: 0,
            output_tokens: 0,
            invocations: 0,
        }
    }

    fn decode(row: &PgRow) -> Result<Self, RunsError> {
        Ok(Self {
            cost_usd: row.try_get("cost_usd")?,
            input_tokens: row.try_get("input_tokens")?,
            cached_input_tokens: row.try_get("cached_input_tokens")?,
            output_tokens: row.try_get("output_tokens")?,
            invocations: row.try_get("invocations")?,
        })
    }
}

/// One run's full detail: the frozen SALSA-3-17 summary, the totally
/// ordered timeline, and the SQL-produced request spend total.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunDetail {
    pub summary: RunSummary,
    pub events: Vec<TimelineEvent>,
    pub spend: RunSpend,
}

/// The factory-wide spend roll-up: groups in frozen order (`ticket_path`
/// ascending bytewise, `unknown` last), then the grand total, then the
/// by-model and by-stage breakdowns (appended fields, SALSA-3-33 additive
/// precedent; `#[serde(default)]` keeps pre-breakdown JSON deserializable).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpendReport {
    pub groups: Vec<SpendGroup>,
    pub total: RunSpend,
    #[serde(default)]
    pub models: Vec<ModelSpend>,
    #[serde(default)]
    pub stages: Vec<StageSpend>,
}

/// One ticket's spend: the SQL-produced ticket total plus per-request
/// subtotals (`request_id` ascending bytewise).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpendGroup {
    pub ticket_path: String,
    pub totals: RunSpend,
    pub requests: Vec<RequestSpend>,
}

/// One request's spend subtotal inside a ticket group. `request_id` is the
/// attribution TEXT value, verbatim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RequestSpend {
    pub request_id: String,
    pub totals: RunSpend,
}

/// One `(provider, model)` pair's factory-wide spend (cost descending,
/// model ascending — SQL-produced order).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelSpend {
    pub provider: String,
    pub model: String,
    pub totals: RunSpend,
}

/// One pipeline stage name's factory-wide spend (cost descending, name
/// ascending — SQL-produced order). Attribution rows whose `stage_id` has
/// no known name group under `unknown`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StageSpend {
    pub stage_name: String,
    pub totals: RunSpend,
}

/// Mirror of `contracts::EscalationDispositionV1` (owned by `runs` so the
/// DTO surface is self-contained; field-for-field identical).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EscalationDisposition {
    pub text: String,
    pub author: String,
    pub ruling: String,
    pub defect_digests: Vec<String>,
}

/// One timeline event. Internally tagged (`"kind"`), kebab-case variants;
/// JSON shape per event: `{"kind":"<variant>","at":"<rfc3339>", …fields in
/// declaration order}`. The v0 stage field named `kind` (deterministic vs
/// probabilistic) is renamed `stage_kind` to avoid colliding with the tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TimelineEvent {
    /// One merged pipeline stage (source: envelope stage records).
    Stage {
        at: DateTime<Utc>,
        stage_id: String,
        name: String,
        stage_kind: String,
        verdict: String,
        verdict_kind: String,
        attempts: u64,
        started_at: DateTime<Utc>,
        ended_at: DateTime<Utc>,
        execution_plane: Option<String>,
        defects: Vec<String>,
        artifacts: Vec<String>,
        model_invocations: Vec<ModelInvocation>,
        spend: Option<RunSpend>,
        schema_version: String,
    },
    /// One approvals-table row (run-level — approvals associate by
    /// `request_id` only; no stage association is invented).
    Approval {
        at: DateTime<Utc>,
        approval_id: String,
        gate: String,
        state: String,
        approver: Option<String>,
        approved_digest: Option<String>,
        consumer_key: Option<String>,
        state_changed_by: Option<String>,
        granted_at: DateTime<Utc>,
        state_changed_at: Option<DateTime<Utc>>,
    },
    /// One v2 consumption entry (run-level; exact duplicates deduplicate).
    Consumption {
        at: DateTime<Utc>,
        approval_id: String,
        gate: String,
        approved_digest: String,
        consumer_key: String,
        consumed_at: DateTime<Utc>,
    },
    /// Latest parseable record's `outcome.escalation` (run-level).
    Escalation {
        at: DateTime<Utc>,
        gate: String,
        iterations: u32,
        defects: Vec<String>,
        disposition: Option<EscalationDisposition>,
    },
    /// Latest parseable record's v2/v3 `outcome.disposition` (run-level).
    Disposition {
        at: DateTime<Utc>,
        artifact_digest: String,
        author: String,
        resolves_evidence_seq: u64,
        resolves_record_hash: String,
        /// MAMBO-8-03: the author's one-line reason, carried by v3
        /// records only. `None` on pre-v3 history — honestly absent,
        /// never derived from the rationale document.
        #[serde(skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
        /// MAMBO-8-01 (D6): `outcome.status` of the record that carries
        /// this disposition — the ruling as the evidence states it. A
        /// re-armed run's current queue sub-status is a different fact
        /// and must never be read as the decision.
        record_status: String,
    },
    /// A record whose outcome measures narrate a resume basis (SALSA-3-39
    /// `resume-basis: ` grammar; gap #74 adds the optional fresh-pin
    /// measure). Harvested from every parseable record; exact duplicates
    /// (same basis and pin) deduplicate keeping the earliest occurrence.
    Resume {
        at: DateTime<Utc>,
        /// The basis text after the `resume-basis: ` prefix
        /// (e.g. `HumanVerdict sha256:...`).
        basis: String,
        /// The fresh checkout pin after the `resume-pin: ` prefix
        /// (`<repo>@<sha>`), when the same record narrates one.
        pin: Option<String>,
    },
    /// A chain record that failed version dispatch or typed validation.
    UnreadableRecord {
        at: DateTime<Utc>,
        seq: i64,
        record_hash: String,
        detail: String,
    },
    /// Attribution rows whose `stage_id` matches no envelope stage.
    UnattributedStageSpend {
        at: DateTime<Utc>,
        stage_id: String,
        spend: RunSpend,
    },
}

// ---------------------------------------------------------------------------
// SALSA-3-18 fixed SQL. All statements are parameterized, static (two
// capability variants where noted), and SELECT-only; covered by
// `frozen_queries_are_selects` and the string-literal write-verb guard.
// ---------------------------------------------------------------------------

/// Q1 — the single-request header: the run-universe query with every
/// filterable leg bound to one id (single bind on all three legs). No ORDER
/// BY — at most one row exists.
fn show_run_query(ticket_path_projection: &str, with_dispatches: bool) -> String {
    let legs = dispatch_query_legs(with_dispatches, " WHERE request_id = $1::uuid");
    format!(
        "SELECT u.request_id::text AS request_id, \
         (extract(epoch FROM {first}) * 1000000)::bigint AS first_activity_at_us, \
         (extract(epoch FROM {last}) * 1000000)::bigint AS last_activity_at_us, \
         COALESCE(agg.record_count, 0)::bigint AS evidence_record_count, \
         latest.envelope AS latest_envelope, \
         first_record.envelope AS first_envelope, \
         i.risk_tier AS intake_risk_tier, \
         i.policy_rule AS intake_policy_rule, \
         {ticket_path_projection}, \
         (i.request_id IS NOT NULL) AS has_intake, \
         {fields} \
         FROM (SELECT request_id FROM evidence_records WHERE request_id = $1::uuid \
         UNION SELECT request_id FROM intake_records WHERE request_id = $1::uuid{union}) AS u \
         LEFT JOIN (SELECT request_id, min(inserted_at) AS first_activity_at, \
         max(inserted_at) AS last_activity_at, count(*)::bigint AS record_count, \
         max(seq) AS latest_seq, min(seq) AS first_seq FROM evidence_records WHERE request_id = $1::uuid \
         GROUP BY request_id) AS agg ON agg.request_id = u.request_id \
         LEFT JOIN evidence_records AS latest ON latest.seq = agg.latest_seq \
         LEFT JOIN evidence_records AS first_record ON first_record.seq = agg.first_seq \
         LEFT JOIN intake_records AS i ON i.request_id = u.request_id \
         {join}",
        first = legs.first_activity,
        last = legs.last_activity,
        fields = legs.fields,
        union = legs.universe_union,
        join = legs.join,
    )
}

/// Q3 — single-id run-level approvals (superset of `APPROVALS_SQL`'s
/// columns), deterministic order.
const SHOW_APPROVALS_SQL: &str = "SELECT approval_id::text AS approval_id, gate, state, approver, \
     approved_digest, consumer_key, state_changed_by, \
     (extract(epoch FROM granted_at) * 1000000)::bigint AS granted_at_us, \
     (extract(epoch FROM state_changed_at) * 1000000)::bigint AS state_changed_at_us \
     FROM approvals WHERE request_id = $1::uuid ORDER BY granted_at ASC, approval_id ASC";

/// Q4 — stage spend plus the SQL-produced request total in one statement;
/// `GROUPING(stage_id)` is the explicit discriminator. `$1` is canonical
/// UUID text bound against the TEXT column. The `()` grouping set yields
/// exactly one all-zero row over zero input rows.
const SHOW_SPEND_SQL: &str = "SELECT GROUPING(stage_id)::int AS is_request_total, stage_id, \
     coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
     coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
     coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
     coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
     count(*)::bigint AS invocations \
     FROM model_gateway_attribution WHERE request_id = $1 \
     GROUP BY GROUPING SETS ((stage_id), ()) \
     ORDER BY is_request_total ASC, stage_id ASC";

/// Q5 (column-present variant) — grouped ticket/request totals in one
/// statement; `GROUPING(request_id)` is the explicit discriminator.
/// `intake_records.request_id` is PRIMARY KEY, so the LEFT JOIN cannot
/// multiply rows and preserves every attribution row.
const SPEND_GROUPS_PRESENT_SQL: &str = "SELECT GROUPING(request_id)::int AS is_ticket_total, ticket_path, request_id, \
     coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
     coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
     coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
     coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
     count(*)::bigint AS invocations \
     FROM (SELECT coalesce(nullif(i.declared_ticket_path, ''), 'unknown') AS ticket_path, \
     a.request_id, a.cost_usd, a.input_tokens, a.cached_input_tokens, a.output_tokens \
     FROM model_gateway_attribution a \
     LEFT JOIN intake_records i ON i.request_id::text = a.request_id) AS t \
     GROUP BY GROUPING SETS ((ticket_path, request_id), (ticket_path)) \
     ORDER BY (ticket_path = 'unknown') ASC, ticket_path ASC, is_ticket_total ASC, request_id ASC";

/// Q5 (column-absent variant) — selected by Q0; never names the column and
/// drops the join entirely (its only purpose is path resolution).
const SPEND_GROUPS_ABSENT_SQL: &str = "SELECT GROUPING(request_id)::int AS is_ticket_total, ticket_path, request_id, \
     coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
     coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
     coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
     coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
     count(*)::bigint AS invocations \
     FROM (SELECT 'unknown'::text AS ticket_path, \
     a.request_id, a.cost_usd, a.input_tokens, a.cached_input_tokens, a.output_tokens \
     FROM model_gateway_attribution a) AS t \
     GROUP BY GROUPING SETS ((ticket_path, request_id), (ticket_path)) \
     ORDER BY (ticket_path = 'unknown') ASC, ticket_path ASC, is_ticket_total ASC, request_id ASC";

/// Q6 — the grand total; byte-identical aggregate expressions to the AC2
/// direct-SQL reconciliation query. One row even over zero input rows.
const SPEND_TOTAL_SQL: &str = "SELECT coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
     coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
     coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
     coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
     count(*)::bigint AS invocations \
     FROM model_gateway_attribution";

/// Spend-by-model roll-up: `SPEND_TOTAL_SQL`'s exact aggregate expressions
/// grouped by the attribution `(provider, model)` pair. SQL produces the
/// ordering (cost descending, model ascending). `SELECT` only.
const SPEND_MODELS_SQL: &str = "SELECT provider, model, \
     coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
     coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
     coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
     coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
     count(*)::bigint AS invocations \
     FROM model_gateway_attribution \
     GROUP BY provider, model \
     ORDER BY cost_usd DESC, model ASC";

/// Spend-by-stage roll-up: `SPEND_TOTAL_SQL`'s exact aggregate expressions
/// grouped by stage name. The `stage_id` → `stage_name` label map is bound
/// as two parallel text arrays ([`RunsStore::stage_name_map`] builds it;
/// ids are unique so the LEFT JOIN cannot multiply rows); attribution rows
/// with no mapped stage id group under `unknown`. `SELECT` only.
const SPEND_STAGES_SQL: &str = "SELECT coalesce(m.stage_name, 'unknown') AS stage_name, \
     coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
     coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
     coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
     coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
     count(*)::bigint AS invocations \
     FROM model_gateway_attribution a \
     LEFT JOIN unnest($1::text[], $2::text[]) AS m(stage_id, stage_name) \
     ON m.stage_id = a.stage_id \
     GROUP BY 1 \
     ORDER BY cost_usd DESC, stage_name ASC";

/// Stage-name source A: the execution-state workflow table. Queried only
/// after the capability probe confirmed the table exists (schemas
/// predating SALSA-2-11's execution plane lack it). `SELECT` only.
const STAGE_NAMES_OPERATIONS_SQL: &str =
    "SELECT stage_id::text AS stage_id, stage_name FROM execution_operations";

/// Stage-name source B: every stored evidence envelope (all schema
/// versions carry `stages[].stage_id` and `stages[].name`). Decoded
/// tolerantly in Rust — unreadable envelopes are skipped, never errors.
const STAGE_NAMES_ENVELOPES_SQL: &str = "SELECT envelope FROM evidence_records";

/// SALSA-3-33 — one ticket's cumulative spend: `SPEND_TOTAL_SQL`'s exact
/// aggregate expressions restricted to the ticket's request ids
/// (`model_gateway_attribution.request_id` is TEXT; bound as a text
/// array). One row even over zero input rows.
const TICKET_SPEND_SQL: &str = "SELECT coalesce(sum(cost_usd), 0)::float8 AS cost_usd, \
     coalesce(sum(input_tokens), 0)::bigint AS input_tokens, \
     coalesce(sum(cached_input_tokens), 0)::bigint AS cached_input_tokens, \
     coalesce(sum(output_tokens), 0)::bigint AS output_tokens, \
     count(*)::bigint AS invocations \
     FROM model_gateway_attribution WHERE request_id = ANY($1)";

/// Q8 — one CAS artifact row for dashboard serving, keyed by exact digest.
const ARTIFACT_CONTENT_SQL: &str = "SELECT content, media_type FROM artifacts WHERE digest = $1";

/// Lineage: every execution request a planning run dispatched, in dispatch
/// order. Queried only after the capability probe confirmed the table
/// exists (schemas predating SALSA-3-33 lack it).
const DISPATCHED_EXECUTIONS_SQL: &str = "SELECT request_id::text AS request_id \
     FROM execution_dispatches WHERE planning_request_id = $1::uuid \
     ORDER BY dispatched_at ASC, request_id ASC";

/// MAMBO-5-04 — the newest stored envelope per requested run, one batched
/// query for the whole listing. Decoded tolerantly in Rust (an unreadable
/// envelope yields no stage facts, never an error). `SELECT` only.
///
/// MAMBO-8-01 (D11) — the same statement now also carries the head of the
/// disposition rationale, so a listing row can answer *why* a run was
/// ruled on without a second read. The join stays inside the one query:
/// the inner `DISTINCT ON` still picks the newest envelope per run, and
/// only those few rows are matched against the CAS.
///
/// Two deliberate choices keep this total — a malformed row must never
/// fault the whole floor:
/// - the digest is lifted with a POSIX match over `encode(envelope,
///   'escape')`, which cannot raise the way `convert_from`/`::jsonb`
///   can on a non-UTF-8 or non-JSON envelope; no match yields `NULL`,
///   the `LEFT JOIN` yields no artifact, and the preview says `—`.
///   `artifact_digest` is the disposition's field alone in every
///   envelope schema version, so the match is unambiguous.
/// - the excerpt is a *byte* slice of the stored content, decoded (and
///   trimmed back to a character boundary) in Rust, so a binary or
///   truncated artifact cannot raise either.
const LATEST_ENVELOPES_SQL: &str = "SELECT latest.request_id, latest.envelope, \
     substring(rationale.content FROM 1 FOR 600) AS rationale \
     FROM (SELECT DISTINCT ON (request_id) \
     request_id::text AS request_id, envelope \
     FROM evidence_records WHERE request_id = ANY($1::uuid[]) \
     ORDER BY request_id ASC, seq DESC) AS latest \
     LEFT JOIN artifacts AS rationale \
     ON rationale.digest = substring(encode(latest.envelope, 'escape') \
     FROM '\"artifact_digest\"[[:space:]]*:[[:space:]]*\"(sha256:[0-9a-f]{64})\"') \
     ORDER BY latest.request_id ASC";

/// MAMBO-5-04 — durable per-stage operation rows for the requested runs.
/// A row appears in state `dispatched` before the stage runner is invoked,
/// so a stage in progress is visible before its first evidence lands.
/// Queried only after the capability probe confirmed the table exists
/// (schemas predating SALSA-2-11's execution plane lack it). `SELECT` only.
const STAGE_OPERATIONS_SQL: &str = "SELECT request_id::text AS request_id, \
     stage_name, attempt::bigint AS attempt, state, stage_verdict, \
     (extract(epoch FROM created_at) * 1000000)::bigint AS dispatched_at_us, \
     (extract(epoch FROM completed_at) * 1000000)::bigint AS completed_at_us \
     FROM execution_operations WHERE request_id = ANY($1::uuid[]) \
     ORDER BY created_at ASC, request_id ASC, stage_name ASC, attempt ASC";

// ---------------------------------------------------------------------------
// SALSA-3-33 ticket-status DTO contract + pure derivation internals. Serde
// field order = declaration order = frozen JSON key order; do not reorder.
// ---------------------------------------------------------------------------

/// What [`RunsStore::ticket_status`] resolves a selector into. Only the
/// `Status` arm carries data worth serializing; the other two are
/// adapter-rendered (clean no-runs report, ambiguity refusal).
#[derive(Debug, Clone, PartialEq)]
pub enum TicketStatusOutcome {
    Status(TicketStatus),
    NoRuns {
        ticket: String,
    },
    Ambiguous {
        ticket: String,
        candidates: Vec<String>,
    },
}

/// One ticket's rollup: every run in dispatch order, the current run, the
/// cumulative spend, and open escalations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TicketStatus {
    pub ticket_path: String,
    pub runs: Vec<TicketStatusRun>,
    pub current: Option<CurrentRun>,
    pub spend: RunSpend,
    pub open_escalations: Vec<OpenEscalation>,
}

impl TicketStatus {
    /// The clean zero-run rollup (what a no-runs ticket serializes as).
    #[must_use]
    pub fn empty(ticket_path: &str) -> Self {
        Self {
            ticket_path: ticket_path.to_owned(),
            runs: Vec::new(),
            current: None,
            spend: RunSpend::zero(),
            open_escalations: Vec::new(),
        }
    }
}

/// One run inside a ticket rollup. `take` numbers execution runs 1..N in
/// dispatch order; non-execution runs (planning et al.) carry no take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TicketStatusRun {
    pub take: Option<i64>,
    pub current: bool,
    pub summary: RunSummary,
}

/// The highlighted current run: the latest execution run when one exists,
/// else the latest run overall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurrentRun {
    pub request_id: String,
    pub take: Option<i64>,
    pub queue: Queue,
    pub sub_status: SubStatus,
    pub stage: Option<CurrentStage>,
}

/// The current run's latest timeline stage and its attempt count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CurrentStage {
    pub name: String,
    pub verdict: String,
    pub attempts: u64,
}

/// One open escalation: an escalated run and the gate it is parked at
/// (the sub-status label, `escalated:<gate>` form included verbatim).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenEscalation {
    pub request_id: String,
    pub gate: String,
}

/// What [`resolve_ticket_selector`] decides.
enum TicketSelection {
    Path(String),
    Ambiguous(Vec<String>),
    None,
}

/// Resolves a selector against the distinct known ticket paths. An exact
/// path match always wins; otherwise the selector is a case-insensitive
/// short id matched against the final path segment — equal to it, or a
/// prefix of it ending at a `-` or `.` boundary (so `salsa-3-2` never
/// matches `SALSA-3-27-…`). Candidates come back sorted.
fn resolve_ticket_selector(selector: &str, summaries: &[RunSummary]) -> TicketSelection {
    let mut paths: Vec<&str> = summaries
        .iter()
        .map(|summary| summary.ticket_path.as_str())
        .filter(|path| *path != UNKNOWN)
        .collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.contains(&selector) {
        return TicketSelection::Path(selector.to_owned());
    }
    let needle = selector.to_ascii_lowercase();
    let mut matches: Vec<String> = paths
        .iter()
        .filter(|path| short_id_matches(path, &needle))
        .map(|path| (*path).to_owned())
        .collect();
    match matches.len() {
        0 => TicketSelection::None,
        1 => TicketSelection::Path(matches.remove(0)),
        _ => TicketSelection::Ambiguous(matches),
    }
}

/// Case-insensitive short-id match against the final path segment.
fn short_id_matches(path: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return false;
    }
    let stem = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    if stem == needle_lower {
        return true;
    }
    match stem.strip_prefix(needle_lower) {
        Some(rest) => rest.starts_with('-') || rest.starts_with('.'),
        None => false,
    }
}

/// Numbers execution runs 1..N over runs already in dispatch order, and
/// marks the current run: the latest execution run, else the latest run
/// overall. Returns the runs and the current index (`None` only for an
/// empty slice, which callers never produce).
fn assign_takes(runs: Vec<RunSummary>) -> (Vec<TicketStatusRun>, Option<usize>) {
    let mut take = 0_i64;
    let mut out: Vec<TicketStatusRun> = runs
        .into_iter()
        .map(|summary| {
            let run_take = (summary.workflow_type == "execute").then(|| {
                take += 1;
                take
            });
            TicketStatusRun {
                take: run_take,
                current: false,
                summary,
            }
        })
        .collect();
    let current = out
        .iter()
        .rposition(|run| run.summary.workflow_type == "execute")
        .or_else(|| out.len().checked_sub(1));
    if let Some(index) = current {
        out[index].current = true;
    }
    (out, current)
}

/// The latest stage of a timeline (the events are totally ordered).
fn latest_stage(events: &[TimelineEvent]) -> Option<CurrentStage> {
    events.iter().rev().find_map(|event| match event {
        TimelineEvent::Stage {
            name,
            verdict,
            attempts,
            ..
        } => Some(CurrentStage {
            name: name.clone(),
            verdict: verdict.clone(),
            attempts: *attempts,
        }),
        _ => None,
    })
}

// ---------------------------------------------------------------------------
// SALSA-3-18 derivation internals (pure; unit-tested without a database).
// ---------------------------------------------------------------------------

/// One decoded Q3 row.
struct ApprovalDetailRow {
    approval_id: String,
    gate: String,
    state: String,
    approver: Option<String>,
    approved_digest: Option<String>,
    consumer_key: Option<String>,
    state_changed_by: Option<String>,
    granted_at: DateTime<Utc>,
    state_changed_at: Option<DateTime<Utc>>,
}

impl ApprovalDetailRow {
    fn decode(row: &PgRow, request_id: &str) -> Result<Self, RunsError> {
        let granted_at_us: i64 = row.try_get("granted_at_us")?;
        let state_changed_at_us: Option<i64> = row.try_get("state_changed_at_us")?;
        Ok(Self {
            approval_id: row.try_get("approval_id")?,
            gate: row.try_get("gate")?,
            state: row.try_get("state")?,
            approver: row.try_get("approver")?,
            approved_digest: row.try_get("approved_digest")?,
            consumer_key: row.try_get("consumer_key")?,
            state_changed_by: row.try_get("state_changed_by")?,
            granted_at: micros_to_datetime(granted_at_us, "granted_at", request_id)?,
            state_changed_at: state_changed_at_us
                .map(|micros| micros_to_datetime(micros, "state_changed_at", request_id))
                .transpose()?,
        })
    }
}

/// One decoded Q4 stage row (`is_request_total = 0`).
struct StageSpendRow {
    stage_id: String,
    spend: RunSpend,
}

/// One decoded Q5 row.
struct SpendGroupRow {
    is_ticket_total: i32,
    ticket_path: String,
    request_id: Option<String>,
    spend: RunSpend,
}

/// A record's parse outcome for timeline derivation: dispatch by declared
/// `schema_version` exactly as the evidence validator does.
enum RecordParse {
    Parsed {
        envelope: LatestEnvelope,
        /// Raw stage names an unknown-name normalization replaced, keyed
        /// by lowercased `stage_id` — the timeline patches them back so
        /// the operator sees the written name verbatim.
        raw_stage_names: HashMap<String, String>,
    },
    Unreadable {
        detail: String,
    },
}

fn parse_timeline_record(bytes: &[u8]) -> RecordParse {
    // An undeclared/unsupported version gets the frozen detail spelling;
    // every other failure carries the validator's error text.
    if let Ok(probe) = serde_json::from_slice::<EvidenceSchemaVersionProbe>(bytes) {
        let version = probe.schema_version;
        if version != EVIDENCE_SCHEMA_VERSION
            && version != EVIDENCE_SCHEMA_VERSION_V1
            && version != EVIDENCE_SCHEMA_VERSION_V2
            && version != EVIDENCE_SCHEMA_VERSION_V3
            && version != PROGRAM_EVIDENCE_SCHEMA_VERSION
        {
            return RecordParse::Unreadable {
                detail: format!("unsupported schema_version {version}"),
            };
        }
    }
    let (bytes, raw_stage_names) = tolerate_unknown_stage_names(bytes);
    if let Err(error) = evidence::validate_declared(&bytes) {
        return RecordParse::Unreadable {
            detail: error.to_string(),
        };
    }
    // validate_declared accepted the bytes, so this decode cannot fail;
    // fail closed to unreadable anyway rather than panic.
    match LatestEnvelope::parse(&bytes) {
        Some(envelope) => RecordParse::Parsed {
            envelope,
            raw_stage_names,
        },
        None => RecordParse::Unreadable {
            detail: "declared schema_version failed typed decoding".to_owned(),
        },
    }
}

/// The §6.4 composite order key: (`at`, kind rank, stable id), ascending,
/// stable sort. Text ids compare bytewise; the unreadable kind orders by
/// `seq` numerically (ranks never mix id shapes).
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum EventOrderId {
    Seq(i64),
    Text(String),
}

fn event_order_key(event: &TimelineEvent) -> (DateTime<Utc>, u8, EventOrderId) {
    match event {
        TimelineEvent::Stage { at, stage_id, .. } => (*at, 0, EventOrderId::Text(stage_id.clone())),
        TimelineEvent::Approval {
            at, approval_id, ..
        } => (*at, 1, EventOrderId::Text(approval_id.clone())),
        TimelineEvent::Consumption {
            at, approval_id, ..
        } => (*at, 2, EventOrderId::Text(approval_id.clone())),
        TimelineEvent::Escalation { at, gate, .. } => (*at, 3, EventOrderId::Text(gate.clone())),
        TimelineEvent::Disposition {
            at,
            artifact_digest,
            ..
        } => (*at, 4, EventOrderId::Text(artifact_digest.clone())),
        TimelineEvent::UnreadableRecord { at, seq, .. } => (*at, 5, EventOrderId::Seq(*seq)),
        TimelineEvent::UnattributedStageSpend { at, stage_id, .. } => {
            (*at, 6, EventOrderId::Text(stage_id.clone()))
        }
        TimelineEvent::Resume { at, basis, .. } => (*at, 7, EventOrderId::Text(basis.clone())),
    }
}

/// The SALSA-3-39 resume-basis measure prefix (mirrors orchestration's
/// grammar constant; runs reads stored envelope JSON and must not depend
/// on the orchestration crate).
const RESUME_BASIS_PREFIX: &str = "resume-basis: ";
/// The gap #74 fresh-checkout-pin measure prefix (same mirroring rule).
const RESUME_PIN_PREFIX: &str = "resume-pin: ";

/// Assembles the timeline and spend mapping from already-fetched inputs.
/// Pure: every rule here (stage merge/replacement, unreadable degradation,
/// consumption dedupe, escalation/disposition harvest, attribution
/// matching, total order) is unit-tested without a database.
fn assemble_run_detail(
    summary: RunSummary,
    records: &[EvidenceRecord],
    approvals: Vec<ApprovalDetailRow>,
    stage_spend: Vec<StageSpendRow>,
    request_total: RunSpend,
) -> RunDetail {
    // Stage merge: identity = stage_id; a later record carrying an
    // already-seen stage_id replaces the earlier stage's entire content
    // (append-history semantics); empty `stages: []` removes nothing.
    let mut stages: HashMap<String, TimelineEvent> = HashMap::new();
    let mut consumptions: Vec<EvidenceConsumptionV2> = Vec::new();
    let mut resumes: Vec<TimelineEvent> = Vec::new();
    let mut unreadables: Vec<TimelineEvent> = Vec::new();
    let mut latest_parsed: Option<LatestEnvelope> = None;
    // Running maximum `at` among record-derived events (stage started_at,
    // consumption consumed_at) from parseable records processed so far —
    // the unreadable-record `at` rule.
    let mut max_record_event_at: Option<DateTime<Utc>> = None;

    for record in records {
        match parse_timeline_record(&record.envelope) {
            RecordParse::Parsed {
                envelope,
                raw_stage_names,
            } => {
                for mut event in envelope.stage_events() {
                    let TimelineEvent::Stage {
                        started_at,
                        stage_id,
                        name,
                        ..
                    } = &mut event
                    else {
                        continue;
                    };
                    // An unknown-name normalization substituted a
                    // placeholder; render the written name verbatim.
                    if let Some(raw) = raw_stage_names.get(stage_id.as_str()) {
                        raw.clone_into(name);
                    }
                    let started_at = *started_at;
                    let key = stage_id.clone();
                    max_record_event_at =
                        Some(max_record_event_at.map_or(started_at, |max| max.max(started_at)));
                    stages.insert(key, event);
                }
                for entry in envelope.consumption_entries() {
                    max_record_event_at = Some(
                        max_record_event_at
                            .map_or(entry.consumed_at, |max| max.max(entry.consumed_at)),
                    );
                    // Exact duplicates (all five fields equal) deduplicate.
                    if !consumptions.contains(entry) {
                        consumptions.push(entry.clone());
                    }
                }
                // Resume harvest (SALSA-3-39 / gap #74): any record whose
                // outcome measures narrate a resume basis contributes one
                // event per basis measure; the same record's pin measure
                // (when present) rides along. Resumed runs narrate the same
                // measures on both narration and terminal records — exact
                // duplicates (basis + pin) keep the earliest occurrence.
                let measures = envelope.outcome_measures();
                let pin = measures
                    .iter()
                    .find_map(|measure| measure.strip_prefix(RESUME_PIN_PREFIX))
                    .map(str::to_owned);
                for basis in measures
                    .iter()
                    .filter_map(|measure| measure.strip_prefix(RESUME_BASIS_PREFIX))
                {
                    let duplicate = resumes.iter().any(|event| {
                        matches!(
                            event,
                            TimelineEvent::Resume {
                                basis: seen_basis,
                                pin: seen_pin,
                                ..
                            } if seen_basis == basis && *seen_pin == pin
                        )
                    });
                    if !duplicate {
                        resumes.push(TimelineEvent::Resume {
                            at: envelope
                                .max_stage_ended_at()
                                .unwrap_or(summary.last_activity_at),
                            basis: basis.to_owned(),
                            pin: pin.clone(),
                        });
                    }
                }
                latest_parsed = Some(envelope);
            }
            RecordParse::Unreadable { detail } => {
                unreadables.push(TimelineEvent::UnreadableRecord {
                    at: max_record_event_at.unwrap_or(summary.first_activity_at),
                    seq: record.seq,
                    record_hash: record.record_hash.clone(),
                    detail,
                });
            }
        }
    }

    let mut events: Vec<TimelineEvent> = Vec::new();

    // Attribution attaches by exact (request-scoped) stage_id text match;
    // unmatched rows stay visible as unattributed-stage-spend events.
    for row in stage_spend {
        if let Some(TimelineEvent::Stage { spend, .. }) = stages.get_mut(&row.stage_id) {
            *spend = Some(row.spend);
        } else {
            events.push(TimelineEvent::UnattributedStageSpend {
                at: summary.last_activity_at,
                stage_id: row.stage_id,
                spend: row.spend,
            });
        }
    }
    events.extend(stages.into_values());

    for row in approvals {
        events.push(TimelineEvent::Approval {
            at: row.granted_at,
            approval_id: row.approval_id,
            gate: row.gate,
            state: row.state,
            approver: row.approver,
            approved_digest: row.approved_digest,
            consumer_key: row.consumer_key,
            state_changed_by: row.state_changed_by,
            granted_at: row.granted_at,
            state_changed_at: row.state_changed_at,
        });
    }

    for entry in consumptions {
        events.push(TimelineEvent::Consumption {
            at: entry.consumed_at,
            approval_id: entry.approval_id.to_string(),
            gate: entry.gate,
            approved_digest: entry.approved_digest,
            consumer_key: entry.consumer_key,
            consumed_at: entry.consumed_at,
        });
    }

    // Escalation and disposition: latest parseable record's outcome only.
    if let Some(latest) = &latest_parsed {
        if let Some((gate, iterations, defects, disposition)) = latest.escalation_parts() {
            events.push(TimelineEvent::Escalation {
                at: latest
                    .max_stage_ended_at()
                    .unwrap_or(summary.last_activity_at),
                gate,
                iterations,
                defects,
                disposition,
            });
        }
        if let Some(resolution) = latest.disposition_resolution() {
            events.push(TimelineEvent::Disposition {
                at: summary.last_activity_at,
                artifact_digest: resolution.artifact_digest.clone(),
                author: resolution.author.clone(),
                resolves_evidence_seq: resolution.resolves_evidence_seq,
                resolves_record_hash: resolution.resolves_record_hash.clone(),
                record_status: latest.outcome_status().as_str().to_owned(),
                summary: resolution.summary.clone(),
            });
        }
    }

    events.extend(resumes);
    events.extend(unreadables);
    events.sort_by_key(event_order_key);

    RunDetail {
        summary,
        events,
        spend: request_total,
    }
}

/// Maps Q5 rows into groups preserving SQL order exactly: within a ticket,
/// request rows (`is_ticket_total = 0`) precede the single ticket-total row
/// (`= 1`), which closes the group. Rust groups — it never sums.
fn group_spend_rows(rows: Vec<SpendGroupRow>) -> Result<Vec<SpendGroup>, RunsError> {
    let mut groups: Vec<SpendGroup> = Vec::new();
    let mut pending: Vec<RequestSpend> = Vec::new();
    for row in rows {
        if row.is_ticket_total == 0 {
            let request_id = row.request_id.ok_or_else(|| {
                RunsError::Corrupt(format!(
                    "spend: request-subtotal row for ticket {:?} with NULL request_id",
                    row.ticket_path
                ))
            })?;
            pending.push(RequestSpend {
                request_id,
                totals: row.spend,
            });
        } else {
            groups.push(SpendGroup {
                ticket_path: row.ticket_path,
                totals: row.spend,
                requests: std::mem::take(&mut pending),
            });
        }
    }
    if !pending.is_empty() {
        return Err(RunsError::Corrupt(
            "spend: request-subtotal rows without a closing ticket-total row".to_owned(),
        ));
    }
    Ok(groups)
}

fn evidence_error_to_runs(error: EvidenceError) -> RunsError {
    match error {
        EvidenceError::Database(inner) => RunsError::Database(inner),
        other => RunsError::Corrupt(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn program_summary(last_activity: i64) -> RunSummary {
        let at = DateTime::from_timestamp(last_activity, 0).expect("test timestamp");
        RunSummary {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: "program".to_owned(),
            ticket_path: "docs/epics/test.md".to_owned(),
            risk_tier: "T2".to_owned(),
            queue: Queue::Terminal,
            sub_status: SubStatus::Rejected,
            first_activity_at: at,
            last_activity_at: at,
            evidence_record_count: 2,
        }
    }

    fn generation(
        suffix: &str,
        status: &str,
        step: &str,
        enqueued: i64,
        updated: i64,
    ) -> ProgramGeneration {
        let program = "01900000-0000-7000-8000-000000000001";
        let run_key = format!("{program}--{suffix}");
        ProgramGeneration {
            activity: ProgramActivity {
                label: program_generation_label(&run_key, program),
                run_key,
                workflow: "program-decomposition".to_owned(),
                status: status.to_owned(),
                step: step.to_owned(),
                updated_at: DateTime::from_timestamp(updated, 0).expect("test timestamp"),
            },
            enqueued_at: DateTime::from_timestamp(enqueued, 0).expect("test timestamp"),
        }
    }

    #[test]
    fn active_derived_rework_reopens_rejected_program_parent() {
        let mut summary = program_summary(10);
        let active = generation(
            "decomposition-retry-1",
            "in_flight",
            "decomposition-running",
            20,
            30,
        );
        reconcile_program_generation(&mut summary, &[active]);

        assert_eq!(summary.queue, Queue::InFlight);
        assert_eq!(summary.sub_status, SubStatus::Planning);
        assert_eq!(summary.last_activity_at.timestamp(), 30);
        let activity = summary.program_activity.expect("activity attached");
        assert_eq!(activity.label, "decomposition rework 1");
        assert_eq!(activity.step, "decomposition-running");
    }

    #[test]
    fn newer_terminal_evidence_and_newer_generation_order_win() {
        let active = generation(
            "decomposition-1",
            "in_flight",
            "decomposition-running",
            20,
            30,
        );
        let terminal = generation(
            "decomposition-retry-1",
            "terminal",
            "decomposition-planned",
            40,
            50,
        );
        let mut stale = program_summary(10);
        reconcile_program_generation(&mut stale, &[active.clone(), terminal]);
        assert_eq!(stale.queue, Queue::Terminal);
        assert_eq!(stale.sub_status, SubStatus::Rejected);
        assert_eq!(
            stale.program_activity.expect("newest generation").label,
            "decomposition rework 1"
        );

        let mut evidence_newer = program_summary(60);
        reconcile_program_generation(&mut evidence_newer, &[active]);
        assert_eq!(evidence_newer.queue, Queue::Terminal);
        assert_eq!(evidence_newer.last_activity_at.timestamp(), 60);
    }

    fn v0_envelope(status: &str, extra_outcome: serde_json::Value) -> Vec<u8> {
        let mut outcome = json!({ "status": status });
        if let Some(object) = extra_outcome.as_object() {
            for (key, value) in object {
                outcome[key] = value.clone();
            }
        }
        serde_json::to_vec(&json!({
            "schema_version": "evidence-envelope.v0",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": [],
            "policy": { "risk_tier": "T1", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": outcome,
        }))
        .expect("serializable fixture")
    }

    fn v1_envelope(
        request_type: &str,
        status: &str,
        outcome_extra: serde_json::Value,
        approvals: Option<serde_json::Value>,
    ) -> Vec<u8> {
        let mut outcome = json!({ "status": status });
        if let Some(object) = outcome_extra.as_object() {
            for (key, value) in object {
                outcome[key] = value.clone();
            }
        }
        let mut envelope = json!({
            "schema_version": "evidence-envelope.v1",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "request_type": request_type,
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": [],
            "policy": { "risk_tier": "T2", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": outcome,
        });
        if let Some(approvals) = approvals {
            envelope["approvals"] = approvals;
        }
        serde_json::to_vec(&envelope).expect("serializable fixture")
    }

    fn v2_envelope(
        request_type: &str,
        status: &str,
        outcome_extra: serde_json::Value,
        consumptions: Option<serde_json::Value>,
    ) -> Vec<u8> {
        let mut outcome = json!({ "status": status });
        if let Some(object) = outcome_extra.as_object() {
            for (key, value) in object {
                outcome[key] = value.clone();
            }
        }
        let mut envelope = json!({
            "schema_version": "evidence-envelope.v2",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "request_type": request_type,
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": [],
            "policy": { "risk_tier": "T3", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": outcome,
        });
        if let Some(consumptions) = consumptions {
            envelope["consumptions"] = consumptions;
        }
        serde_json::to_vec(&envelope).expect("serializable fixture")
    }

    fn classify(bytes: &[u8]) -> EnvelopeClassification {
        classify_envelope(bytes, &[])
    }

    fn program_envelope(
        status: &str,
        outcome_extra: serde_json::Value,
        consumptions: Option<serde_json::Value>,
    ) -> Vec<u8> {
        let mut outcome = json!({ "status": status });
        if let Some(object) = outcome_extra.as_object() {
            for (key, value) in object {
                outcome[key] = value.clone();
            }
        }
        let mut envelope = json!({
            "schema_version": "program-evidence.v0",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "provenance": { "workflow_version": "program.v1", "policy_version": "risk-tiers.v0" },
            "stages": [],
            "policy": { "risk_tier": "T2", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": outcome,
        });
        if let Some(consumptions) = consumptions {
            envelope["consumptions"] = consumptions;
        }
        serde_json::to_vec(&envelope).expect("serializable fixture")
    }

    fn run_row(evidence_record_count: i64, latest: Option<Vec<u8>>, has_intake: bool) -> RunRow {
        RunRow {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            first_activity_at_us: Some(1_767_200_000_000_000),
            last_activity_at_us: Some(1_767_200_600_000_000),
            evidence_record_count,
            latest_envelope: latest,
            first_envelope: None,
            intake_risk_tier: None,
            intake_policy_rule: None,
            ticket_path: None,
            has_intake,
            dispatch_ticket_path: None,
            dispatch_risk_tier: None,
            has_dispatch: false,
            planning_request_id: None,
        }
    }

    // --- decision table, first match wins -----------------------------

    #[test]
    fn intake_row_without_evidence_is_in_flight_planning() {
        // Amendment E3.
        let summary = summarize_run(run_row(0, None, true), &[]).expect("classifies");
        assert_eq!(summary.queue, Queue::InFlight);
        assert_eq!(summary.sub_status, SubStatus::Planning);
        assert_eq!(summary.workflow_type, UNKNOWN);
        assert_eq!(summary.risk_tier, UNKNOWN);
    }

    /// A fresh admission classifies from its own recorded policy rule
    /// before the first envelope lands — a program run renders as a
    /// program (pipeline strip and all) from the moment it is admitted.
    #[test]
    fn intake_policy_rule_classifies_a_fresh_run() {
        for (rule, expected) in [
            ("intake.program.declared-paths.t0@risk-tiers.v0", "program"),
            ("intake.plan.declared-paths.t2@risk-tiers.v0", "plan"),
            ("intake.other.rule@risk-tiers.v0", UNKNOWN),
            ("not-an-intake-rule", UNKNOWN),
        ] {
            let mut row = run_row(0, None, true);
            row.intake_policy_rule = Some(rule.to_owned());
            let summary = summarize_run(row, &[]).expect("classifies");
            assert_eq!(summary.workflow_type, expected, "rule {rule:?}");
            assert_eq!(summary.queue, Queue::InFlight);
            assert_eq!(summary.sub_status, SubStatus::Planning);
        }
    }

    #[test]
    fn a_program_chain_stays_a_program_after_a_generic_disposition_record() {
        // Gap #115: operator dispositions (escalation resolutions, budget
        // grants) land on a program chain in the generic envelope schema.
        // The chain's kind is pinned by its FIRST record — the latest
        // record still decides queue/sub-status, but must not reclassify
        // the workflow and drop the program from the dashboard picker.
        let mut row = run_row(
            5,
            Some(v2_envelope("plan", "rejected", json!({}), None)),
            true,
        );
        row.first_envelope = Some(program_envelope("pending", json!({}), None));
        let summary = summarize_run(row, &[]).expect("classifies");
        assert_eq!(summary.workflow_type, "program");
        // Queue semantics are unchanged: the latest record still rules.
        assert_eq!(summary.queue, Queue::Terminal);
        assert_eq!(summary.sub_status, SubStatus::Rejected);
    }

    #[test]
    fn unreadable_envelope_is_escalated_unreadable() {
        let classification = classify(b"not json");
        assert_eq!(classification.queue, Queue::Escalated);
        assert_eq!(classification.sub_status, SubStatus::Unreadable);
        assert_eq!(classification.workflow_type, None);
        assert_eq!(classification.risk_tier, None);
    }

    #[test]
    fn valid_json_failing_contract_validation_is_unreadable() {
        // Declares v1 but request_id is not UUIDv7 ⇒ validate_declared fails.
        let bytes = br#"{"schema_version":"evidence-envelope.v1","request_id":"550e8400-e29b-41d4-a716-446655440000","request_type":"plan","provenance":{"workflow_version":"t","policy_version":"t"},"stages":[],"policy":{"risk_tier":"T1","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"outcome":{"status":"pending"}}"#;
        let classification = classify(bytes);
        assert_eq!(classification.queue, Queue::Escalated);
        assert_eq!(classification.sub_status, SubStatus::Unreadable);
    }

    #[test]
    fn escalated_with_diagnosis_uses_gate_verbatim() {
        let bytes = v0_envelope(
            "escalated",
            json!({ "escalation": { "gate": "plan-approval", "iterations": 3, "defects": [] } }),
        );
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::Escalated);
        assert_eq!(
            classification.sub_status,
            SubStatus::EscalationGate("plan-approval".to_owned())
        );
    }

    #[test]
    fn escalated_without_diagnosis_is_escalated_unknown() {
        // v0 validator gap: escalated with no escalation record.
        let bytes = v0_envelope("escalated", json!({}));
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::Escalated);
        assert_eq!(classification.sub_status, SubStatus::Unknown);
        assert_eq!(classification.sub_status.label(), UNKNOWN);
    }

    #[test]
    fn abandoned_is_terminal_abandoned() {
        let bytes = v2_envelope("plan", "abandoned", json!({}), None);
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::Terminal);
        assert_eq!(classification.sub_status, SubStatus::Abandoned);
    }

    #[test]
    fn rejected_is_terminal_rejected() {
        let bytes = v0_envelope("rejected", json!({}));
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::Terminal);
        assert_eq!(classification.sub_status, SubStatus::Rejected);
    }

    #[test]
    fn pending_with_consumptions_is_in_flight_execution_dispatched() {
        let bytes = v2_envelope(
            "plan",
            "pending",
            json!({}),
            Some(json!([{
                "approval_id": "01900000-0000-7000-8000-00000000000a",
                "gate": "plan-approval",
                "approved_digest": format!("sha256:{}", "a".repeat(64)),
                "consumer_key": "builder",
                "consumed_at": "2026-11-30T16:00:00Z",
            }])),
        );
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::InFlight);
        assert_eq!(classification.sub_status, SubStatus::ExecutionDispatched);
    }

    #[test]
    fn pending_without_consumptions_is_awaiting_ratification_converged() {
        for bytes in [
            v0_envelope("pending", json!({})),
            v1_envelope("plan", "pending", json!({}), None),
            v2_envelope("plan", "pending", json!({}), Some(json!([]))),
        ] {
            let classification = classify(&bytes);
            assert_eq!(classification.queue, Queue::AwaitingRatification);
            assert_eq!(classification.sub_status, SubStatus::Converged);
        }
    }

    #[test]
    fn program_pending_without_consumptions_awaits_prd_ratification() {
        // SALSA-3-34 AC6: Gate P visibility in `mambo runs`.
        let bytes = program_envelope("pending", json!({}), None);
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::AwaitingRatification);
        assert_eq!(
            classification.sub_status,
            SubStatus::AwaitingPrdRatification
        );
        assert_eq!(
            classification.sub_status.label(),
            "awaiting-prd-ratification"
        );
        assert_eq!(classification.workflow_type.as_deref(), Some("program"));
        assert_eq!(classification.risk_tier.as_deref(), Some("T2"));
    }

    #[test]
    fn pending_program_control_records_render_pause_and_resume() {
        let paused = program_envelope(
            "pending",
            json!({"measures": ["program-dispatch control pause"]}),
            None,
        );
        let classification = classify(&paused);
        assert_eq!(classification.queue, Queue::Escalated);
        assert_eq!(classification.sub_status, SubStatus::Paused);
        assert_eq!(classification.sub_status.label(), "paused");

        let resumed = program_envelope(
            "pending",
            json!({"measures": ["program-dispatch control resume"]}),
            None,
        );
        let classification = classify(&resumed);
        assert_eq!(classification.queue, Queue::InFlight);
        assert_eq!(classification.sub_status, SubStatus::Ratified);
    }

    #[test]
    fn program_pending_with_consumptions_is_in_flight_ratified() {
        // Gate P grant consumed: the ratified PRD re-entered the pipeline.
        let bytes = program_envelope(
            "pending",
            json!({}),
            Some(json!([{
                "approval_id": "01900000-0000-7000-8000-00000000000a",
                "gate": "prd",
                "approved_digest": format!("sha256:{}", "a".repeat(64)),
                "consumer_key": "program:01900000-0000-7000-8000-000000000001:prd-ratification",
                "consumed_at": "2026-12-02T16:00:00Z",
            }])),
        );
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::InFlight);
        assert_eq!(classification.sub_status, SubStatus::Ratified);
    }

    #[test]
    fn program_escalated_prd_ratification_uses_gate_verbatim() {
        let bytes = program_envelope(
            "escalated",
            json!({ "escalation": { "gate": "prd-ratification", "iterations": 2, "defects": [] } }),
            None,
        );
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::Escalated);
        assert_eq!(
            classification.sub_status,
            SubStatus::EscalationGate("prd-ratification".to_owned())
        );
    }

    #[test]
    fn accepted_disposition_resolution_is_in_flight_resolution_accepted() {
        // Amendment E2: re-enters the pipeline.
        let bytes = v2_envelope(
            "plan",
            "accepted",
            json!({
                "acceptance_basis": ["human-verdict"],
                "disposition": {
                    "artifact_digest": format!("sha256:{}", "b".repeat(64)),
                    "author": "operator/mario",
                    "resolves_evidence_seq": 41,
                    "resolves_record_hash": "c".repeat(64),
                },
            }),
            None,
        );
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::InFlight);
        assert_eq!(classification.sub_status, SubStatus::ResolutionAccepted);
    }

    #[test]
    fn accepted_execute_is_terminal_completed() {
        let bytes = v2_envelope(
            "execute",
            "accepted",
            json!({ "acceptance_basis": ["ci-green"] }),
            None,
        );
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::Terminal);
        assert_eq!(classification.sub_status, SubStatus::Completed);
        assert_eq!(classification.workflow_type.as_deref(), Some("execute"));
    }

    #[test]
    fn accepted_grant_is_in_flight_ratified() {
        // Amendment E2: ratification grant, with and without ledger rows.
        let bytes = v1_envelope(
            "plan",
            "accepted",
            json!({ "acceptance_basis": ["human-verdict"] }),
            Some(json!([{
                "gate": "plan-approval",
                "approver": "operator/mario",
                "approved_digest": format!("sha256:{}", "d".repeat(64)),
                "granted_at": "2026-11-30T16:00:00Z",
            }])),
        );
        let ledger_rows = [ApprovalRecord {
            gate: "plan-approval".to_owned(),
            state: "consumed".to_owned(),
        }];
        for approvals in [&[][..], &ledger_rows[..]] {
            let classification = classify_envelope(&bytes, approvals);
            assert_eq!(classification.queue, Queue::InFlight);
            assert_eq!(classification.sub_status, SubStatus::Ratified);
        }
    }

    #[test]
    fn accepted_v0_is_in_flight_ratified() {
        // v0 also requires acceptance_basis when accepted.
        let bytes = v0_envelope("accepted", json!({ "acceptance_basis": ["human-verdict"] }));
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::InFlight);
        assert_eq!(classification.sub_status, SubStatus::Ratified);
        // v0 predates request_type: plan-era by definition.
        assert_eq!(classification.workflow_type.as_deref(), Some("plan"));
    }

    #[test]
    fn every_outcome_lands_in_exactly_one_queue() {
        for status in ["pending", "accepted", "rejected", "abandoned", "escalated"] {
            let bytes = v0_envelope(status, json!({}));
            let classification = classify(&bytes);
            let matches = [
                Queue::InFlight,
                Queue::AwaitingRatification,
                Queue::Escalated,
                Queue::Terminal,
            ]
            .iter()
            .filter(|queue| **queue == classification.queue)
            .count();
            assert_eq!(matches, 1, "status {status} must land in exactly one queue");
        }
    }

    // --- metadata fallbacks --------------------------------------------

    #[test]
    fn risk_tier_prefers_envelope_then_intake_then_unknown() {
        let mut row = run_row(1, Some(v0_envelope("pending", json!({}))), true);
        row.intake_risk_tier = Some("T3".to_owned());
        let summary = summarize_run(row, &[]).expect("classifies");
        assert_eq!(summary.risk_tier, "T1");

        let mut row = run_row(1, Some(b"not json".to_vec()), true);
        row.intake_risk_tier = Some("T3".to_owned());
        let summary = summarize_run(row, &[]).expect("classifies");
        assert_eq!(summary.risk_tier, "T3");

        let row = run_row(1, Some(b"not json".to_vec()), false);
        let summary = summarize_run(row, &[]).expect("classifies");
        assert_eq!(summary.risk_tier, UNKNOWN);
    }

    #[test]
    fn unreadable_envelope_yields_unknown_workflow_type() {
        let summary =
            summarize_run(run_row(1, Some(b"not json".to_vec()), false), &[]).expect("classifies");
        assert_eq!(summary.workflow_type, UNKNOWN);
        assert_eq!(summary.queue, Queue::Escalated);
        assert_eq!(summary.sub_status, SubStatus::Unreadable);
    }

    #[test]
    fn ticket_path_only_from_declared_column() {
        // E1: non-empty declared value passes through verbatim …
        assert_eq!(
            ticket_path_value(Some(
                "docs/tickets/phase-3/SALSA-3-17-runs-index.md".to_owned()
            )),
            "docs/tickets/phase-3/SALSA-3-17-runs-index.md"
        );
        // … NULL, empty, or absent column ⇒ "unknown".
        assert_eq!(ticket_path_value(Some(String::new())), UNKNOWN);
        assert_eq!(ticket_path_value(None), UNKNOWN);
    }

    // --- SALSA-3-33: dispatch-time visibility --------------------------

    fn dispatch_row() -> RunRow {
        let mut row = run_row(0, None, false);
        row.has_dispatch = true;
        row.dispatch_ticket_path =
            Some("docs/tickets/phase-3/SALSA-3-33-work-item-status.md".to_owned());
        row.dispatch_risk_tier = Some("T2".to_owned());
        row
    }

    #[test]
    fn dispatch_row_without_evidence_is_dispatched_awaiting_evidence() {
        let summary = summarize_run(dispatch_row(), &[]).expect("classifies");
        assert_eq!(summary.queue, Queue::InFlight);
        assert_eq!(summary.sub_status, SubStatus::DispatchedAwaitingEvidence);
        assert_eq!(summary.workflow_type, "execute");
        assert_eq!(summary.risk_tier, "T2");
        assert_eq!(
            summary.ticket_path,
            "docs/tickets/phase-3/SALSA-3-33-work-item-status.md"
        );
    }

    #[test]
    fn run_with_neither_evidence_intake_nor_dispatch_is_corrupt() {
        let row = run_row(0, None, false);
        assert!(matches!(
            summarize_run(row, &[]),
            Err(RunsError::Corrupt(_))
        ));
    }

    #[test]
    fn evidence_classification_wins_over_dispatch_presence() {
        // First evidence upgrades the run: the dispatch row only fills
        // metadata gaps from then on.
        let mut row = dispatch_row();
        row.evidence_record_count = 1;
        row.latest_envelope = Some(v2_envelope(
            "execute",
            "accepted",
            json!({ "acceptance_basis": ["ci-green"] }),
            None,
        ));
        let summary = summarize_run(row, &[]).expect("classifies");
        assert_eq!(summary.queue, Queue::Terminal);
        assert_eq!(summary.sub_status, SubStatus::Completed);
        // Dispatch-carried identity still applies (no intake for
        // execution runs).
        assert_eq!(
            summary.ticket_path,
            "docs/tickets/phase-3/SALSA-3-33-work-item-status.md"
        );
    }

    #[test]
    fn ticket_path_prefers_intake_then_dispatch_then_unknown() {
        assert_eq!(
            declared_ticket_path(Some("a.md".to_owned()), Some("b.md".to_owned())),
            Some("a.md".to_owned())
        );
        assert_eq!(
            declared_ticket_path(Some(String::new()), Some("b.md".to_owned())),
            Some("b.md".to_owned())
        );
        assert_eq!(declared_ticket_path(None, Some(String::new())), None);
        assert_eq!(declared_ticket_path(None, None), None);
    }

    #[test]
    fn orphans_filter_keeps_only_unknown_ticket_paths() {
        let known = summarize_run(dispatch_row(), &[]).expect("classifies");
        let mut orphan_row = dispatch_row();
        orphan_row.dispatch_ticket_path = None;
        let orphan = summarize_run(orphan_row, &[]).expect("classifies");
        assert_eq!(orphan.ticket_path, UNKNOWN);

        let all = RunsFilter::default();
        let orphans_only = RunsFilter {
            orphans: true,
            ..RunsFilter::default()
        };
        assert!(filter_matches(&all, &known) && filter_matches(&all, &orphan));
        assert!(!filter_matches(&orphans_only, &known));
        assert!(filter_matches(&orphans_only, &orphan));
        // Queue and orphans compose.
        let terminal_orphans = RunsFilter {
            queue: Some(Queue::Terminal),
            orphans: true,
        };
        assert!(!filter_matches(&terminal_orphans, &orphan));
    }

    // --- SALSA-3-33: ticket-status derivation --------------------------

    fn ticket_summary(request_id: &str, workflow_type: &str, ticket_path: &str) -> RunSummary {
        RunSummary {
            request_id: request_id.to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: workflow_type.to_owned(),
            ticket_path: ticket_path.to_owned(),
            risk_tier: "T2".to_owned(),
            queue: Queue::InFlight,
            sub_status: SubStatus::Planning,
            first_activity_at: DateTime::from_timestamp_micros(1_767_200_000_000_000)
                .expect("valid timestamp"),
            last_activity_at: DateTime::from_timestamp_micros(1_767_200_600_000_000)
                .expect("valid timestamp"),
            evidence_record_count: 1,
        }
    }

    const TICKET_A: &str = "docs/tickets/phase-3/SALSA-3-27-dogfood.md";
    const TICKET_B: &str = "docs/tickets/phase-3/SALSA-3-2-intake.md";

    #[test]
    fn selector_resolution_exact_short_ambiguous_and_none() {
        let summaries = [
            ticket_summary("r1", "plan", TICKET_A),
            ticket_summary("r2", "execute", TICKET_A),
            ticket_summary("r3", "plan", TICKET_B),
            ticket_summary("r4", "plan", UNKNOWN),
        ];
        // Exact path always wins.
        assert!(matches!(
            resolve_ticket_selector(TICKET_A, &summaries),
            TicketSelection::Path(path) if path == TICKET_A
        ));
        // Case-insensitive short id against the final segment …
        assert!(matches!(
            resolve_ticket_selector("salsa-3-27", &summaries),
            TicketSelection::Path(path) if path == TICKET_A
        ));
        // … bounded at `-`/`.`: "SALSA-3-2" matches only the -2 ticket.
        assert!(matches!(
            resolve_ticket_selector("SALSA-3-2", &summaries),
            TicketSelection::Path(path) if path == TICKET_B
        ));
        // Full file name matches too.
        assert!(matches!(
            resolve_ticket_selector("SALSA-3-27-dogfood.md", &summaries),
            TicketSelection::Path(path) if path == TICKET_A
        ));
        // Ambiguity is refused with sorted candidates.
        match resolve_ticket_selector("salsa-3", &summaries) {
            TicketSelection::Ambiguous(candidates) => {
                assert_eq!(candidates, vec![TICKET_B.to_owned(), TICKET_A.to_owned()]);
            }
            _ => panic!("expected ambiguity"),
        }
        // Unmatched or unknown-only selectors resolve to none.
        assert!(matches!(
            resolve_ticket_selector("salsa-9-99", &summaries),
            TicketSelection::None
        ));
        assert!(matches!(
            resolve_ticket_selector(UNKNOWN, &summaries),
            TicketSelection::None
        ));
        assert!(matches!(
            resolve_ticket_selector("", &summaries),
            TicketSelection::None
        ));
    }

    #[test]
    fn takes_number_execution_runs_and_mark_latest_execute_current() {
        let runs = vec![
            ticket_summary("r1", "plan", TICKET_A),
            ticket_summary("r2", "execute", TICKET_A),
            ticket_summary("r3", "execute", TICKET_A),
            ticket_summary("r4", "plan", TICKET_A),
        ];
        let (runs, current) = assign_takes(runs);
        assert_eq!(
            runs.iter().map(|run| run.take).collect::<Vec<_>>(),
            vec![None, Some(1), Some(2), None]
        );
        // Current = latest execution run, even with a later planning run.
        assert_eq!(current, Some(2));
        assert_eq!(
            runs.iter().map(|run| run.current).collect::<Vec<_>>(),
            vec![false, false, true, false]
        );
    }

    #[test]
    fn without_execution_runs_the_latest_run_is_current() {
        let runs = vec![
            ticket_summary("r1", "plan", TICKET_A),
            ticket_summary("r2", "plan", TICKET_A),
        ];
        let (runs, current) = assign_takes(runs);
        assert_eq!(current, Some(1));
        assert!(runs[1].current && !runs[0].current);
        assert!(runs.iter().all(|run| run.take.is_none()));

        let (runs, current) = assign_takes(Vec::new());
        assert!(runs.is_empty());
        assert_eq!(current, None);
    }

    #[test]
    fn latest_stage_takes_the_last_stage_event() {
        let at = DateTime::from_timestamp_micros(1_767_200_000_000_000).expect("valid");
        let stage = |name: &str, verdict: &str, attempts: u64| TimelineEvent::Stage {
            at,
            stage_id: name.to_owned(),
            name: name.to_owned(),
            stage_kind: "deterministic".to_owned(),
            verdict: verdict.to_owned(),
            verdict_kind: "deterministic".to_owned(),
            attempts,
            started_at: at,
            ended_at: at,
            execution_plane: None,
            defects: Vec::new(),
            artifacts: Vec::new(),
            model_invocations: Vec::new(),
            spend: None,
            schema_version: "evidence-envelope.v2".to_owned(),
        };
        let events = vec![
            stage("build", "pass", 1),
            TimelineEvent::Escalation {
                at,
                gate: "plan-approval".to_owned(),
                iterations: 1,
                defects: Vec::new(),
                disposition: None,
            },
            stage("review", "fail", 3),
        ];
        let current = latest_stage(&events).expect("stage exists");
        assert_eq!(
            (
                current.name.as_str(),
                current.verdict.as_str(),
                current.attempts
            ),
            ("review", "fail", 3)
        );
        assert_eq!(latest_stage(&[]), None);
    }

    #[test]
    fn ticket_status_json_shape_is_frozen() {
        let status = TicketStatus {
            ticket_path: TICKET_A.to_owned(),
            runs: vec![TicketStatusRun {
                take: Some(1),
                current: true,
                summary: ticket_summary("r2", "execute", TICKET_A),
            }],
            current: Some(CurrentRun {
                request_id: "r2".to_owned(),
                take: Some(1),
                queue: Queue::InFlight,
                sub_status: SubStatus::DispatchedAwaitingEvidence,
                stage: Some(CurrentStage {
                    name: "review".to_owned(),
                    verdict: "fail".to_owned(),
                    attempts: 3,
                }),
            }),
            spend: RunSpend::zero(),
            open_escalations: vec![OpenEscalation {
                request_id: "r1".to_owned(),
                gate: "plan-approval".to_owned(),
            }],
        };
        let json = serde_json::to_value(&status).expect("serializes");
        let expected = json!({
            "ticket_path": TICKET_A,
            "runs": [{
                "take": 1,
                "current": true,
                "summary": {
                    "request_id": "r2",
                    "workflow_type": "execute",
                    "ticket_path": TICKET_A,
                    "risk_tier": "T2",
                    "queue": "in-flight",
                    "sub_status": "planning",
                    "first_activity_at": "2025-12-31T16:53:20Z",
                    "last_activity_at": "2025-12-31T17:03:20Z",
                    "evidence_record_count": 1,
                },
            }],
            "current": {
                "request_id": "r2",
                "take": 1,
                "queue": "in-flight",
                "sub_status": "dispatched-awaiting-evidence",
                "stage": { "name": "review", "verdict": "fail", "attempts": 3 },
            },
            "spend": {
                "cost_usd": 0.0,
                "input_tokens": 0,
                "cached_input_tokens": 0,
                "output_tokens": 0,
                "invocations": 0,
            },
            "open_escalations": [{ "request_id": "r1", "gate": "plan-approval" }],
        });
        assert_eq!(json, expected);
        let back: TicketStatus = serde_json::from_value(json).expect("round-trips");
        assert_eq!(back, status);
        // The clean zero-run shape.
        let empty = serde_json::to_value(TicketStatus::empty("salsa-9-99")).expect("serializes");
        assert_eq!(
            empty,
            json!({
                "ticket_path": "salsa-9-99",
                "runs": [],
                "current": null,
                "spend": {
                    "cost_usd": 0.0,
                    "input_tokens": 0,
                    "cached_input_tokens": 0,
                    "output_tokens": 0,
                    "invocations": 0,
                },
                "open_escalations": [],
            })
        );
    }

    // --- frozen spellings ----------------------------------------------

    #[test]
    fn queue_spellings_are_frozen() {
        assert_eq!(Queue::InFlight.as_str(), "in-flight");
        assert_eq!(
            Queue::AwaitingRatification.as_str(),
            "awaiting-ratification"
        );
        assert_eq!(Queue::Escalated.as_str(), "escalated");
        assert_eq!(Queue::Terminal.as_str(), "terminal");
    }

    #[test]
    fn sub_status_spellings_are_frozen() {
        assert_eq!(SubStatus::Planning.label(), "planning");
        assert_eq!(
            SubStatus::DispatchedAwaitingEvidence.label(),
            "dispatched-awaiting-evidence"
        );
        assert_eq!(SubStatus::Converged.label(), "converged");
        assert_eq!(SubStatus::Ratified.label(), "ratified");
        assert_eq!(
            SubStatus::ExecutionDispatched.label(),
            "execution-dispatched"
        );
        assert_eq!(SubStatus::PublicationParked.label(), "publication-parked");
        assert_eq!(
            SubStatus::GateParked("gate-parked:merge-window".to_owned()).label(),
            "gate-parked:merge-window"
        );
        assert_eq!(SubStatus::ResolutionAccepted.label(), "resolution-accepted");
        assert_eq!(
            SubStatus::EscalationGate("plan-approval".to_owned()).label(),
            "plan-approval"
        );
        assert_eq!(SubStatus::Unreadable.label(), "unreadable");
        assert_eq!(SubStatus::Unknown.label(), "unknown");
        assert_eq!(SubStatus::Abandoned.label(), "abandoned");
        assert_eq!(SubStatus::Rejected.label(), "rejected");
        assert_eq!(SubStatus::Completed.label(), "completed");
    }

    #[test]
    fn run_summary_json_shape_is_frozen() {
        let summary = RunSummary {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: "plan".to_owned(),
            ticket_path: "unknown".to_owned(),
            risk_tier: "T1".to_owned(),
            queue: Queue::AwaitingRatification,
            sub_status: SubStatus::Converged,
            first_activity_at: DateTime::from_timestamp_micros(1_767_112_992_245_123)
                .expect("valid timestamp"),
            last_activity_at: DateTime::from_timestamp_micros(1_767_112_992_245_123)
                .expect("valid timestamp"),
            evidence_record_count: 2,
        };
        let json = serde_json::to_string(&summary).expect("serializes");
        assert_eq!(
            json,
            "{\"request_id\":\"01900000-0000-7000-8000-000000000001\",\
             \"workflow_type\":\"plan\",\"ticket_path\":\"unknown\",\
             \"risk_tier\":\"T1\",\"queue\":\"awaiting-ratification\",\
             \"sub_status\":\"converged\",\
             \"first_activity_at\":\"2025-12-30T16:43:12.245123Z\",\
             \"last_activity_at\":\"2025-12-30T16:43:12.245123Z\",\
             \"evidence_record_count\":2}"
        );
    }

    #[test]
    fn filter_default_lists_everything() {
        let filter = RunsFilter::default();
        assert!(filter.queue.is_none());
    }

    // --- read-only regression guard ------------------------------------

    /// Scans this crate's production sources (and the CLI adapter) for SQL
    /// write verbs in string literals outside `#[cfg(test)]` code. A source
    /// guard, not a runtime proof — the queries themselves are SELECTs.
    #[test]
    fn production_sources_contain_no_sql_write_statements() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let sources = [
            format!("{manifest_dir}/src/lib.rs"),
            format!("{manifest_dir}/../mambo-cli/src/runs.rs"),
        ];
        let write_verbs = [
            "insert", "update", "delete", "drop", "alter", "create", "grant", "revoke", "truncate",
        ];
        for source in sources {
            let contents = std::fs::read_to_string(&source)
                .unwrap_or_else(|error| panic!("read {source}: {error}"));
            let production = contents
                .split("#[cfg(test)]")
                .next()
                .expect("split yields at least one part");
            for literal in string_literals(production) {
                for statement in literal.split(';') {
                    let Some(first_word) = statement
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .find(|word| !word.is_empty())
                    else {
                        continue;
                    };
                    assert!(
                        !write_verbs.contains(&first_word.to_ascii_lowercase().as_str()),
                        "{source}: write verb {first_word:?} leads a SQL statement in literal {literal:?}"
                    );
                }
            }
        }
    }

    /// Extracts the contents of ordinary `"…"` string literals.
    fn string_literals(source: &str) -> Vec<String> {
        let mut literals = Vec::new();
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                let mut literal = String::new();
                while let Some(inner) = chars.next() {
                    match inner {
                        '\\' => {
                            if let Some(escaped) = chars.next() {
                                literal.push(escaped);
                            }
                        }
                        '"' => break,
                        _ => literal.push(inner),
                    }
                }
                literals.push(literal);
            }
        }
        literals
    }

    #[test]
    fn frozen_queries_are_selects() {
        assert!(CAPABILITY_SQL.starts_with("SELECT "));
        assert!(APPROVALS_SQL.starts_with("SELECT "));
        for projection in [
            TICKET_PATH_PRESENT_PROJECTION,
            TICKET_PATH_ABSENT_PROJECTION,
        ] {
            for with_dispatches in [false, true] {
                let query = runs_query(projection, with_dispatches);
                assert!(query.starts_with("SELECT "));
            }
        }
        // Absent-capability variants must never name the column/table.
        for with_dispatches in [false, true] {
            assert!(
                !runs_query(TICKET_PATH_ABSENT_PROJECTION, with_dispatches)
                    .contains("declared_ticket_path")
            );
            assert!(
                runs_query(TICKET_PATH_PRESENT_PROJECTION, with_dispatches)
                    .contains("i.declared_ticket_path")
            );
        }
        for projection in [
            TICKET_PATH_PRESENT_PROJECTION,
            TICKET_PATH_ABSENT_PROJECTION,
        ] {
            assert!(!runs_query(projection, false).contains("execution_dispatches"));
            assert!(runs_query(projection, true).contains("execution_dispatches"));
        }
        // SALSA-3-18 additions are SELECT-only too.
        for sql in [
            SHOW_APPROVALS_SQL,
            SHOW_SPEND_SQL,
            SPEND_GROUPS_PRESENT_SQL,
            SPEND_GROUPS_ABSENT_SQL,
            SPEND_TOTAL_SQL,
            SPEND_MODELS_SQL,
            SPEND_STAGES_SQL,
            STAGE_NAMES_OPERATIONS_SQL,
            STAGE_NAMES_ENVELOPES_SQL,
            TICKET_SPEND_SQL,
            ARTIFACT_CONTENT_SQL,
            DISPATCHED_EXECUTIONS_SQL,
            LATEST_ENVELOPES_SQL,
            STAGE_OPERATIONS_SQL,
        ] {
            assert!(sql.starts_with("SELECT "));
        }
        for projection in [
            TICKET_PATH_PRESENT_PROJECTION,
            TICKET_PATH_ABSENT_PROJECTION,
        ] {
            for with_dispatches in [false, true] {
                assert!(show_run_query(projection, with_dispatches).starts_with("SELECT "));
            }
            assert!(!show_run_query(projection, false).contains("execution_dispatches"));
            assert!(show_run_query(projection, true).contains("execution_dispatches"));
        }
        for with_dispatches in [false, true] {
            assert!(
                !show_run_query(TICKET_PATH_ABSENT_PROJECTION, with_dispatches)
                    .contains("declared_ticket_path")
            );
            assert!(
                show_run_query(TICKET_PATH_PRESENT_PROJECTION, with_dispatches)
                    .contains("i.declared_ticket_path")
            );
        }
        // The capability gate exists for exactly one column; the absent
        // spend variant must never name it (and drops the join entirely).
        assert!(!SPEND_GROUPS_ABSENT_SQL.contains("declared_ticket_path"));
        assert!(!SPEND_GROUPS_ABSENT_SQL.contains("JOIN"));
        assert!(
            SPEND_GROUPS_PRESENT_SQL
                .contains("coalesce(nullif(i.declared_ticket_path, ''), 'unknown')")
        );
    }

    // --- MAMBO-8-01 (D11): the listing still costs exactly one read ----

    /// The floor renders a preview under every row. The facts those
    /// previews quote — stage facts, recorded outcome, and now the head
    /// of the disposition rationale — must keep arriving in the *one*
    /// statement the listing already issued. This test is the guard: if
    /// anyone ever answers "why" with a second read (or a read per row),
    /// it fails here rather than on the operator's index.
    #[test]
    fn the_listing_reads_envelopes_and_rationales_in_one_query() {
        let source = include_str!("lib.rs");
        let body = source
            .split_once("pub async fn latest_envelope_facts(")
            .expect("latest_envelope_facts is defined")
            .1
            .split_once("\n    /// MAMBO-5-04 — durable per-stage operation rows")
            .expect("the next item follows it")
            .0;
        assert_eq!(
            body.matches("sqlx::query").count(),
            1,
            "the listing's envelope read must stay a single statement"
        );
        assert_eq!(
            body.matches(".fetch_").count(),
            1,
            "the listing's envelope read must stay a single round trip"
        );
        // One statement, and the rationale rides along inside it.
        assert!(!LATEST_ENVELOPES_SQL.contains(';'));
        assert!(LATEST_ENVELOPES_SQL.contains("LEFT JOIN artifacts"));
        assert!(LATEST_ENVELOPES_SQL.contains("substring(rationale.content FROM 1 FOR 600)"));
        // The digest match must stay total: no cast that can raise on a
        // non-UTF-8 or non-JSON envelope.
        assert!(LATEST_ENVELOPES_SQL.contains("encode(latest.envelope, 'escape')"));
        assert!(!LATEST_ENVELOPES_SQL.contains("::jsonb"));
        assert!(!LATEST_ENVELOPES_SQL.contains("convert_from"));
    }

    #[test]
    fn a_byte_bounded_excerpt_drops_a_split_character() {
        // "é" is two bytes; a 600-byte cut can land between them.
        let mut bytes = b"# Disposition: REJECT (re-arm)\n- Gate: revi".to_vec();
        bytes.push(0xC3);
        assert_eq!(
            excerpt_text(&bytes),
            "# Disposition: REJECT (re-arm)\n- Gate: revi"
        );
        assert_eq!(excerpt_text("whole é text".as_bytes()), "whole é text");
        assert_eq!(excerpt_text(&[]), "");
    }

    // --- MAMBO-5-04: tolerant stage-fact decode -------------------------

    #[test]
    fn stage_facts_decode_tolerantly() {
        let envelope = serde_json::json!({
            "schema_version": "evidence/v2",
            "stages": [
                {
                    "name": "critique",
                    "verdict": "hold",
                    "attempts": 2,
                    "started_at": "2026-01-10T10:00:00Z",
                    "ended_at": "2026-01-10T10:05:00Z"
                },
                // No attempts field: defaults to 1.
                {
                    "name": "architect",
                    "verdict": "report",
                    "started_at": "2026-01-10T09:00:00Z",
                    "ended_at": "2026-01-10T09:30:00Z"
                },
                // Malformed timestamp: skipped, never an error.
                {
                    "name": "pm",
                    "verdict": "report",
                    "started_at": "not-a-time",
                    "ended_at": "2026-01-10T11:00:00Z"
                },
                // Missing verdict: skipped.
                { "name": "tickets", "started_at": "2026-01-10T11:00:00Z",
                  "ended_at": "2026-01-10T11:01:00Z" }
            ]
        });
        let bytes = serde_json::to_vec(&envelope).expect("serialize fixture");
        let facts = stage_facts_from_envelope(&bytes);
        assert_eq!(facts.len(), 2);
        assert_eq!(facts[0].name, "critique");
        assert_eq!(facts[0].verdict, "hold");
        assert_eq!(facts[0].attempts, 2);
        assert_eq!(facts[1].name, "architect");
        assert_eq!(facts[1].attempts, 1);
        assert!(facts[0].ended_at > facts[1].ended_at);
    }

    #[test]
    fn stage_facts_from_garbage_are_empty() {
        assert!(stage_facts_from_envelope(b"not json").is_empty());
        assert!(stage_facts_from_envelope(b"{\"stages\": 7}").is_empty());
        assert!(stage_facts_from_envelope(b"{}").is_empty());
    }

    // --- SALSA-3-18: timeline derivation, ordering, spend mapping ------

    fn record(seq: i64, envelope: Vec<u8>) -> EvidenceRecord {
        EvidenceRecord {
            seq,
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            prev_record_hash: "0".repeat(64),
            record_hash: format!("{seq:064}"),
            envelope,
        }
    }

    fn summary_fixture() -> RunSummary {
        RunSummary {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: "plan".to_owned(),
            ticket_path: UNKNOWN.to_owned(),
            risk_tier: "T1".to_owned(),
            queue: Queue::AwaitingRatification,
            sub_status: SubStatus::Converged,
            first_activity_at: DateTime::from_timestamp_micros(1_767_200_000_000_000)
                .expect("valid"),
            last_activity_at: DateTime::from_timestamp_micros(1_767_200_600_000_000)
                .expect("valid"),
            evidence_record_count: 1,
        }
    }

    /// A valid v0 deterministic stage object.
    fn stage_json(stage_id: &str, started_at: &str, ended_at: &str) -> serde_json::Value {
        json!({
            "stage_id": stage_id,
            "name": "architect",
            "kind": "deterministic",
            "verdict_kind": "pass-fail",
            "verdict": "pass",
            "started_at": started_at,
            "ended_at": ended_at,
            "attempts": 1,
        })
    }

    fn v0_envelope_with_stages(stages: serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "schema_version": "evidence-envelope.v0",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": stages,
            "policy": { "risk_tier": "T1", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": { "status": "pending" },
        }))
        .expect("serializable fixture")
    }

    const STAGE_A: &str = "01900000-0000-7000-8000-0000000000aa";
    const STAGE_B: &str = "01900000-0000-7000-8000-0000000000bb";

    fn assemble(records: &[EvidenceRecord]) -> RunDetail {
        assemble_run_detail(
            summary_fixture(),
            records,
            Vec::new(),
            Vec::new(),
            RunSpend::zero(),
        )
    }

    #[test]
    fn stage_merge_later_record_replaces_entire_stage_content() {
        // Record 1: stage A (pass) + stage B. Record 2 (v2): stage A again
        // with a different verdict and later timestamps — the retained
        // stage must be record 2's content including its version label.
        let first = v0_envelope_with_stages(json!([
            stage_json(STAGE_A, "2026-12-31T10:00:00Z", "2026-12-31T10:05:00Z"),
            stage_json(STAGE_B, "2026-12-31T10:10:00Z", "2026-12-31T10:15:00Z"),
        ]));
        let second = serde_json::to_vec(&json!({
            "schema_version": "evidence-envelope.v2",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "request_type": "plan",
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": [{
                "stage_id": STAGE_A,
                "name": "architect",
                "kind": "deterministic",
                "verdict_kind": "pass-fail",
                "verdict": "fail",
                "started_at": "2026-12-31T11:00:00Z",
                "ended_at": "2026-12-31T11:05:00Z",
                "attempts": 2,
            }],
            "policy": { "risk_tier": "T1", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": { "status": "pending" },
        }))
        .expect("serializable fixture");
        let detail = assemble(&[record(1, first), record(2, second)]);
        let stages: Vec<_> = detail
            .events
            .iter()
            .filter_map(|event| match event {
                TimelineEvent::Stage {
                    stage_id,
                    verdict,
                    attempts,
                    schema_version,
                    ..
                } => Some((
                    stage_id.as_str(),
                    verdict.as_str(),
                    *attempts,
                    schema_version.as_str(),
                )),
                _ => None,
            })
            .collect();
        // Exactly two stages; A carries record 2's full content + label.
        assert_eq!(stages.len(), 2);
        assert!(stages.contains(&(STAGE_B, "pass", 1, "evidence-envelope.v0")));
        assert!(stages.contains(&(STAGE_A, "fail", 2, "evidence-envelope.v2")));
    }

    #[test]
    fn empty_stages_array_removes_nothing() {
        let first = v0_envelope_with_stages(json!([stage_json(
            STAGE_A,
            "2026-12-31T10:00:00Z",
            "2026-12-31T10:05:00Z"
        ),]));
        let second = v0_envelope_with_stages(json!([]));
        let detail = assemble(&[record(1, first), record(2, second)]);
        let stage_count = detail
            .events
            .iter()
            .filter(|event| matches!(event, TimelineEvent::Stage { .. }))
            .count();
        assert_eq!(stage_count, 1);
    }

    #[test]
    fn unreadable_record_degrades_to_event_with_running_max_at() {
        let first = v0_envelope_with_stages(json!([stage_json(
            STAGE_A,
            "2026-12-31T10:00:00Z",
            "2026-12-31T10:05:00Z"
        ),]));
        let detail = assemble(&[record(1, first), record(2, b"not json".to_vec())]);
        let unreadable = detail
            .events
            .iter()
            .find_map(|event| match event {
                TimelineEvent::UnreadableRecord {
                    at, seq, detail, ..
                } => Some((*at, *seq, detail.clone())),
                _ => None,
            })
            .expect("unreadable event");
        // `at` = running max of record-derived events from lower seqs.
        assert_eq!(unreadable.0.to_rfc3339(), "2026-12-31T10:00:00+00:00");
        assert_eq!(unreadable.1, 2);
        assert!(!unreadable.2.is_empty());
    }

    #[test]
    fn unreadable_first_record_uses_first_activity_at() {
        let detail = assemble(&[record(1, b"not json".to_vec())]);
        match &detail.events[..] {
            [TimelineEvent::UnreadableRecord { at, .. }] => {
                assert_eq!(*at, summary_fixture().first_activity_at);
            }
            other => panic!("expected one unreadable event, got {other:?}"),
        }
    }

    #[test]
    fn unsupported_schema_version_uses_frozen_detail_spelling() {
        let bytes = serde_json::to_vec(&json!({
            "schema_version": "evidence-envelope.v9",
            "request_id": "01900000-0000-7000-8000-000000000001",
        }))
        .expect("serializable fixture");
        let detail = assemble(&[record(1, bytes)]);
        match &detail.events[..] {
            [TimelineEvent::UnreadableRecord { detail, .. }] => {
                assert_eq!(detail, "unsupported schema_version evidence-envelope.v9");
            }
            other => panic!("expected one unreadable event, got {other:?}"),
        }
    }

    // --- reader-side stage-name tolerance (operator defect: a record
    //     carrying a stage name this reader does not know must decode,
    //     never poison the whole record) ------------------------------

    fn unknown_name_stage_json(stage_id: &str, name: &str) -> serde_json::Value {
        json!({
            "stage_id": stage_id,
            "name": name,
            "kind": "deterministic",
            "verdict_kind": "pass-fail",
            "verdict": "pass",
            "started_at": "2026-12-31T10:00:00Z",
            "ended_at": "2026-12-31T10:05:00Z",
            "attempts": 1,
        })
    }

    #[test]
    fn unknown_stage_name_does_not_poison_classification() {
        let bytes = v0_envelope_with_stages(json!([unknown_name_stage_json(
            STAGE_A,
            "some-future-stage"
        )]));
        let classification = classify(&bytes);
        assert_eq!(classification.queue, Queue::AwaitingRatification);
        assert_eq!(classification.sub_status, SubStatus::Converged);
    }

    #[test]
    fn unknown_stage_name_renders_verbatim_in_the_timeline() {
        let envelope = v0_envelope_with_stages(json!([
            unknown_name_stage_json(STAGE_A, "some-future-stage"),
            stage_json(STAGE_B, "2026-12-31T10:10:00Z", "2026-12-31T10:15:00Z"),
        ]));
        let detail = assemble(&[record(1, envelope)]);
        assert!(
            !detail
                .events
                .iter()
                .any(|event| matches!(event, TimelineEvent::UnreadableRecord { .. })),
            "tolerated record must not degrade to unreadable"
        );
        let names: Vec<&str> = detail
            .events
            .iter()
            .filter_map(|event| match event {
                TimelineEvent::Stage { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        // The raw name is patched back verbatim; the placeholder never
        // reaches the operator.
        assert_eq!(names, ["some-future-stage", "architect"]);
    }

    #[test]
    fn product_stage_records_are_readable() {
        // The exact operator-observed defect: a record carrying the
        // `product` stage rendered as unreadable-record.
        let bytes = v0_envelope_with_stages(json!([unknown_name_stage_json(STAGE_A, "product")]));
        let classification = classify(&bytes);
        assert_ne!(classification.sub_status, SubStatus::Unreadable);
        let detail = assemble(&[record(1, bytes)]);
        let names: Vec<&str> = detail
            .events
            .iter()
            .filter_map(|event| match event {
                TimelineEvent::Stage { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(names, ["product"]);
    }

    #[test]
    fn unknown_stage_name_is_tolerated_under_execute_request_type() {
        // v2 execute chain: the substituted placeholder must not trip the
        // execution-stage-name validator rule.
        let envelope = serde_json::to_vec(&json!({
            "schema_version": "evidence-envelope.v2",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "request_type": "execute",
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": [unknown_name_stage_json(STAGE_A, "sandbox-warmup")],
            "policy": { "risk_tier": "T2", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": { "status": "pending" },
        }))
        .expect("serializable fixture");
        match parse_timeline_record(&envelope) {
            RecordParse::Parsed {
                raw_stage_names, ..
            } => {
                assert_eq!(
                    raw_stage_names.get(STAGE_A).map(String::as_str),
                    Some("sandbox-warmup")
                );
            }
            RecordParse::Unreadable { detail } => panic!("must parse, got unreadable: {detail}"),
        }
    }

    #[test]
    fn program_records_are_readable_in_the_timeline() {
        // The detail timeline's version allowlist includes the program
        // generation (it validated and classified already; gap #63).
        let detail = assemble(&[record(1, program_envelope("pending", json!({}), None))]);
        assert!(
            !detail
                .events
                .iter()
                .any(|event| matches!(event, TimelineEvent::UnreadableRecord { .. })),
            "program-evidence.v0 records must be readable in the timeline"
        );
    }

    #[test]
    fn consumptions_harvest_from_every_v2_record_with_exact_dedupe() {
        let consumption = json!({
            "approval_id": "01900000-0000-7000-8000-00000000000a",
            "gate": "plan-approval",
            "approved_digest": format!("sha256:{}", "a".repeat(64)),
            "consumer_key": "builder",
            "consumed_at": "2026-12-31T12:00:00Z",
        });
        // v2 forbids a repeated approval_id within one envelope, so the
        // distinct entry carries its own id; the cross-record exact
        // duplicate exercises the dedupe rule.
        let distinct = json!({
            "approval_id": "01900000-0000-7000-8000-00000000000b",
            "gate": "plan-approval",
            "approved_digest": format!("sha256:{}", "a".repeat(64)),
            "consumer_key": "reviewer",
            "consumed_at": "2026-12-31T12:30:00Z",
        });
        let first = v2_envelope(
            "plan",
            "pending",
            json!({}),
            Some(json!([consumption.clone()])),
        );
        let second = v2_envelope(
            "plan",
            "pending",
            json!({}),
            Some(json!([consumption, distinct])),
        );
        let detail = assemble(&[record(1, first), record(2, second)]);
        let consumers: Vec<_> = detail
            .events
            .iter()
            .filter_map(|event| match event {
                TimelineEvent::Consumption { consumer_key, .. } => Some(consumer_key.clone()),
                _ => None,
            })
            .collect();
        // The exact duplicate deduplicates; the distinct entry survives.
        assert_eq!(consumers, vec!["builder".to_owned(), "reviewer".to_owned()]);
    }

    #[test]
    fn escalation_and_disposition_come_from_latest_parseable_record_only() {
        let first = v0_envelope(
            "escalated",
            json!({ "escalation": { "gate": "stale-gate", "iterations": 1, "defects": [] } }),
        );
        let second = v2_envelope(
            "plan",
            "escalated",
            json!({ "escalation": {
                "gate": "plan-approval",
                "iterations": 3,
                "defects": ["d1"],
                "disposition": {
                    "text": "approved with caveats",
                    "author": "operator",
                    "ruling": "approve",
                    "defect_digests": [format!("sha256:{}", "b".repeat(64))],
                },
            } }),
            None,
        );
        let detail = assemble(&[record(1, first), record(2, second)]);
        let escalations: Vec<_> = detail
            .events
            .iter()
            .filter_map(|event| match event {
                TimelineEvent::Escalation {
                    gate,
                    iterations,
                    disposition,
                    ..
                } => Some((gate.clone(), *iterations, disposition.clone())),
                _ => None,
            })
            .collect();
        // Exactly one escalation event — the latest record's.
        assert_eq!(escalations.len(), 1);
        assert_eq!(escalations[0].0, "plan-approval");
        assert_eq!(escalations[0].1, 3);
        let disposition = escalations[0].2.as_ref().expect("disposition");
        assert_eq!(disposition.ruling, "approve");
        assert_eq!(disposition.author, "operator");
    }

    #[test]
    fn v0_escalation_has_no_disposition() {
        let bytes = v0_envelope(
            "escalated",
            json!({ "escalation": { "gate": "plan-approval", "iterations": 2, "defects": [] } }),
        );
        let detail = assemble(&[record(1, bytes)]);
        match &detail.events[..] {
            [TimelineEvent::Escalation { disposition, .. }] => assert!(disposition.is_none()),
            other => panic!("expected one escalation event, got {other:?}"),
        }
    }

    #[test]
    fn attribution_attaches_by_exact_stage_id_else_unattributed() {
        let bytes = v0_envelope_with_stages(json!([stage_json(
            STAGE_A,
            "2026-12-31T10:00:00Z",
            "2026-12-31T10:05:00Z"
        ),]));
        let spend_a = RunSpend {
            cost_usd: 1.25,
            input_tokens: 100,
            cached_input_tokens: 10,
            output_tokens: 50,
            invocations: 2,
        };
        let spend_orphan = RunSpend {
            cost_usd: 0.50,
            input_tokens: 5,
            cached_input_tokens: 0,
            output_tokens: 3,
            invocations: 1,
        };
        let detail = assemble_run_detail(
            summary_fixture(),
            &[record(1, bytes)],
            Vec::new(),
            vec![
                StageSpendRow {
                    stage_id: STAGE_A.to_owned(),
                    spend: spend_a.clone(),
                },
                StageSpendRow {
                    stage_id: "no-such-stage".to_owned(),
                    spend: spend_orphan.clone(),
                },
            ],
            RunSpend {
                cost_usd: 1.75,
                input_tokens: 105,
                cached_input_tokens: 10,
                output_tokens: 53,
                invocations: 3,
            },
        );
        let stage_spend = detail
            .events
            .iter()
            .find_map(|event| match event {
                TimelineEvent::Stage { spend, .. } => Some(spend.clone()),
                _ => None,
            })
            .expect("stage event");
        assert_eq!(stage_spend, Some(spend_a));
        let unattributed = detail
            .events
            .iter()
            .find_map(|event| match event {
                TimelineEvent::UnattributedStageSpend {
                    at,
                    stage_id,
                    spend,
                } => Some((*at, stage_id.clone(), spend.clone())),
                _ => None,
            })
            .expect("unattributed event");
        assert_eq!(unattributed.0, summary_fixture().last_activity_at);
        assert_eq!(unattributed.1, "no-such-stage");
        assert_eq!(unattributed.2, spend_orphan);
        // The request total is the SQL row, never re-summed.
        assert_eq!(detail.spend.invocations, 3);
    }

    #[test]
    fn event_order_is_total_and_deterministic() {
        // Stage B starts before stage A; an approval shares stage A's
        // timestamp exactly — kind rank (stage=0 < approval=1) breaks the
        // tie regardless of insertion order.
        let bytes = v0_envelope_with_stages(json!([
            stage_json(STAGE_A, "2026-12-31T10:10:00Z", "2026-12-31T10:15:00Z"),
            stage_json(STAGE_B, "2026-12-31T10:00:00Z", "2026-12-31T10:05:00Z"),
        ]));
        let granted_at = DateTime::parse_from_rfc3339("2026-12-31T10:10:00Z")
            .expect("valid")
            .with_timezone(&Utc);
        let detail = assemble_run_detail(
            summary_fixture(),
            &[record(1, bytes)],
            vec![ApprovalDetailRow {
                approval_id: "01900000-0000-7000-8000-00000000000a".to_owned(),
                gate: "plan-approval".to_owned(),
                state: "active".to_owned(),
                approver: Some("operator".to_owned()),
                approved_digest: Some(format!("sha256:{}", "a".repeat(64))),
                consumer_key: None,
                state_changed_by: None,
                granted_at,
                state_changed_at: None,
            }],
            Vec::new(),
            RunSpend::zero(),
        );
        let kinds: Vec<_> = detail
            .events
            .iter()
            .map(|event| match event {
                TimelineEvent::Stage { stage_id, .. } => format!("stage:{stage_id}"),
                TimelineEvent::Approval { approval_id, .. } => format!("approval:{approval_id}"),
                other => panic!("unexpected event {other:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                format!("stage:{STAGE_B}"),
                format!("stage:{STAGE_A}"),
                "approval:01900000-0000-7000-8000-00000000000a".to_owned(),
            ]
        );
    }

    /// MAMBO-5-02: resume measures (`resume-basis: ` / `resume-pin: `)
    /// harvest into one timeline event per distinct basis+pin pair, the
    /// duplicate narration on the terminal record deduplicates keeping the
    /// earliest occurrence, and `at` follows the record's own max stage
    /// `ended_at`.
    #[test]
    fn resume_measures_harvest_with_pin_and_dedupe() {
        let basis = format!("HumanVerdict sha256:{}", "a".repeat(64));
        let envelope_with_measures = |stages: serde_json::Value, measures: serde_json::Value| {
            serde_json::to_vec(&json!({
                "schema_version": "evidence-envelope.v0",
                "request_id": "01900000-0000-7000-8000-000000000001",
                "provenance": { "workflow_version": "test", "policy_version": "test" },
                "stages": stages,
                "policy": { "risk_tier": "T1", "decisions": [] },
                "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
                "outcome": { "status": "pending", "measures": measures },
            }))
            .expect("serializable fixture")
        };
        let measures = json!([
            format!("resume-basis: {basis}"),
            "resume-pin: https://example.invalid/repo.git@1111111111111111111111111111111111111111",
        ]);
        let first = envelope_with_measures(
            json!([stage_json(
                STAGE_A,
                "2026-12-31T10:00:00Z",
                "2026-12-31T10:05:00Z"
            )]),
            measures.clone(),
        );
        let second = envelope_with_measures(
            json!([stage_json(
                STAGE_B,
                "2026-12-31T11:00:00Z",
                "2026-12-31T11:05:00Z"
            )]),
            measures,
        );
        let detail = assemble(&[record(1, first), record(2, second)]);
        let resumes: Vec<_> = detail
            .events
            .iter()
            .filter_map(|event| match event {
                TimelineEvent::Resume { at, basis, pin } => Some((*at, basis.clone(), pin.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(resumes.len(), 1, "duplicate narration deduplicates");
        let (at, harvested_basis, pin) = &resumes[0];
        assert_eq!(harvested_basis, &basis);
        assert_eq!(
            pin.as_deref(),
            Some("https://example.invalid/repo.git@1111111111111111111111111111111111111111")
        );
        assert_eq!(
            *at,
            DateTime::parse_from_rfc3339("2026-12-31T10:05:00Z")
                .expect("valid")
                .with_timezone(&Utc),
            "at follows the earliest record's max stage ended_at"
        );
    }

    /// MAMBO-5-02: records without resume measures contribute no resume
    /// event, and a basis measure without a pin harvests with `pin: None`.
    #[test]
    fn resume_harvest_without_pin_and_absent_measures() {
        let plain = v0_envelope_with_stages(json!([stage_json(
            STAGE_A,
            "2026-12-31T10:00:00Z",
            "2026-12-31T10:05:00Z"
        )]));
        let detail = assemble(&[record(1, plain)]);
        assert!(
            !detail
                .events
                .iter()
                .any(|event| matches!(event, TimelineEvent::Resume { .. })),
            "no resume measures, no resume event"
        );

        let basis_only = serde_json::to_vec(&json!({
            "schema_version": "evidence-envelope.v0",
            "request_id": "01900000-0000-7000-8000-000000000001",
            "provenance": { "workflow_version": "test", "policy_version": "test" },
            "stages": [],
            "policy": { "risk_tier": "T1", "decisions": [] },
            "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
            "outcome": {
                "status": "pending",
                "measures": [format!("resume-basis: HumanVerdict sha256:{}", "b".repeat(64))],
            },
        }))
        .expect("serializable fixture");
        let detail = assemble(&[record(1, basis_only)]);
        let resume = detail
            .events
            .iter()
            .find_map(|event| match event {
                TimelineEvent::Resume { at, pin, .. } => Some((*at, pin.clone())),
                _ => None,
            })
            .expect("resume event");
        assert_eq!(resume.1, None);
        assert_eq!(
            resume.0,
            summary_fixture().last_activity_at,
            "a record without stages falls back to last_activity_at"
        );
    }

    #[test]
    fn spend_group_rows_map_by_discriminator_without_summing() {
        let spend = |cost: f64, invocations: i64| RunSpend {
            cost_usd: cost,
            input_tokens: 1,
            cached_input_tokens: 0,
            output_tokens: 1,
            invocations,
        };
        let groups = group_spend_rows(vec![
            SpendGroupRow {
                is_ticket_total: 0,
                ticket_path: "docs/tickets/a.md".to_owned(),
                request_id: Some("r1".to_owned()),
                spend: spend(1.0, 1),
            },
            SpendGroupRow {
                is_ticket_total: 0,
                ticket_path: "docs/tickets/a.md".to_owned(),
                request_id: Some("r2".to_owned()),
                spend: spend(2.0, 2),
            },
            SpendGroupRow {
                is_ticket_total: 1,
                ticket_path: "docs/tickets/a.md".to_owned(),
                request_id: None,
                spend: spend(3.0, 3),
            },
            SpendGroupRow {
                is_ticket_total: 0,
                ticket_path: UNKNOWN.to_owned(),
                request_id: Some("r3".to_owned()),
                spend: spend(0.5, 1),
            },
            SpendGroupRow {
                is_ticket_total: 1,
                ticket_path: UNKNOWN.to_owned(),
                request_id: None,
                spend: spend(0.5, 1),
            },
        ])
        .expect("well-formed rows");
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].ticket_path, "docs/tickets/a.md");
        assert_eq!(groups[0].requests.len(), 2);
        // The ticket total is the SQL discriminator row verbatim.
        assert!((groups[0].totals.cost_usd - 3.0).abs() < f64::EPSILON);
        assert_eq!(groups[1].ticket_path, UNKNOWN);
        assert_eq!(groups[1].requests[0].request_id, "r3");
    }

    #[test]
    fn spend_group_rows_without_closing_total_are_corrupt() {
        let result = group_spend_rows(vec![SpendGroupRow {
            is_ticket_total: 0,
            ticket_path: "docs/tickets/a.md".to_owned(),
            request_id: Some("r1".to_owned()),
            spend: RunSpend::zero(),
        }]);
        assert!(matches!(result, Err(RunsError::Corrupt(_))));
    }

    #[test]
    fn empty_spend_rows_map_to_empty_groups() {
        assert!(group_spend_rows(Vec::new()).expect("empty ok").is_empty());
    }

    #[test]
    fn dto_json_shapes_are_frozen() {
        // Key order = declaration order; internally tagged kebab-case kinds;
        // `spend: null` (not omitted) on unattributed stages.
        let detail = RunDetail {
            summary: summary_fixture(),
            events: vec![TimelineEvent::UnreadableRecord {
                at: summary_fixture().first_activity_at,
                seq: 7,
                record_hash: "h".to_owned(),
                detail: "bad".to_owned(),
            }],
            spend: RunSpend::zero(),
        };
        let json = serde_json::to_string(&detail).expect("serializable");
        let at_json =
            serde_json::to_string(&summary_fixture().first_activity_at).expect("serializable");
        assert!(json.starts_with("{\"summary\":{\"request_id\":"));
        assert!(json.contains(&format!(
            "\"events\":[{{\"kind\":\"unreadable-record\",\"at\":{at_json},\"seq\":7,\"record_hash\":\"h\",\"detail\":\"bad\"}}]"
        )));
        assert!(json.ends_with(
            "\"spend\":{\"cost_usd\":0.0,\"input_tokens\":0,\"cached_input_tokens\":0,\"output_tokens\":0,\"invocations\":0}}"
        ));

        let stage = TimelineEvent::Stage {
            at: summary_fixture().first_activity_at,
            stage_id: STAGE_A.to_owned(),
            name: "architect".to_owned(),
            stage_kind: "deterministic".to_owned(),
            verdict: "pass".to_owned(),
            verdict_kind: "pass-fail".to_owned(),
            attempts: 1,
            started_at: summary_fixture().first_activity_at,
            ended_at: summary_fixture().last_activity_at,
            execution_plane: None,
            defects: Vec::new(),
            artifacts: Vec::new(),
            model_invocations: Vec::new(),
            spend: None,
            schema_version: "evidence-envelope.v0".to_owned(),
        };
        let stage_json = serde_json::to_string(&stage).expect("serializable");
        assert!(stage_json.starts_with("{\"kind\":\"stage\",\"at\":"));
        // The v0 `kind` field is renamed; `spend` is explicit null.
        assert!(stage_json.contains("\"stage_kind\":\"deterministic\""));
        assert!(stage_json.contains("\"spend\":null"));

        let report = SpendReport {
            groups: vec![SpendGroup {
                ticket_path: UNKNOWN.to_owned(),
                totals: RunSpend::zero(),
                requests: vec![RequestSpend {
                    request_id: "r1".to_owned(),
                    totals: RunSpend::zero(),
                }],
            }],
            total: RunSpend::zero(),
            models: vec![ModelSpend {
                provider: "test-provider".to_owned(),
                model: "test-model".to_owned(),
                totals: RunSpend::zero(),
            }],
            stages: vec![StageSpend {
                stage_name: "architect".to_owned(),
                totals: RunSpend::zero(),
            }],
        };
        let report_json = serde_json::to_string(&report).expect("serializable");
        assert!(report_json.starts_with("{\"groups\":[{\"ticket_path\":\"unknown\",\"totals\":"));
        assert!(report_json.contains("\"requests\":[{\"request_id\":\"r1\",\"totals\":"));
        // The frozen pre-breakdown keys keep their order; the appended
        // breakdowns follow `total`.
        assert!(report_json.contains("\"total\":{\"cost_usd\":0.0,\"input_tokens\":0,\"cached_input_tokens\":0,\"output_tokens\":0,\"invocations\":0},\"models\":[{\"provider\":\"test-provider\",\"model\":\"test-model\",\"totals\":"));
        assert!(report_json.contains("\"stages\":[{\"stage_name\":\"architect\",\"totals\":"));
        assert!(report_json.ends_with("}]}"));

        // Pre-breakdown JSON (no `models`/`stages` keys) still
        // deserializes: both default to empty.
        let old: SpendReport = serde_json::from_str(
            "{\"groups\":[],\"total\":{\"cost_usd\":0.0,\"input_tokens\":0,\
             \"cached_input_tokens\":0,\"output_tokens\":0,\"invocations\":0}}",
        )
        .expect("pre-breakdown report deserializes");
        assert!(old.models.is_empty());
        assert!(old.stages.is_empty());
    }

    #[test]
    fn stage_names_from_envelope_is_tolerant_and_extracts_pairs() {
        // Well-formed stages yield (stage_id, name) pairs in order.
        let envelope = serde_json::to_vec(&serde_json::json!({
            "stages": [
                { "stage_id": "s1", "name": "architect" },
                { "stage_id": "s2", "name": "code" },
                { "stage_id": "s3" },
                { "name": "no id" },
                { "stage_id": 7, "name": "non-string id" },
            ],
        }))
        .expect("serializable fixture");
        assert_eq!(
            stage_names_from_envelope(&envelope),
            vec![
                ("s1".to_owned(), "architect".to_owned()),
                ("s2".to_owned(), "code".to_owned()),
            ]
        );
        // Undecodable bytes, non-object JSON, and a non-array `stages`
        // all yield nothing — never a panic or an error.
        assert!(stage_names_from_envelope(b"not json").is_empty());
        assert!(stage_names_from_envelope(b"[1,2]").is_empty());
        assert!(stage_names_from_envelope(br#"{"stages":"text"}"#).is_empty());
        assert!(stage_names_from_envelope(b"{}").is_empty());
    }

    #[test]
    fn run_detail_round_trips_through_json() {
        let detail = RunDetail {
            summary: summary_fixture(),
            events: vec![TimelineEvent::Escalation {
                at: summary_fixture().last_activity_at,
                gate: "plan-approval".to_owned(),
                iterations: 2,
                defects: vec!["d1".to_owned()],
                disposition: None,
            }],
            spend: RunSpend::zero(),
        };
        let json = serde_json::to_string(&detail).expect("serializable");
        let back: RunDetail = serde_json::from_str(&json).expect("deserializable");
        assert_eq!(back, detail);
    }

    #[test]
    fn queue_and_sub_status_deserialize_inverse_of_wire_spelling() {
        for queue in [
            Queue::InFlight,
            Queue::AwaitingRatification,
            Queue::Escalated,
            Queue::Terminal,
        ] {
            let json = serde_json::to_string(&queue).expect("serializable");
            let back: Queue = serde_json::from_str(&json).expect("deserializable");
            assert_eq!(back, queue);
        }
        assert!(serde_json::from_str::<Queue>("\"bogus\"").is_err());
        for sub_status in [
            SubStatus::Planning,
            SubStatus::DispatchedAwaitingEvidence,
            SubStatus::Converged,
            SubStatus::Ratified,
            SubStatus::ExecutionDispatched,
            SubStatus::PublicationParked,
            SubStatus::GateParked("gate-parked:merge-window".to_owned()),
            SubStatus::ExecutionKilled,
            SubStatus::ResolutionAccepted,
            SubStatus::Unreadable,
            SubStatus::Unknown,
            SubStatus::Abandoned,
            SubStatus::Rejected,
            SubStatus::Completed,
            SubStatus::EscalationGate("plan-approval".to_owned()),
        ] {
            let json = serde_json::to_string(&sub_status).expect("serializable");
            let back: SubStatus = serde_json::from_str(&json).expect("deserializable");
            assert_eq!(back, sub_status);
        }
        // An arbitrary non-reserved string still falls back to the
        // escalation-gate variant (SALSA-3-18 behavior preserved).
        assert_eq!(
            serde_json::from_str::<SubStatus>("\"some-escalation\"").expect("deserializable"),
            SubStatus::EscalationGate("some-escalation".to_owned())
        );
    }

    // -----------------------------------------------------------------
    // SALSA-3-24: parked-state refinement helpers.
    // -----------------------------------------------------------------

    const PLANNING_ID: &str = "01900000-0000-7000-8000-000000000001";
    const EXECUTION_ID: &str = "01900000-0000-7000-8000-00000000000e";

    fn execution_key(planning: &str) -> String {
        format!(
            "execution:{EXECUTION_ID}:{planning}:0:sha256:{}",
            "a".repeat(64)
        )
    }

    fn dispatch_narration(consumer_key: &str) -> Vec<u8> {
        v2_envelope(
            "plan",
            "pending",
            json!({}),
            Some(json!([{
                "approval_id": "01900000-0000-7000-8000-00000000000a",
                "gate": "happy-gate",
                "approved_digest": format!("sha256:{}", "a".repeat(64)),
                "consumer_key": consumer_key,
                "consumed_at": "2026-11-30T16:00:00Z",
            }])),
        )
    }

    #[test]
    fn execution_key_parses_and_rejects_non_execution_keys() {
        let key = parse_execution_key(&execution_key(PLANNING_ID)).expect("parses");
        assert_eq!(key.execution_request_id, EXECUTION_ID);
        assert_eq!(key.planning_request_id, PLANNING_ID);
        for rejected in [
            "builder".to_owned(),
            format!(
                "gate-go:{PLANNING_ID}:0:merge-window:sha256:{}",
                "a".repeat(64)
            ),
            format!("execution:{EXECUTION_ID}:{PLANNING_ID}:0:sha256:short"),
            format!(
                "execution:{EXECUTION_ID}:{PLANNING_ID}:x:sha256:{}",
                "a".repeat(64)
            ),
            "execution:tooshort".to_owned(),
        ] {
            assert!(parse_execution_key(&rejected).is_none(), "{rejected}");
        }
    }

    #[test]
    fn dispatched_execution_id_recognizes_only_this_plannings_dispatch() {
        let bytes = dispatch_narration(&execution_key(PLANNING_ID));
        assert_eq!(
            dispatched_execution_id(&bytes, PLANNING_ID),
            Some(EXECUTION_ID.to_owned())
        );
        // A gate-GO release narration is not a dispatch.
        let gate_go = dispatch_narration(&format!(
            "gate-go:{PLANNING_ID}:0:merge-window:sha256:{}",
            "a".repeat(64)
        ));
        assert_eq!(dispatched_execution_id(&gate_go, PLANNING_ID), None);
        // A dispatch bound to a different planning request is ignored.
        assert_eq!(
            dispatched_execution_id(&bytes, "01900000-0000-7000-8000-0000000000ff"),
            None
        );
    }

    /// MAMBO-5-07 (gap #78): only an abandoned execute terminal — the kill
    /// switch's record — closes the parent; every other child shape leaves
    /// the refinement on its existing paths.
    #[test]
    fn killed_execution_recognizes_only_abandoned_execute_terminals() {
        assert!(killed_execution(&v2_envelope(
            "execute",
            "abandoned",
            json!({}),
            None
        )));
        assert!(!killed_execution(&v2_envelope(
            "execute",
            "accepted",
            json!({}),
            None
        )));
        assert!(!killed_execution(&v2_envelope(
            "plan",
            "abandoned",
            json!({}),
            None
        )));
        assert!(!killed_execution(b"not json"));
    }

    #[test]
    fn accepted_execution_measures_require_accepted_execute_with_both_measures() {
        let result_tree = format!("sha256:{}", "b".repeat(64));
        let ticket = format!("sha256:{}", "c".repeat(64));
        let accepted = v2_envelope(
            "execute",
            "accepted",
            json!({ "measures": [
                format!("admission.ticket_digest={ticket}"),
                format!("result-tree.v1={result_tree}"),
            ]}),
            None,
        );
        assert_eq!(
            accepted_execution_measures(&accepted),
            Some((result_tree.clone(), ticket))
        );
        let pending = v2_envelope("execute", "pending", json!({}), None);
        assert_eq!(accepted_execution_measures(&pending), None);
        let wrong_type = v2_envelope(
            "plan",
            "accepted",
            json!({ "measures": [format!("result-tree.v1={result_tree}")] }),
            None,
        );
        assert_eq!(accepted_execution_measures(&wrong_type), None);
        let missing_measure = v2_envelope(
            "execute",
            "accepted",
            json!({ "measures": [format!("result-tree.v1={result_tree}")] }),
            None,
        );
        assert_eq!(accepted_execution_measures(&missing_measure), None);
    }

    #[test]
    fn gate_parked_refinement_mirrors_the_fail_closed_grammar() {
        // Declared gate ⇒ gate-parked with the identifier verbatim.
        assert_eq!(
            gate_parked_sub_status(Some(b"# T\n\nGate: merge-window\n")),
            Some(SubStatus::GateParked("gate-parked:merge-window".to_owned()))
        );
        // Ungated ⇒ no refinement (stays execution-dispatched).
        assert_eq!(gate_parked_sub_status(Some(b"# T\n\nbody\n")), None);
        // Malformed, duplicate, near-miss, or missing ticket ⇒ fail closed.
        for parked in [
            gate_parked_sub_status(Some(b"Gate: two words\n")),
            gate_parked_sub_status(Some(b"Gate: a\nGate: b\n")),
            gate_parked_sub_status(Some(b"gate: merge-window\n")),
            gate_parked_sub_status(Some(b"\xff\xfe")),
            gate_parked_sub_status(None),
        ] {
            assert_eq!(
                parked,
                Some(SubStatus::GateParked("gate-parked:unknown".to_owned()))
            );
        }
    }
}
