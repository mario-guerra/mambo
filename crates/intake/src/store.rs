//! Durable intake admission records (SALSA-3-12, E3-01).
//!
//! Postgres (`intake/0001_intake_records.sql`) is the sole production
//! authority for request → invocation → ticket correlation; the runtime
//! role holds SELECT and INSERT only, so admission history is physically
//! append-only. The in-memory variant exists for the non-database unit
//! suite exactly as `WorkflowInitiator::Stub` does for dispatch:
//! production configuration never constructs it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, Utc};
use contracts::{PolicyDecisionValue, RiskTier};
use run_state::WorkflowKind;
use sqlx::{PgPool, Row};

/// One immutable admission record, written strictly before dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeRecord {
    /// Lowercase hyphenated UUID text (the envelope id's `Display` form).
    pub request_id: String,
    /// `sha256:` + 64 lowercase hex over the canonical envelope serialization.
    pub ticket_digest: String,
    pub requester_principal: String,
    /// The requester-claimed envelope `created_at`.
    pub submitted_at: DateTime<Utc>,
    pub risk_tier: RiskTier,
    /// The repo@sha pins resolved at first admission; authoritative for
    /// any re-dispatch of the same request.
    pub target_refs: Vec<String>,
    pub policy_rule: String,
    pub policy_decision: PolicyDecisionValue,
    /// The canonical document identity declared at admission
    /// (`targets[0].paths[0]`): the SALSA-3-11 lint's resolved ticket
    /// path for plan requests, the readability-verified epic path for
    /// program requests; `None` for every other request type
    /// (SALSA-3-21).
    pub declared_ticket_path: Option<String>,
}

/// Durable-store failures. Never interpreted as "record absent".
#[derive(Debug)]
pub struct StoreError(pub String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "intake record store error: {}", self.0)
    }
}

impl std::error::Error for StoreError {}

impl From<sqlx::Error> for StoreError {
    fn from(error: sqlx::Error) -> Self {
        Self(error.to_string())
    }
}

/// One run-state enqueue rider (ADR-0014 §S2): the direct replacement for
/// the Restate ingress send, written in the same transaction as the
/// admission record so exactly-once is the admission write's uniqueness.
#[derive(Debug, Clone)]
pub struct RunEnqueue {
    /// The run key — the same workflow key the Restate deployment used
    /// (the request id for admissions).
    pub run_key: String,
    pub workflow: WorkflowKind,
    /// The durable request body the engine deserializes to drive the run —
    /// byte-compatible with the retired Restate ingress body.
    pub payload: serde_json::Value,
}

/// Test-only in-process store (`WorkflowInitiator::Stub` precedent).
#[derive(Clone, Default)]
pub struct MemoryStore {
    records: Arc<Mutex<HashMap<String, IntakeRecord>>>,
    dispatches: Arc<Mutex<HashMap<String, String>>>,
    /// Enqueued run-state rows (run_key → (workflow, payload)), mirroring
    /// the Postgres `run_state` projection's exactly-once insert.
    runs: Arc<Mutex<HashMap<String, (WorkflowKind, serde_json::Value)>>>,
    /// When set, every write fails with this message (fail-closed tests).
    refuse_writes: Option<String>,
}

impl MemoryStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A store whose writes always fail, for fail-closed admission tests.
    #[must_use]
    pub fn refusing_writes(message: impl Into<String>) -> Self {
        Self {
            refuse_writes: Some(message.into()),
            ..Self::default()
        }
    }

    /// The enqueued run row for a run key, for admission tests.
    ///
    /// # Panics
    ///
    /// The runs lock being poisoned.
    #[must_use]
    pub fn enqueued_run(&self, run_key: &str) -> Option<(WorkflowKind, serde_json::Value)> {
        self.runs.lock().expect("runs lock").get(run_key).cloned()
    }
}

/// The authoritative intake record store.
#[derive(Clone)]
pub enum IntakeStore {
    /// Test-only: production configuration never constructs this.
    Memory(MemoryStore),
    /// The factory database via the runtime writer role.
    Postgres(PgPool),
}

const RECORD_COLUMNS: &str = "request_id::text AS request_id, ticket_digest, \
     requester_principal, \
     (extract(epoch FROM submitted_at) * 1000000)::bigint AS submitted_at_us, \
     risk_tier, target_refs::text AS target_refs, policy_rule, policy_decision, \
     declared_ticket_path";

impl IntakeStore {
    /// Looks up the admission record for a request id.
    pub async fn find_record(&self, request_id: &str) -> Result<Option<IntakeRecord>, StoreError> {
        match self {
            Self::Memory(store) => Ok(store
                .records
                .lock()
                .map_err(|_| StoreError("memory store is poisoned".to_owned()))?
                .get(request_id)
                .cloned()),
            Self::Postgres(pool) => {
                let row = sqlx::query(&format!(
                    "SELECT {RECORD_COLUMNS} FROM intake_records WHERE request_id = $1::uuid"
                ))
                .bind(request_id)
                .fetch_optional(pool)
                .await?;
                row.map(|row| record_from_row(&row)).transpose()
            }
        }
    }

    /// Inserts an admission record; a concurrent duplicate insert of the
    /// same request id is tolerated (first writer wins, nothing changes).
    pub async fn insert_record(&self, record: &IntakeRecord) -> Result<(), StoreError> {
        self.insert_record_with_run(record, None).await
    }

    /// Inserts an admission record and, when the engine initiator rides
    /// along, the run-state enqueue in the SAME transaction (ADR-0014
    /// §S2): the admission write's uniqueness is the exactly-once start
    /// guarantee, and a crash between the two is impossible by
    /// construction. Both writes are conflict-tolerant, so a duplicate
    /// admission changes nothing.
    pub async fn insert_record_with_run(
        &self,
        record: &IntakeRecord,
        run: Option<&RunEnqueue>,
    ) -> Result<(), StoreError> {
        match self {
            Self::Memory(store) => {
                if let Some(message) = &store.refuse_writes {
                    return Err(StoreError(message.clone()));
                }
                store
                    .records
                    .lock()
                    .map_err(|_| StoreError("memory store is poisoned".to_owned()))?
                    .entry(record.request_id.clone())
                    .or_insert_with(|| record.clone());
                if let Some(run) = run {
                    store
                        .runs
                        .lock()
                        .map_err(|_| StoreError("memory store is poisoned".to_owned()))?
                        .entry(run.run_key.clone())
                        .or_insert_with(|| (run.workflow, run.payload.clone()));
                }
                Ok(())
            }
            Self::Postgres(pool) => {
                let target_refs = serde_json::to_string(&record.target_refs)
                    .map_err(|error| StoreError(error.to_string()))?;
                let mut transaction = pool.begin().await?;
                sqlx::query(
                    "INSERT INTO intake_records \
                     (request_id, ticket_digest, requester_principal, submitted_at, \
                      risk_tier, target_refs, policy_rule, policy_decision, \
                      declared_ticket_path, disposition) \
                     VALUES ($1::uuid, $2, $3, to_timestamp($4::bigint / 1000000.0), \
                             $5, $6::jsonb, $7, $8, $9, 'admitted') \
                     ON CONFLICT (request_id) DO NOTHING",
                )
                .bind(&record.request_id)
                .bind(&record.ticket_digest)
                .bind(&record.requester_principal)
                .bind(record.submitted_at.timestamp_micros())
                .bind(record.risk_tier.as_str())
                .bind(target_refs)
                .bind(&record.policy_rule)
                .bind(record.policy_decision.as_str())
                .bind(&record.declared_ticket_path)
                .execute(&mut *transaction)
                .await?;
                if let Some(run) = run {
                    run_state::enqueue_in(
                        &mut *transaction,
                        &run.run_key,
                        run.workflow,
                        &run.payload,
                    )
                    .await
                    .map_err(|error| StoreError(error.to_string()))?;
                }
                transaction.commit().await?;
                Ok(())
            }
        }
    }

    /// Idempotently enqueues a run-state row outside an admission insert —
    /// the re-dispatch path for a request admitted before its run was
    /// recorded (the Restate re-send window, now a conflict-tolerant
    /// insert).
    pub async fn enqueue_run(&self, run: &RunEnqueue) -> Result<(), StoreError> {
        match self {
            Self::Memory(store) => {
                if let Some(message) = &store.refuse_writes {
                    return Err(StoreError(message.clone()));
                }
                store
                    .runs
                    .lock()
                    .map_err(|_| StoreError("memory store is poisoned".to_owned()))?
                    .entry(run.run_key.clone())
                    .or_insert_with(|| (run.workflow, run.payload.clone()));
                Ok(())
            }
            Self::Postgres(pool) => {
                run_state::enqueue_in(pool, &run.run_key, run.workflow, &run.payload)
                    .await
                    .map_err(|error| StoreError(error.to_string()))?;
                Ok(())
            }
        }
    }

    /// Looks up the recorded invocation correlation for a request id.
    pub async fn find_invocation(&self, request_id: &str) -> Result<Option<String>, StoreError> {
        match self {
            Self::Memory(store) => Ok(store
                .dispatches
                .lock()
                .map_err(|_| StoreError("memory store is poisoned".to_owned()))?
                .get(request_id)
                .cloned()),
            Self::Postgres(pool) => Ok(sqlx::query_scalar(
                "SELECT invocation_id FROM intake_dispatches WHERE request_id = $1::uuid",
            )
            .bind(request_id)
            .fetch_optional(pool)
            .await?),
        }
    }

    /// Records the invocation correlation and returns the authoritative
    /// one: under a duplicate race the first recorded correlation wins and
    /// is returned to every caller.
    pub async fn record_invocation(
        &self,
        request_id: &str,
        invocation_id: &str,
    ) -> Result<String, StoreError> {
        match self {
            Self::Memory(store) => {
                if let Some(message) = &store.refuse_writes {
                    return Err(StoreError(message.clone()));
                }
                Ok(store
                    .dispatches
                    .lock()
                    .map_err(|_| StoreError("memory store is poisoned".to_owned()))?
                    .entry(request_id.to_owned())
                    .or_insert_with(|| invocation_id.to_owned())
                    .clone())
            }
            Self::Postgres(pool) => {
                sqlx::query(
                    "INSERT INTO intake_dispatches (request_id, invocation_id) \
                     VALUES ($1::uuid, $2) ON CONFLICT (request_id) DO NOTHING",
                )
                .bind(request_id)
                .bind(invocation_id)
                .execute(pool)
                .await?;
                self.find_invocation(request_id).await?.ok_or_else(|| {
                    StoreError("recorded invocation correlation is unreadable".to_owned())
                })
            }
        }
    }
}

fn record_from_row(row: &sqlx::postgres::PgRow) -> Result<IntakeRecord, StoreError> {
    let submitted_at_us: i64 = row.try_get("submitted_at_us")?;
    let submitted_at = DateTime::from_timestamp_micros(submitted_at_us)
        .ok_or_else(|| StoreError(format!("unrepresentable timestamp: {submitted_at_us}µs")))?;
    let tier: String = row.try_get("risk_tier")?;
    let risk_tier = *RiskTier::ALL
        .iter()
        .find(|candidate| candidate.as_str() == tier)
        .ok_or_else(|| StoreError(format!("unknown risk tier: {tier}")))?;
    let decision: String = row.try_get("policy_decision")?;
    let policy_decision = *PolicyDecisionValue::ALL
        .iter()
        .find(|candidate| candidate.as_str() == decision)
        .ok_or_else(|| StoreError(format!("unknown policy decision: {decision}")))?;
    let target_refs: String = row.try_get("target_refs")?;
    let target_refs: Vec<String> =
        serde_json::from_str(&target_refs).map_err(|error| StoreError(error.to_string()))?;
    Ok(IntakeRecord {
        request_id: row.try_get("request_id")?,
        ticket_digest: row.try_get("ticket_digest")?,
        requester_principal: row.try_get("requester_principal")?,
        submitted_at,
        risk_tier,
        target_refs,
        policy_rule: row.try_get("policy_rule")?,
        policy_decision,
        declared_ticket_path: row.try_get("declared_ticket_path")?,
    })
}
