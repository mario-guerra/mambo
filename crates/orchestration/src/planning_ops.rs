//! B1 (hill-climbing plan): idempotent planning-side stage completions.
//!
//! A planning-side stage's identity is deterministic — `(request_id,
//! stage_name, sequence)` — while its execution is a paid probabilistic
//! model call. When a durable journal is lost (operator purge + crash-
//! window re-submission under the same derived request id), the replay
//! re-dispatches stages the factory already paid for. This module records
//! every COMPLETED probabilistic stage response and recalls it on replay,
//! so a re-dispatched invocation reuses the recorded completion instead
//! of re-buying it. All three gateway-calling stage families share the
//! one `planning_operations` table: member planning stages, program (PRD)
//! stages, and decomposition stages. The execution plane has its own,
//! older equivalent (`execution_operations`, SALSA-2-11).
//!
//! Three invariants:
//! 1. **Fail-open**: recall and record errors degrade to plain
//!    re-execution — this is an economics optimization, never a gate.
//! 2. **Input-guarded**: a recall returns only when the replay's input
//!    identity equals the recorded one; divergent inputs re-execute.
//! 3. **Completions only**: failures are never recorded — a retry must
//!    retry.

use std::collections::BTreeMap;

use sqlx::Row;
use uuid::Uuid;

use crate::workflow::{StageExecutionRequest, StageExecutionResponse};

/// The durable identity of one recorded stage dispatch. Member planning
/// rows keep the bare frozen stage name (pre-existing rows must stay
/// recallable); the program and decomposition planes prefix theirs,
/// because both run under the SAME program request id and share
/// stage-name literals (`critique`, `revise`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionKey {
    pub request_id: String,
    pub stage_name: String,
    pub sequence: u32,
}

/// Key of a member planning stage dispatch (bare frozen stage name).
#[must_use]
pub fn planning_completion_key(request_id: Uuid, stage_name: &str, sequence: u32) -> CompletionKey {
    CompletionKey {
        request_id: request_id.to_string(),
        stage_name: stage_name.to_owned(),
        sequence,
    }
}

/// Key of a program (PRD) stage dispatch, namespaced under the program id.
#[must_use]
pub fn program_completion_key(program_id: Uuid, stage_name: &str, sequence: u32) -> CompletionKey {
    CompletionKey {
        request_id: program_id.to_string(),
        stage_name: format!("program:{stage_name}"),
        sequence,
    }
}

/// Key of a decomposition stage dispatch, namespaced under the program id.
#[must_use]
pub fn decomposition_completion_key(
    program_id: Uuid,
    stage_name: &str,
    sequence: u32,
) -> CompletionKey {
    CompletionKey {
        request_id: program_id.to_string(),
        stage_name: format!("decomposition:{stage_name}"),
        sequence,
    }
}

/// The deterministic input identity of a stage dispatch: the artifact
/// name → digest map the machine hands the stage, canonicalized by
/// `BTreeMap`'s key order.
#[must_use]
pub fn stage_input_digests(request: &StageExecutionRequest) -> serde_json::Value {
    serde_json::to_value(&request.artifacts).unwrap_or(serde_json::Value::Null)
}

/// The deterministic input identity of a program (PRD) stage dispatch.
/// The Gate P rejection note rides in the request body — the rework run
/// restarts the machine's sequence counter under the same program id, so
/// the note joins the identity: a rework dispatch must never reuse the
/// first run's completion.
#[must_use]
pub fn program_stage_inputs(
    artifacts: &BTreeMap<String, String>,
    rejection_note: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "artifacts": artifacts,
        "rejection_note": rejection_note,
    })
}

/// The deterministic input identity of a decomposition stage dispatch:
/// the artifact map plus the two request-body inputs the prompts consume
/// outside it — the ratified PRD digest and the Gate D rejection note
/// (threaded verbatim into the tickets instruction, MAMBO-3-47, with the
/// machine's sequence counter restarted under the same program id).
#[must_use]
pub fn decomposition_stage_inputs(
    artifacts: &BTreeMap<String, String>,
    prd_ref: &str,
    rejection_note: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "artifacts": artifacts,
        "prd_ref": prd_ref,
        "rejection_note": rejection_note,
    })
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

    /// The recorded completion for this exact member planning stage
    /// dispatch, when one exists AND its recorded input digest set
    /// matches the replay's.
    pub async fn recall(
        &self,
        request: &StageExecutionRequest,
    ) -> Result<Option<StageExecutionResponse>, String> {
        self.recall_completion(
            &planning_completion_key(
                request.invocation.request.request.id,
                request.name.as_str(),
                request.sequence,
            ),
            &stage_input_digests(request),
        )
        .await
    }

    /// Records a COMPLETED member planning stage response. First write
    /// wins (ON CONFLICT DO NOTHING); failures are the caller's to
    /// withhold.
    pub async fn record(
        &self,
        request: &StageExecutionRequest,
        response: &StageExecutionResponse,
    ) -> Result<(), String> {
        self.record_completion(
            &planning_completion_key(
                request.invocation.request.request.id,
                request.name.as_str(),
                request.sequence,
            ),
            &stage_input_digests(request),
            response,
        )
        .await
    }

    /// The recorded completion for this dispatch identity, when one
    /// exists AND its recorded input identity matches the replay's.
    pub async fn recall_completion<T: serde::de::DeserializeOwned>(
        &self,
        key: &CompletionKey,
        inputs: &serde_json::Value,
    ) -> Result<Option<T>, String> {
        let row = sqlx::query(
            "SELECT input_digests, response FROM planning_operations \
             WHERE request_id = $1 AND stage_name = $2 AND sequence = $3",
        )
        .bind(&key.request_id)
        .bind(&key.stage_name)
        .bind(i64::from(key.sequence))
        .fetch_optional(&self.pool)
        .await
        .map_err(|error| format!("planning-operation recall failed: {error}"))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let recorded_inputs: serde_json::Value = row
            .try_get("input_digests")
            .map_err(|error| format!("planning-operation inputs unreadable: {error}"))?;
        if recorded_inputs != *inputs {
            // Divergent inputs: never reuse a completion for a different
            // stage input set.
            return Ok(None);
        }
        let response: serde_json::Value = row
            .try_get("response")
            .map_err(|error| format!("planning-operation response unreadable: {error}"))?;
        serde_json::from_value(response)
            .map(Some)
            .map_err(|error| format!("recorded stage response undecodable: {error}"))
    }

    /// Records a COMPLETED stage response under its dispatch identity.
    /// First write wins (ON CONFLICT DO NOTHING); failures are the
    /// caller's to withhold.
    pub async fn record_completion<T: serde::Serialize>(
        &self,
        key: &CompletionKey,
        inputs: &serde_json::Value,
        response: &T,
    ) -> Result<(), String> {
        let encoded = serde_json::to_value(response)
            .map_err(|error| format!("stage response unserializable: {error}"))?;
        sqlx::query(
            "INSERT INTO planning_operations \
             (request_id, stage_name, sequence, input_digests, response) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (request_id, stage_name, sequence) DO NOTHING",
        )
        .bind(&key.request_id)
        .bind(&key.stage_name)
        .bind(i64::from(key.sequence))
        .bind(inputs)
        .bind(encoded)
        .execute(&self.pool)
        .await
        .map_err(|error| format!("planning-operation record failed: {error}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifacts(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, digest)| ((*name).to_owned(), (*digest).to_owned()))
            .collect()
    }

    /// The program (PRD) run and the decomposition run share one program
    /// request id and two stage-name literals; their recorded rows must
    /// never answer each other's recalls, nor a member planning row's.
    #[test]
    fn plane_keys_are_disjoint_under_one_request_id() {
        let id = Uuid::from_u128(7);
        let planning = planning_completion_key(id, "critique", 3);
        let program = program_completion_key(id, "critique", 3);
        let decomposition = decomposition_completion_key(id, "critique", 3);
        assert_eq!(planning.stage_name, "critique");
        assert_eq!(program.stage_name, "program:critique");
        assert_eq!(decomposition.stage_name, "decomposition:critique");
        assert_ne!(planning, program);
        assert_ne!(program, decomposition);
        assert_ne!(planning, decomposition);
    }

    /// The Gate P rework run restarts the program machine's sequence
    /// counter under the same program id, so the rejection note must
    /// diverge the input identity even when the artifact map repeats.
    #[test]
    fn program_rejection_note_diverges_the_input_identity() {
        let same = artifacts(&[("epic-brief.v1", "sha256:aa")]);
        let first = program_stage_inputs(&same, None);
        let rework = program_stage_inputs(&same, Some("reject: tighten scope"));
        assert_ne!(first, rework);
        assert_eq!(first, program_stage_inputs(&same, None));
    }

    /// The Gate D rework run threads the rejection note into the tickets
    /// prompt only (never the artifact map), and a re-ratified PRD changes
    /// only `prd_ref` — both must diverge the identity; identical inputs
    /// must reuse.
    #[test]
    fn decomposition_identity_covers_prd_ref_and_rejection_note() {
        let same = artifacts(&[("plan.v1", "sha256:bb")]);
        let first = decomposition_stage_inputs(&same, "sha256:prd1", None);
        assert_eq!(
            first,
            decomposition_stage_inputs(&same, "sha256:prd1", None)
        );
        assert_ne!(
            first,
            decomposition_stage_inputs(&same, "sha256:prd2", None)
        );
        assert_ne!(
            first,
            decomposition_stage_inputs(&same, "sha256:prd1", Some("reject: split TKT003"))
        );
        assert_ne!(
            first,
            decomposition_stage_inputs(
                &artifacts(&[("plan.v1", "sha256:cc")]),
                "sha256:prd1",
                None
            )
        );
    }
}
