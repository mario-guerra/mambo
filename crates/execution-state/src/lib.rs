//! Durable execution operation state and atomic idempotency claims
//! (SALSA-2-11, E-SALSA-2-11-04/05), extracted beneath `orchestration`
//! so the publication pipeline (`gh`) and the delivery layer can read
//! execution state without a crate cycle. `orchestration` re-exports
//! everything here at its historical paths
//! (`orchestration::execution::persistence`).
//!
//! `execution_operations` rows protect artifact-producing operation
//! boundaries: `(request_id, stage_name, attempt)` is inserted as
//! `dispatched` and committed BEFORE the stage runner is invoked;
//! completion records the store-returned output digests, the verdict, the
//! completion disposition, and every associated claim in ONE transaction.
//! A `dispatched` row without completion found by a later invocation is
//! in-doubt: the caller escalates and never redispatches.
//!
//! `execution_claims` binds a request-scoped idempotency key to exactly
//! one digest. The first claim commits `{request_id, key, digest}`; a
//! replay with the identical triple returns the existing claim; the same
//! `(request_id, key)` with a different digest is a typed mismatch
//! failure. Claims from different requests are independent even under the
//! same contract-style key literal. No code path updates or deletes a
//! claim digest (and the migration grants no UPDATE/DELETE).

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub mod target;

/// The accountable principal for every execution stage (`config/identity.v1.toml`).
pub const ORCHESTRATION_PRINCIPAL: &str = "service/orchestration";
/// The literal final-result claim key (ticket N3).
pub const RESULT_TREE_CLAIM_KEY: &str = "request:result-tree:v1";

/// Result of a request-scoped claim operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimResult {
    /// This call durably bound the key to the digest.
    Claimed { digest: String },
    /// The identical binding already existed; the stored digest returns.
    Replayed { digest: String },
}

impl ClaimResult {
    #[must_use]
    pub fn digest(&self) -> &str {
        match self {
            Self::Claimed { digest } | Self::Replayed { digest } => digest,
        }
    }
}

/// Typed claim failure. `DigestMismatch` is the fail-closed answer to a
/// same-request/same-key claim that asserts different bytes.
#[derive(Debug)]
pub enum ClaimError {
    DigestMismatch {
        key: String,
        existing_digest: String,
        attempted_digest: String,
    },
    Database(String),
}

impl std::fmt::Display for ClaimError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DigestMismatch {
                key,
                existing_digest,
                attempted_digest,
            } => write!(
                formatter,
                "claim mismatch for key {key}: existing {existing_digest}, \
                 attempted {attempted_digest}"
            ),
            Self::Database(detail) => write!(formatter, "claim database failure: {detail}"),
        }
    }
}

impl std::error::Error for ClaimError {}

/// One claim to commit atomically with an operation completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingClaim {
    pub key: String,
    pub digest: String,
}

/// Completion disposition: `CleanupFailed` records valid primary work whose
/// cleanup failed — a completed operation that must escalate, never an
/// in-doubt one (E-SALSA-2-11-05).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompletionDisposition {
    Completed,
    CleanupFailed,
}

impl CompletionDisposition {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::CleanupFailed => "cleanup_failed",
        }
    }

    fn parse(value: &str) -> Result<Self, ExecutionStateError> {
        match value {
            "completed" => Ok(Self::Completed),
            "cleanup_failed" => Ok(Self::CleanupFailed),
            other => Err(ExecutionStateError::Corrupt(format!(
                "unknown completion disposition: {other}"
            ))),
        }
    }
}

/// A named output digest of a completed operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperationOutput {
    pub name: String,
    pub digest: String,
}

/// A completed operation row, as read back on replay. The durable
/// timestamps are the canonical stage timings for evidence assembly, so a
/// rebuilt terminal envelope is byte-identical across replays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletedOperation {
    pub stage_id: Uuid,
    pub verdict: String,
    pub disposition: CompletionDisposition,
    pub outputs: Vec<OperationOutput>,
    pub dispatched_at: chrono::DateTime<chrono::Utc>,
    pub completed_at: chrono::DateTime<chrono::Utc>,
}

/// The digest-anchored final operation of a request (SALSA-2-13 N9.4):
/// a completed operation plus the identifying and input-set columns the
/// publication admission consumes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinalOperation {
    pub stage_name: String,
    pub attempt: i32,
    pub input_digest_set: Vec<String>,
    pub operation: CompletedOperation,
}

/// Outcome of the pre-dispatch insert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchState {
    /// This call inserted the row; the caller owns the dispatch.
    Dispatched { stage_id: Uuid },
    /// The operation already completed; its durable outcome returns and
    /// the runner must NOT be invoked again.
    AlreadyCompleted(CompletedOperation),
    /// A prior invocation dispatched this operation and never completed
    /// it. In-doubt: escalate, never redispatch (E-SALSA-2-11-05).
    InDoubt { stage_id: Uuid },
}

#[derive(Debug)]
pub enum ExecutionStateError {
    Claim(ClaimError),
    Corrupt(String),
    Database(String),
}

impl std::fmt::Display for ExecutionStateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Claim(error) => error.fmt(formatter),
            Self::Corrupt(detail) => write!(formatter, "corrupt execution state: {detail}"),
            Self::Database(detail) => {
                write!(formatter, "execution state database failure: {detail}")
            }
        }
    }
}

impl std::error::Error for ExecutionStateError {}

impl From<sqlx::Error> for ExecutionStateError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error.to_string())
    }
}

/// Columns needed to rebuild a completed (or in-doubt) operation. Ids read
/// back as text and timestamps as epoch microseconds, so no additional
/// sqlx driver features are required (matching the `approvals` precedent).
const COMPLETED_COLUMNS_QUERY: &str = "SELECT stage_id::text AS stage_id_text, state, \
     stage_verdict, completion_disposition, output_digest_set, \
     (extract(epoch FROM created_at) * 1000000)::bigint AS dispatched_us, \
     (extract(epoch FROM completed_at) * 1000000)::bigint AS completed_us \
     FROM execution_operations \
     WHERE request_id = $1::uuid AND stage_name = $2 AND attempt = $3";

/// Repository over the factory database for execution operation state and
/// request-scoped idempotency claims.
#[derive(Clone)]
pub struct ExecutionStateRepo {
    pool: PgPool,
}

impl ExecutionStateRepo {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Durably records `(request_id, stage_name, attempt)` as `dispatched`
    /// BEFORE any runner invocation. Replay semantics: an existing
    /// completed row returns its stored outcome; an existing dispatched
    /// row is in-doubt.
    pub async fn insert_dispatched(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
        stage_id: Uuid,
        input_digests: &[String],
    ) -> Result<DispatchState, ExecutionStateError> {
        let inputs = serde_json::to_value(input_digests)
            .map_err(|error| ExecutionStateError::Corrupt(error.to_string()))?;
        let inserted = sqlx::query(
            "INSERT INTO execution_operations \
             (request_id, stage_name, attempt, stage_id, state, input_digest_set) \
             VALUES ($1::uuid, $2, $3, $4::uuid, 'dispatched', $5) \
             ON CONFLICT (request_id, stage_name, attempt) DO NOTHING",
        )
        .bind(request_id.to_string())
        .bind(stage_name)
        .bind(attempt)
        .bind(stage_id.to_string())
        .bind(&inputs)
        .execute(&self.pool)
        .await?;
        if inserted.rows_affected() == 1 {
            return Ok(DispatchState::Dispatched { stage_id });
        }
        let row = sqlx::query(COMPLETED_COLUMNS_QUERY)
            .bind(request_id.to_string())
            .bind(stage_name)
            .bind(attempt)
            .fetch_one(&self.pool)
            .await?;
        let existing_stage_id = parse_stage_id(&row)?;
        let state: String = row.try_get("state")?;
        match state.as_str() {
            "dispatched" => Ok(DispatchState::InDoubt {
                stage_id: existing_stage_id,
            }),
            "completed" => Ok(DispatchState::AlreadyCompleted(completed_from_row(&row)?)),
            other => Err(ExecutionStateError::Corrupt(format!(
                "unknown operation state: {other}"
            ))),
        }
    }

    /// Atomically records operation completion: output digests, verdict,
    /// disposition, the one-way `dispatched → completed` transition, and
    /// every associated claim commit in ONE transaction. A claim mismatch
    /// aborts the whole transaction (the operation stays dispatched).
    /// Replaying an identical completion is idempotent.
    #[allow(clippy::too_many_arguments)]
    pub async fn complete_operation(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
        verdict: &str,
        disposition: CompletionDisposition,
        outputs: &[OperationOutput],
        claims: &[PendingClaim],
    ) -> Result<(), ExecutionStateError> {
        let output_set = serde_json::to_value(outputs)
            .map_err(|error| ExecutionStateError::Corrupt(error.to_string()))?;
        let mut transaction = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE execution_operations \
             SET state = 'completed', stage_verdict = $4, completion_disposition = $5, \
                 output_digest_set = $6, completed_at = now() \
             WHERE request_id = $1::uuid AND stage_name = $2 AND attempt = $3 \
               AND state = 'dispatched'",
        )
        .bind(request_id.to_string())
        .bind(stage_name)
        .bind(attempt)
        .bind(verdict)
        .bind(disposition.as_str())
        .bind(&output_set)
        .execute(&mut *transaction)
        .await?;
        if updated.rows_affected() == 0 {
            // Either the row does not exist (protocol violation) or it is
            // already completed (replay). Distinguish and verify.
            let row = sqlx::query(
                "SELECT state, stage_verdict, completion_disposition \
                 FROM execution_operations \
                 WHERE request_id = $1::uuid AND stage_name = $2 AND attempt = $3",
            )
            .bind(request_id.to_string())
            .bind(stage_name)
            .bind(attempt)
            .fetch_optional(&mut *transaction)
            .await?
            .ok_or_else(|| {
                ExecutionStateError::Corrupt(
                    "completion for an operation that was never dispatched".to_owned(),
                )
            })?;
            let verdict_stored: Option<String> = row.try_get("stage_verdict")?;
            if verdict_stored.as_deref() != Some(verdict) {
                return Err(ExecutionStateError::Corrupt(
                    "completion replay disagrees with the stored verdict".to_owned(),
                ));
            }
        }
        for claim in claims {
            claim_in_transaction(&mut transaction, request_id, stage_name, attempt, claim)
                .await
                .map_err(ExecutionStateError::Claim)?;
        }
        transaction.commit().await?;
        Ok(())
    }

    /// Reads one completed operation, when present.
    pub async fn completed_operation(
        &self,
        request_id: Uuid,
        stage_name: &str,
        attempt: i32,
    ) -> Result<Option<CompletedOperation>, ExecutionStateError> {
        let row = sqlx::query(&format!(
            "{COMPLETED_COLUMNS_QUERY} AND state = 'completed'"
        ))
        .bind(request_id.to_string())
        .bind(stage_name)
        .bind(attempt)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| completed_from_row(&row)).transpose()
    }

    /// The candidate patch digest a test-stage resume dispatches
    /// (SALSA-3-39): the `patch.v1` output of the request's most recent
    /// completed patch-producing operation — any completed `fix` beats
    /// `code`, higher attempts beat lower, exactly the precedence the
    /// routing machine applies. `None` when no completed operation
    /// recorded a patch: the escalated request has no testable candidate
    /// and a resume must refuse.
    pub async fn latest_completed_patch(
        &self,
        request_id: Uuid,
    ) -> Result<Option<String>, ExecutionStateError> {
        let row = sqlx::query(
            "SELECT output_digest_set FROM execution_operations \
             WHERE request_id = $1::uuid AND stage_name IN ('code', 'fix') \
             AND state = 'completed' \
             ORDER BY (stage_name = 'fix') DESC, attempt DESC LIMIT 1",
        )
        .bind(request_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let outputs: Option<serde_json::Value> = row.try_get("output_digest_set")?;
        let outputs: Vec<OperationOutput> = match outputs {
            Some(value) => serde_json::from_value(value)
                .map_err(|error| ExecutionStateError::Corrupt(error.to_string()))?,
            None => Vec::new(),
        };
        Ok(outputs
            .into_iter()
            .find(|output| output.name == stage_runner::execution::PATCH_ARTIFACT)
            .map(|output| output.digest))
    }

    /// Request-scoped claim-or-replay outside a completion transaction
    /// (used for pre-dispatch artifacts such as `test-command.v2`).
    pub async fn claim(
        &self,
        request_id: Uuid,
        key: &str,
        digest: &str,
    ) -> Result<ClaimResult, ClaimError> {
        let mut transaction = self
            .pool
            .begin()
            .await
            .map_err(|error| ClaimError::Database(error.to_string()))?;
        let result = claim_in_transaction(
            &mut transaction,
            request_id,
            "",
            0,
            &PendingClaim {
                key: key.to_owned(),
                digest: digest.to_owned(),
            },
        )
        .await?;
        transaction
            .commit()
            .await
            .map_err(|error| ClaimError::Database(error.to_string()))?;
        Ok(result)
    }

    /// Digest-anchored final-operation lookup (SALSA-2-13, ticket N9.4):
    /// returns the unique completed operation of `request_id` whose
    /// recorded outputs contain `result_tree_digest`. Zero matches,
    /// multiple matches, and malformed output sets all fail closed —
    /// publication never selects "the latest operation" by recency.
    pub async fn completed_operation_for_output_digest(
        &self,
        request_id: Uuid,
        result_tree_digest: &str,
    ) -> Result<FinalOperation, ExecutionStateError> {
        let rows = sqlx::query(
            "SELECT stage_id::text AS stage_id_text, stage_name, attempt, state, \
             stage_verdict, completion_disposition, output_digest_set, input_digest_set, \
             (extract(epoch FROM created_at) * 1000000)::bigint AS dispatched_us, \
             (extract(epoch FROM completed_at) * 1000000)::bigint AS completed_us \
             FROM execution_operations \
             WHERE request_id = $1::uuid AND state = 'completed'",
        )
        .bind(request_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        let mut matches = Vec::new();
        for row in &rows {
            let operation = completed_from_row(row)?;
            if !operation
                .outputs
                .iter()
                .any(|output| output.digest == result_tree_digest)
            {
                continue;
            }
            let inputs: Option<serde_json::Value> = row.try_get("input_digest_set")?;
            let input_digest_set: Vec<String> = match inputs {
                Some(value) => serde_json::from_value(value)
                    .map_err(|error| ExecutionStateError::Corrupt(error.to_string()))?,
                None => Vec::new(),
            };
            matches.push(FinalOperation {
                stage_name: row.try_get("stage_name")?,
                attempt: row.try_get("attempt")?,
                input_digest_set,
                operation,
            });
        }
        match matches.len() {
            1 => Ok(matches.remove(0)),
            0 => Err(ExecutionStateError::Corrupt(format!(
                "no completed operation of request {request_id} recorded output \
                 {result_tree_digest}"
            ))),
            many => Err(ExecutionStateError::Corrupt(format!(
                "{many} completed operations of request {request_id} recorded output \
                 {result_tree_digest}; the final operation must be unique"
            ))),
        }
    }

    /// Reads the digest bound to a request-scoped key, when claimed.
    pub async fn claimed_digest(
        &self,
        request_id: Uuid,
        key: &str,
    ) -> Result<Option<String>, ExecutionStateError> {
        let row = sqlx::query(
            "SELECT digest FROM execution_claims WHERE request_id = $1::uuid AND idempotency_key = $2",
        )
        .bind(request_id.to_string())
        .bind(key)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| row.try_get::<String, _>("digest").map_err(Into::into))
            .transpose()
    }
}

async fn claim_in_transaction(
    transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    request_id: Uuid,
    stage_name: &str,
    attempt: i32,
    claim: &PendingClaim,
) -> Result<ClaimResult, ClaimError> {
    let inserted = sqlx::query(
        "INSERT INTO execution_claims (request_id, idempotency_key, digest, stage_name, attempt) \
         VALUES ($1::uuid, $2, $3, $4, $5) \
         ON CONFLICT (request_id, idempotency_key) DO NOTHING",
    )
    .bind(request_id.to_string())
    .bind(&claim.key)
    .bind(&claim.digest)
    .bind(stage_name)
    .bind(attempt)
    .execute(&mut **transaction)
    .await
    .map_err(|error| ClaimError::Database(error.to_string()))?;
    if inserted.rows_affected() == 1 {
        return Ok(ClaimResult::Claimed {
            digest: claim.digest.clone(),
        });
    }
    let existing: String = sqlx::query_scalar(
        "SELECT digest FROM execution_claims WHERE request_id = $1::uuid AND idempotency_key = $2",
    )
    .bind(request_id.to_string())
    .bind(&claim.key)
    .fetch_one(&mut **transaction)
    .await
    .map_err(|error| ClaimError::Database(error.to_string()))?;
    if existing == claim.digest {
        Ok(ClaimResult::Replayed { digest: existing })
    } else {
        Err(ClaimError::DigestMismatch {
            key: claim.key.clone(),
            existing_digest: existing,
            attempted_digest: claim.digest.clone(),
        })
    }
}

fn parse_stage_id(row: &sqlx::postgres::PgRow) -> Result<Uuid, ExecutionStateError> {
    let text: String = row.try_get("stage_id_text")?;
    Uuid::parse_str(&text)
        .map_err(|error| ExecutionStateError::Corrupt(format!("invalid stage_id: {error}")))
}

fn timestamp_from_micros(
    micros: i64,
    column: &str,
) -> Result<chrono::DateTime<chrono::Utc>, ExecutionStateError> {
    chrono::DateTime::from_timestamp_micros(micros).ok_or_else(|| {
        ExecutionStateError::Corrupt(format!("{column} is outside the representable range"))
    })
}

fn completed_from_row(
    row: &sqlx::postgres::PgRow,
) -> Result<CompletedOperation, ExecutionStateError> {
    let stage_id = parse_stage_id(row)?;
    let verdict: Option<String> = row.try_get("stage_verdict")?;
    let disposition: Option<String> = row.try_get("completion_disposition")?;
    let outputs: Option<serde_json::Value> = row.try_get("output_digest_set")?;
    let outputs: Vec<OperationOutput> = match outputs {
        Some(value) => serde_json::from_value(value)
            .map_err(|error| ExecutionStateError::Corrupt(error.to_string()))?,
        None => Vec::new(),
    };
    let dispatched_us: i64 = row.try_get("dispatched_us")?;
    let dispatched_at = timestamp_from_micros(dispatched_us, "created_at")?;
    let completed_us: Option<i64> = row.try_get("completed_us")?;
    let completed_at = completed_us
        .map(|micros| timestamp_from_micros(micros, "completed_at"))
        .transpose()?;
    Ok(CompletedOperation {
        stage_id,
        verdict: verdict.ok_or_else(|| {
            ExecutionStateError::Corrupt("completed operation lacks a verdict".to_owned())
        })?,
        disposition: CompletionDisposition::parse(&disposition.ok_or_else(|| {
            ExecutionStateError::Corrupt("completed operation lacks a disposition".to_owned())
        })?)?,
        outputs,
        dispatched_at,
        completed_at: completed_at.ok_or_else(|| {
            ExecutionStateError::Corrupt("completed operation lacks completed_at".to_owned())
        })?,
    })
}
