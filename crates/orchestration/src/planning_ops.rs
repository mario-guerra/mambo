//! B1 (hill-climbing plan): idempotent planning-stage completions.
//!
//! A planning stage's identity is deterministic — `(request_id,
//! stage_name, sequence)` — while its execution is a paid probabilistic
//! model call. When a durable journal is lost (operator purge + crash-
//! window re-submission under the same derived request id), the replay
//! re-dispatches stages the factory already paid for. This module records
//! every COMPLETED probabilistic stage response and recalls it on replay,
//! so a re-dispatched invocation reuses the recorded completion instead
//! of re-buying it.
//!
//! Three invariants:
//! 1. **Fail-open**: recall and record errors degrade to plain
//!    re-execution — this is an economics optimization, never a gate.
//! 2. **Input-guarded**: a recall returns only when the replay's input
//!    digest set equals the recorded one; divergent inputs re-execute.
//! 3. **Completions only**: failures are never recorded — a retry must
//!    retry.

use sqlx::Row;

use crate::workflow::{StageExecutionRequest, StageExecutionResponse};

/// The deterministic input identity of a stage dispatch: the artifact
/// name → digest map the machine hands the stage, canonicalized by
/// `BTreeMap`'s key order.
#[must_use]
pub fn stage_input_digests(request: &StageExecutionRequest) -> serde_json::Value {
    serde_json::to_value(&request.artifacts).unwrap_or(serde_json::Value::Null)
}

/// Store of recorded planning-stage completions (`planning_operations`).
#[derive(Clone)]
pub struct PlanningOperationStore {
    pool: sqlx::PgPool,
}

impl PlanningOperationStore {
    #[must_use]
    pub fn new(pool: sqlx::PgPool) -> Self {
        Self { pool }
    }

    /// The recorded completion for this exact stage dispatch, when one
    /// exists AND its recorded input digest set matches the replay's.
    pub async fn recall(
        &self,
        request: &StageExecutionRequest,
    ) -> Result<Option<StageExecutionResponse>, String> {
        let row = sqlx::query(
            "SELECT input_digests, response FROM planning_operations \
             WHERE request_id = $1 AND stage_name = $2 AND sequence = $3",
        )
        .bind(request.invocation.request.request.id.to_string())
        .bind(request.name.as_str())
        .bind(i64::from(request.sequence))
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| format!("planning-operation recall failed: {error}"))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let recorded_inputs: serde_json::Value = row
            .try_get("input_digests")
            .map_err(|error| format!("planning-operation inputs unreadable: {error}"))?;
        if recorded_inputs != stage_input_digests(request) {
            // Divergent inputs: never reuse a completion for a different
            // stage input set.
            return Ok(None);
        }
        let response: serde_json::Value = row
            .try_get("response")
            .map_err(|error| format!("planning-operation response unreadable: {error}"))?;
        serde_json::from_value(response)
            .map(Some)
            .map_err(|error| format!("recorded planning-stage response undecodable: {error}"))
    }

    /// Records a COMPLETED stage response. First write wins (ON CONFLICT
    /// DO NOTHING); failures are the caller's to withhold.
    pub async fn record(
        &self,
        request: &StageExecutionRequest,
        response: &StageExecutionResponse,
    ) -> Result<(), String> {
        let encoded = serde_json::to_value(response)
            .map_err(|error| format!("planning-stage response unserializable: {error}"))?;
        sqlx::query(
            "INSERT INTO planning_operations \
             (request_id, stage_name, sequence, input_digests, response) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (request_id, stage_name, sequence) DO NOTHING",
        )
        .bind(request.invocation.request.request.id.to_string())
        .bind(request.name.as_str())
        .bind(i64::from(request.sequence))
        .bind(stage_input_digests(request))
        .bind(encoded)
        .execute(&self.pool)
        .await
        .map_err(|error| format!("planning-operation record failed: {error}"))?;
        Ok(())
    }
}
