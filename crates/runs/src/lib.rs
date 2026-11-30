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
//! - **Total.** Every run (any request id in `evidence_records` or
//!   `intake_records`) lands in exactly one queue. A malformed envelope
//!   never panics, never disappears, and never fails the whole listing —
//!   it classifies as `escalated/unreadable`.
//! - **Ticket path provenance.** `ticket_path` comes only from
//!   `intake_records.declared_ticket_path` (when that column exists in the
//!   connected database) — never derived from pins, artifacts, target refs,
//!   or filenames. Absent column, absent row, NULL, or empty ⇒ `"unknown"`.
//! - **Deterministic order.** Most recent activity first, then request id
//!   ascending as the tie-break; the ordering is produced by SQL and
//!   preserved verbatim by consumers.

use std::collections::HashMap;
use std::fmt;

use chrono::{DateTime, Utc};
use contracts::{
    EVIDENCE_SCHEMA_VERSION, EVIDENCE_SCHEMA_VERSION_V1, EVIDENCE_SCHEMA_VERSION_V2,
    EvidenceEnvelope, EvidenceEnvelopeV1, EvidenceEnvelopeV2, EvidenceRequestTypeV1,
    EvidenceSchemaVersionProbe, OutcomeStatus,
};
use serde::{Serialize, Serializer};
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

/// The finer-grained position inside a queue (ticket §5 and §7 Amendment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubStatus {
    /// E3: an intake row admitted the request but no evidence exists yet.
    Planning,
    /// Latest envelope is `pending` without consumptions: the planning loop
    /// converged and the record awaits ratification.
    Converged,
    /// E2: an accepted grant record — the operator ratified the plan and
    /// execution has not been dispatched yet.
    Ratified,
    /// Latest envelope is `pending` with a non-empty `consumptions` array
    /// (a v2 consumption narration): execution was dispatched.
    ExecutionDispatched,
    /// E2: an accepted disposition-resolution record — the operator resolved
    /// an escalation and the run re-enters the pipeline.
    ResolutionAccepted,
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
            Self::Converged => "converged",
            Self::Ratified => "ratified",
            Self::ExecutionDispatched => "execution-dispatched",
            Self::ResolutionAccepted => "resolution-accepted",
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

/// One run in the index. Serde field order is the frozen JSON key order —
/// do not reorder fields.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunSummary {
    pub request_id: String,
    pub workflow_type: String,
    pub ticket_path: String,
    pub risk_tier: String,
    pub queue: Queue,
    pub sub_status: SubStatus,
    pub first_activity_at: DateTime<Utc>,
    pub last_activity_at: DateTime<Utc>,
    pub evidence_record_count: i64,
}

/// Listing filter. `queue: None` lists every run.
#[derive(Debug, Clone, Copy, Default)]
pub struct RunsFilter {
    pub queue: Option<Queue>,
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
/// `intake_records.declared_ticket_path`? Checked once per [`RunsStore::list`]
/// call — never cached across calls — so the same binary works against both
/// schema generations (the column ships with a later ticket's migration).
const CAPABILITY_SQL: &str = "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_attribute WHERE attrelid = pg_catalog.to_regclass('public.intake_records') AND attname = 'declared_ticket_path' AND attnum > 0 AND NOT attisdropped) AS has_declared_ticket_path";

/// Batch approval load: one query for the whole listing (never per-run),
/// bound as a single text array cast to `uuid[]`. Deterministic order.
const APPROVALS_SQL: &str = "SELECT request_id::text AS request_id, gate, state, (extract(epoch FROM granted_at) * 1000000)::bigint AS granted_at_us FROM approvals WHERE request_id = ANY($1::uuid[]) ORDER BY granted_at ASC, approval_id ASC";

/// The run-universe query, parameterized only by the ticket-path projection
/// (the absent-column variant must not name the column anywhere, or the
/// whole statement fails to prepare).
fn runs_query(ticket_path_projection: &str) -> String {
    format!(
        "SELECT u.request_id::text AS request_id, \
         (extract(epoch FROM COALESCE(agg.first_activity_at, i.admitted_at)) * 1000000)::bigint AS first_activity_at_us, \
         (extract(epoch FROM COALESCE(agg.last_activity_at, i.admitted_at)) * 1000000)::bigint AS last_activity_at_us, \
         COALESCE(agg.evidence_record_count, 0)::bigint AS evidence_record_count, \
         latest.envelope AS latest_envelope, \
         i.risk_tier AS intake_risk_tier, \
         {ticket_path_projection}, \
         (i.request_id IS NOT NULL) AS has_intake \
         FROM (SELECT request_id FROM evidence_records UNION SELECT request_id FROM intake_records) AS u \
         LEFT JOIN (SELECT request_id, min(inserted_at) AS first_activity_at, max(inserted_at) AS last_activity_at, count(*)::bigint AS evidence_record_count, max(seq) AS latest_seq FROM evidence_records GROUP BY request_id) AS agg ON agg.request_id = u.request_id \
         LEFT JOIN evidence_records AS latest ON latest.seq = agg.latest_seq \
         LEFT JOIN intake_records AS i ON i.request_id = u.request_id \
         ORDER BY COALESCE(agg.last_activity_at, i.admitted_at) DESC NULLS LAST, u.request_id ASC"
    )
}

const TICKET_PATH_PRESENT_PROJECTION: &str = "i.declared_ticket_path AS ticket_path";
const TICKET_PATH_ABSENT_PROJECTION: &str = "NULL::text AS ticket_path";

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
            EVIDENCE_SCHEMA_VERSION_V2 => {
                Some(Self::V2(Box::new(serde_json::from_slice(bytes).ok()?)))
            }
            _ => None,
        }
    }

    fn outcome_status(&self) -> OutcomeStatus {
        match self {
            Self::V0(envelope) => envelope.outcome.status,
            Self::V1(envelope) => envelope.outcome.status,
            Self::V2(envelope) => envelope.outcome.status,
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
        }
    }

    /// v2 consumption narration: `consumptions` present and non-empty.
    fn has_consumptions(&self) -> bool {
        match self {
            Self::V0(_) | Self::V1(_) => false,
            Self::V2(envelope) => envelope
                .consumptions
                .as_ref()
                .is_some_and(|consumptions| !consumptions.is_empty()),
        }
    }

    /// v2 disposition resolution: `outcome.disposition` present.
    fn has_disposition(&self) -> bool {
        match self {
            Self::V0(_) | Self::V1(_) => false,
            Self::V2(envelope) => envelope.outcome.disposition.is_some(),
        }
    }

    /// v0 envelopes predate `request_type` and are plan-era by definition.
    fn request_type(&self) -> EvidenceRequestTypeV1 {
        match self {
            Self::V0(_) => EvidenceRequestTypeV1::Plan,
            Self::V1(envelope) => envelope.request_type,
            Self::V2(envelope) => envelope.request_type,
        }
    }

    fn workflow_type(&self) -> &'static str {
        self.request_type().as_str()
    }

    fn risk_tier(&self) -> &'static str {
        match self {
            Self::V0(envelope) => envelope.policy.risk_tier.as_str(),
            Self::V1(envelope) => envelope.policy.risk_tier.as_str(),
            Self::V2(envelope) => envelope.policy.risk_tier.as_str(),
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
        }
    }
}

const fn unreadable() -> EnvelopeClassification {
    EnvelopeClassification {
        queue: Queue::Escalated,
        sub_status: SubStatus::Unreadable,
        workflow_type: None,
        risk_tier: None,
    }
}

/// The closed queue decision table (first match wins; ticket §5 + §7
/// Amendment E1–E3 + the v0 escalated-without-diagnosis defensive row).
/// Never panics; the approvals-ledger rows corroborate the grant branch but
/// decide no verdict at this schema generation.
fn classify_envelope(bytes: &[u8], approvals: &[ApprovalRecord]) -> EnvelopeClassification {
    if evidence::validate_declared(bytes).is_err() {
        return unreadable();
    }
    // validate_declared accepted the bytes, so this decode cannot fail;
    // fail closed to unreadable anyway rather than panic.
    let Some(latest) = LatestEnvelope::parse(bytes) else {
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
            if latest.has_consumptions() {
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
    intake_risk_tier: Option<String>,
    ticket_path: Option<String>,
    has_intake: bool,
}

impl RunRow {
    fn decode(row: &PgRow) -> Result<Self, RunsError> {
        Ok(Self {
            request_id: row.try_get("request_id")?,
            first_activity_at_us: row.try_get("first_activity_at_us")?,
            last_activity_at_us: row.try_get("last_activity_at_us")?,
            evidence_record_count: row.try_get("evidence_record_count")?,
            latest_envelope: row.try_get("latest_envelope")?,
            intake_risk_tier: row.try_get("intake_risk_tier")?,
            ticket_path: row.try_get("ticket_path")?,
            has_intake: row.try_get("has_intake")?,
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

/// E1: `ticket_path` only from `declared_ticket_path` — non-empty value or
/// `"unknown"`; never derived from any other source.
fn ticket_path_value(ticket_path: Option<String>) -> String {
    match ticket_path {
        Some(path) if !path.is_empty() => path,
        _ => UNKNOWN.to_owned(),
    }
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
        if !row.has_intake {
            return Err(RunsError::Corrupt(format!(
                "request {}: in the run universe with neither evidence nor intake",
                row.request_id
            )));
        }
        // E3: admitted at intake, no evidence yet — planning has not
        // produced its first record.
        (Queue::InFlight, SubStatus::Planning, None, None)
    } else {
        let Some(envelope) = row.latest_envelope.as_deref() else {
            return Err(RunsError::Corrupt(format!(
                "request {}: evidence records exist but the latest envelope is missing",
                row.request_id
            )));
        };
        let classification = classify_envelope(envelope, approvals);
        (
            classification.queue,
            classification.sub_status,
            classification.workflow_type,
            classification.risk_tier,
        )
    };

    let workflow_type = workflow_type.unwrap_or_else(|| UNKNOWN.to_owned());
    let risk_tier = envelope_risk_tier
        .or(row.intake_risk_tier)
        .unwrap_or_else(|| UNKNOWN.to_owned());

    Ok(RunSummary {
        request_id: row.request_id,
        workflow_type,
        ticket_path: ticket_path_value(row.ticket_path),
        risk_tier,
        queue,
        sub_status,
        first_activity_at,
        last_activity_at,
        evidence_record_count: row.evidence_record_count,
    })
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
        let has_ticket_path: bool = sqlx::query_scalar(CAPABILITY_SQL)
            .fetch_one(&self.pool)
            .await?;
        let projection = if has_ticket_path {
            TICKET_PATH_PRESENT_PROJECTION
        } else {
            TICKET_PATH_ABSENT_PROJECTION
        };
        let rows = sqlx::query(&runs_query(projection))
            .fetch_all(&self.pool)
            .await?;
        let decoded = rows
            .iter()
            .map(RunRow::decode)
            .collect::<Result<Vec<_>, _>>()?;

        let request_ids: Vec<String> = decoded.iter().map(|row| row.request_id.clone()).collect();
        let approvals_by_request = self.load_approvals(&request_ids).await?;
        let no_approvals: Vec<ApprovalRecord> = Vec::new();

        let mut summaries = Vec::with_capacity(decoded.len());
        for row in decoded {
            let approvals = approvals_by_request
                .get(&row.request_id)
                .unwrap_or(&no_approvals);
            let summary = summarize_run(row, approvals)?;
            if filter.queue.is_none_or(|queue| queue == summary.queue) {
                summaries.push(summary);
            }
        }
        Ok(summaries)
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    fn run_row(evidence_record_count: i64, latest: Option<Vec<u8>>, has_intake: bool) -> RunRow {
        RunRow {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            first_activity_at_us: Some(1_767_200_000_000_000),
            last_activity_at_us: Some(1_767_200_600_000_000),
            evidence_record_count,
            latest_envelope: latest,
            intake_risk_tier: None,
            ticket_path: None,
            has_intake,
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
        assert_eq!(SubStatus::Converged.label(), "converged");
        assert_eq!(SubStatus::Ratified.label(), "ratified");
        assert_eq!(
            SubStatus::ExecutionDispatched.label(),
            "execution-dispatched"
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
            format!("{manifest_dir}/../salsa-cli/src/runs.rs"),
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
            let query = runs_query(projection);
            assert!(query.starts_with("SELECT "));
        }
        // The absent-column variant must never name the column.
        assert!(!runs_query(TICKET_PATH_ABSENT_PROJECTION).contains("declared_ticket_path"));
        assert!(runs_query(TICKET_PATH_PRESENT_PROJECTION).contains("i.declared_ticket_path"));
    }
}
