//! The blessed consume-through-CAS path (SALSA-2-08, defect 8).
//!
//! [`consume_verified`] is THE consumption path: every future consumer
//! (execute-lane orchestration, SALSA-2-11/2-12) obtains approved artifact
//! bytes exclusively through it. It welds the three-way digest binding into
//! one call: (1) a verifying CAS read of the asserted digest — the bytes
//! are re-hashed on read, so absence and corruption both fail closed before
//! any state transition; (2) the digest-asserting approval CAS
//! (`approvals::Approvals::consume`), whose predicate includes
//! `approved_digest`, so the approval can only be consumed against the
//! exact digest it binds; (3) the event-scoped consumption narration
//! (`evidence::EvidenceStore::append_consumption`, E2-18 append-or-return
//! keyed by `approval_id`). A narration failure after a committed CAS
//! transition surfaces as an error while the approval stays consumed;
//! retrying the same durable step replays the CAS (same consumer key, same
//! digest) and completes the narration without acting twice.

use approvals::{Approvals, ApprovalsError, ConsumeOutcome, ConsumeResult};
use artifact_store::{Artifact, ArtifactStore, ArtifactStoreError};
use contracts::EvidenceConsumptionV2;
use evidence::{ConsumptionNarration, EvidenceError, EvidenceStore};

/// A consumption-path failure. Every variant fails closed: no artifact
/// bytes are released unless the verifying read, the digest-asserting CAS,
/// and the narration all succeeded.
#[derive(Debug)]
pub enum ConsumptionError {
    /// The asserted digest is not present in the CAS (or its stored bytes
    /// no longer hash to it — the verifying read reports corruption as an
    /// `Artifact` error). Nothing was consumed.
    ArtifactMissing { digest: String },
    /// The verifying CAS read failed (including digest-mismatch corruption).
    Artifact(ArtifactStoreError),
    /// The approval CAS refused the transition (digest mismatch, revoked,
    /// lost race, unknown approval, invalid input).
    Approval(ApprovalsError),
    /// The approval is consumed but its narration could not be written or
    /// returned. The approvals row remains authoritative; replaying the
    /// same durable step completes the narration.
    Narration(EvidenceError),
}

impl std::fmt::Display for ConsumptionError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ArtifactMissing { digest } => write!(
                formatter,
                "asserted digest {digest} is not in the artifact store; nothing was consumed"
            ),
            Self::Artifact(error) => write!(formatter, "verifying artifact read failed: {error}"),
            Self::Approval(error) => write!(formatter, "approval consumption failed: {error}"),
            Self::Narration(error) => write!(
                formatter,
                "consumption narration failed (the approval remains consumed; replay the \
                 same durable step to complete the narration): {error}"
            ),
        }
    }
}

impl std::error::Error for ConsumptionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::ArtifactMissing { .. } => None,
            Self::Artifact(error) => Some(error),
            Self::Approval(error) => Some(error),
            Self::Narration(error) => Some(error),
        }
    }
}

/// A successfully consumed, digest-verified artifact.
#[derive(Debug)]
pub struct ConsumedArtifact {
    /// The approval row as committed by the CAS.
    pub approval: approvals::ApprovalRow,
    /// Whether this call performed the transition or replayed it.
    pub outcome: ConsumeOutcome,
    /// The verified artifact bytes for the exact approved digest.
    pub artifact: Artifact,
    /// The single semantic narration for this consumption.
    pub narration: ConsumptionNarration,
}

/// Consumes `approval_id` against `asserted_digest` and returns the
/// digest-verified artifact bytes. This is the sole blessed consumption
/// path (ticket N5): callers never call `Approvals::consume` or read the
/// CAS directly for consumption.
///
/// Order of operations (fail closed at each step):
/// 1. Verifying CAS read of `asserted_digest`. Absence or corruption fails
///    before any state transition — a wrong digest can never consume.
/// 2. Digest-asserting approval CAS. `DigestMismatch`, revocation, and
///    lost races surface unchanged; a replay of a committed consumption
///    with the same `consumer_key` and digest succeeds idempotently.
/// 3. Consumption narration, append-or-return keyed by `approval_id` —
///    run for both fresh consumptions and replays, so a crash between CAS
///    and narration is healed by replaying the same durable step.
pub async fn consume_verified(
    approvals: &Approvals,
    artifacts: &ArtifactStore,
    evidence: &EvidenceStore,
    approval_id: &str,
    consumer_key: &str,
    asserted_digest: &str,
) -> Result<ConsumedArtifact, ConsumptionError> {
    // (1) Verifying read: `ArtifactStore::get` re-hashes the stored bytes,
    // so corruption surfaces as an error and absence as `None`.
    let artifact = artifacts
        .get(asserted_digest)
        .await
        .map_err(ConsumptionError::Artifact)?
        .ok_or_else(|| ConsumptionError::ArtifactMissing {
            digest: asserted_digest.to_owned(),
        })?;

    // (2) Digest-asserting CAS: the predicate includes the approved digest.
    let ConsumeResult { approval, outcome } = approvals
        .consume(approval_id, consumer_key, asserted_digest)
        .await
        .map_err(ConsumptionError::Approval)?;

    // (3) Narration for both outcomes: append-or-return keyed by
    // approval_id heals the crashed-between-steps case on replay.
    let entry = EvidenceConsumptionV2 {
        approval_id: approval.approval_id.parse().map_err(|_| {
            ConsumptionError::Approval(ApprovalsError::Corrupt(format!(
                "stored approval_id is not a UUID: {}",
                approval.approval_id
            )))
        })?,
        gate: approval.gate.clone(),
        approved_digest: approval.approved_digest.clone(),
        consumer_key: consumer_key.to_owned(),
        consumed_at: chrono::Utc::now(),
    };
    let narration = evidence
        .append_consumption(&approval.request_id, &entry)
        .await
        .map_err(ConsumptionError::Narration)?;

    Ok(ConsumedArtifact {
        approval,
        outcome,
        artifact,
        narration,
    })
}
