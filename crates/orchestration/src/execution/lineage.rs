//! Result-tree mutation lineage (FR10 / E-SALSA-2-11-01).
//!
//! The composed `code → review → fix → test` workflow finalizes the result
//! tree exactly once (at the passing test stage), so no stage in this
//! ticket mutates a finalized tree. This module is the blessed helper for
//! any later execution stage that does: it persists the CAS JSON lineage
//! document `{"predecessor_digest","successor_digest","reason"}` whose
//! digest must be attached to the mutating stage's `artifacts[]`. A changed
//! final digest without such a document is invalid — the consistency
//! execution leg (`consistency::execution`) flags it.

use serde::{Deserialize, Serialize};

use super::is_sha256_digest;
use crate::execution::engine::BlobPort;

/// Media type for persisted lineage documents.
pub const LINEAGE_MEDIA_TYPE: &str = "application/json";

/// The CAS JSON lineage document, exactly the ratified three-field shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineageDocument {
    /// The finalized result-tree digest being superseded.
    pub predecessor_digest: String,
    /// The new result-tree digest that replaces it.
    pub successor_digest: String,
    /// Why the finalized tree changed. Must be non-empty.
    pub reason: String,
}

/// Lineage construction/parse failures. Fail closed: a malformed document
/// never becomes a lineage artifact.
#[derive(Debug, PartialEq, Eq)]
pub enum LineageError {
    /// A digest field is not `sha256:` + 64 lowercase hex.
    Digest { field: &'static str, value: String },
    /// The reason is empty, or predecessor equals successor.
    Semantics(String),
    /// The bytes are not a valid lineage document.
    Parse(String),
    /// CAS persistence failed.
    Store(String),
}

impl std::fmt::Display for LineageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Digest { field, value } => {
                write!(formatter, "lineage {field} is not a CAS digest: {value:?}")
            }
            Self::Semantics(detail) => write!(formatter, "lineage is not meaningful: {detail}"),
            Self::Parse(detail) => write!(formatter, "lineage document is malformed: {detail}"),
            Self::Store(detail) => write!(formatter, "lineage persistence failed: {detail}"),
        }
    }
}

impl std::error::Error for LineageError {}

impl LineageDocument {
    /// Validates the three-field invariants (digest shapes, non-empty
    /// reason, an actual change).
    pub fn validate(&self) -> Result<(), LineageError> {
        if !is_sha256_digest(&self.predecessor_digest) {
            return Err(LineageError::Digest {
                field: "predecessor_digest",
                value: self.predecessor_digest.clone(),
            });
        }
        if !is_sha256_digest(&self.successor_digest) {
            return Err(LineageError::Digest {
                field: "successor_digest",
                value: self.successor_digest.clone(),
            });
        }
        if self.predecessor_digest == self.successor_digest {
            return Err(LineageError::Semantics(
                "predecessor and successor digests are identical — nothing mutated".to_owned(),
            ));
        }
        if self.reason.trim().is_empty() {
            return Err(LineageError::Semantics(
                "reason must be non-empty".to_owned(),
            ));
        }
        Ok(())
    }

    /// Parses and validates lineage bytes (the consistency read path).
    pub fn parse(bytes: &[u8]) -> Result<Self, LineageError> {
        let document: Self = serde_json::from_slice(bytes)
            .map_err(|error| LineageError::Parse(error.to_string()))?;
        document.validate()?;
        Ok(document)
    }
}

/// Persists a validated lineage document to the CAS and returns its digest,
/// which the caller must attach to the mutating stage's `artifacts[]`.
pub async fn persist_lineage<B: BlobPort>(
    blobs: &B,
    predecessor_digest: &str,
    successor_digest: &str,
    reason: &str,
) -> Result<String, LineageError> {
    let document = LineageDocument {
        predecessor_digest: predecessor_digest.to_owned(),
        successor_digest: successor_digest.to_owned(),
        reason: reason.to_owned(),
    };
    document.validate()?;
    let bytes =
        serde_json::to_vec(&document).map_err(|error| LineageError::Parse(error.to_string()))?;
    blobs
        .put(&bytes, LINEAGE_MEDIA_TYPE)
        .await
        .map_err(LineageError::Store)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(byte: u8) -> String {
        format!("sha256:{}", format!("{byte:02x}").repeat(32))
    }

    #[test]
    fn valid_document_round_trips() {
        let document = LineageDocument {
            predecessor_digest: digest(0x01),
            successor_digest: digest(0x02),
            reason: "post-finalization migration fix".to_owned(),
        };
        let bytes = serde_json::to_vec(&document).unwrap();
        assert_eq!(LineageDocument::parse(&bytes).unwrap(), document);
    }

    #[test]
    fn malformed_digests_empty_reason_and_identity_fail_closed() {
        let base = LineageDocument {
            predecessor_digest: digest(0x01),
            successor_digest: digest(0x02),
            reason: "r".to_owned(),
        };
        let mut bad = base.clone();
        bad.predecessor_digest = "sha256:short".to_owned();
        assert!(matches!(
            bad.validate(),
            Err(LineageError::Digest {
                field: "predecessor_digest",
                ..
            })
        ));
        let mut bad = base.clone();
        bad.successor_digest.clear();
        assert!(matches!(
            bad.validate(),
            Err(LineageError::Digest {
                field: "successor_digest",
                ..
            })
        ));
        let mut bad = base.clone();
        bad.successor_digest = bad.predecessor_digest.clone();
        assert!(matches!(bad.validate(), Err(LineageError::Semantics(_))));
        let mut bad = base;
        bad.reason = "  ".to_owned();
        assert!(matches!(bad.validate(), Err(LineageError::Semantics(_))));
    }

    #[test]
    fn unknown_fields_are_rejected() {
        let bytes = format!(
            r#"{{"predecessor_digest":"{}","successor_digest":"{}","reason":"r","extra":1}}"#,
            digest(0x01),
            digest(0x02)
        );
        assert!(matches!(
            LineageDocument::parse(bytes.as_bytes()),
            Err(LineageError::Parse(_))
        ));
    }
}
