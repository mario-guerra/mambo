//! Content-addressed, insert-only artifact persistence.

use std::{error::Error as StdError, fmt};

use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};

/// Provenance of stored artifact content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provenance {
    Factory,
    ImportedPostHoc,
    /// Content authored by a human operator and ingested verbatim
    /// (SALSA-2-14: escalation-disposition documents). Distinct from both
    /// factory-produced and post-hoc-imported content so consumers can
    /// fail closed when identical bytes exist under another provenance.
    OperatorAuthored,
}

impl Provenance {
    fn as_str(self) -> &'static str {
        match self {
            Self::Factory => "factory",
            Self::ImportedPostHoc => "imported-post-hoc",
            Self::OperatorAuthored => "operator-authored",
        }
    }

    fn parse(value: &str) -> Result<Self, sqlx::Error> {
        match value {
            "factory" => Ok(Self::Factory),
            "imported-post-hoc" => Ok(Self::ImportedPostHoc),
            "operator-authored" => Ok(Self::OperatorAuthored),
            _ => Err(sqlx::Error::Decode(Box::new(InvalidProvenance))),
        }
    }
}

#[derive(Debug)]
struct InvalidProvenance;

impl fmt::Display for InvalidProvenance {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid artifact provenance")
    }
}

impl StdError for InvalidProvenance {}

/// A verified artifact returned from the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub digest: String,
    pub content: Vec<u8>,
    pub media_type: String,
    pub provenance: Provenance,
}

/// Errors returned by [`ArtifactStore`].
#[derive(Debug)]
pub enum ArtifactStoreError {
    InvalidMediaType,
    DigestMismatch,
    Database(sqlx::Error),
}

impl fmt::Display for ArtifactStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidMediaType => formatter.write_str("invalid media type"),
            Self::DigestMismatch => {
                formatter.write_str("stored artifact digest does not match content")
            }
            Self::Database(error) => error.fmt(formatter),
        }
    }
}

impl StdError for ArtifactStoreError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            Self::InvalidMediaType | Self::DigestMismatch => None,
        }
    }
}

impl From<sqlx::Error> for ArtifactStoreError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

/// Access to artifacts through the runtime writer connection pool.
#[derive(Clone)]
pub struct ArtifactStore {
    pool: PgPool,
}

impl ArtifactStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Stores bytes by their derived SHA-256 digest and verifies the persisted row.
    pub async fn put(
        &self,
        content: &[u8],
        media_type: &str,
        provenance: Provenance,
    ) -> Result<String, ArtifactStoreError> {
        if !valid_media_type(media_type) {
            return Err(ArtifactStoreError::InvalidMediaType);
        }
        let digest = digest(content);
        let size_bytes =
            i64::try_from(content.len()).map_err(|_| ArtifactStoreError::DigestMismatch)?;
        sqlx::query(
            "INSERT INTO artifacts (digest, content, size_bytes, media_type, provenance) \
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT (digest) DO NOTHING",
        )
        .bind(&digest)
        .bind(content)
        .bind(size_bytes)
        .bind(media_type)
        .bind(provenance.as_str())
        .execute(&self.pool)
        .await?;

        let artifact = self
            .get(&digest)
            .await?
            .ok_or(ArtifactStoreError::DigestMismatch)?;
        if artifact.content != content {
            return Err(ArtifactStoreError::DigestMismatch);
        }
        Ok(digest)
    }

    /// Retrieves an artifact after validating its stored metadata and bytes.
    pub async fn get(&self, digest: &str) -> Result<Option<Artifact>, ArtifactStoreError> {
        let row = sqlx::query(
            "SELECT digest, content, media_type, provenance FROM artifacts WHERE digest = $1",
        )
        .bind(digest)
        .fetch_optional(&self.pool)
        .await?;
        row.map(artifact_from_row).transpose()
    }

    /// Returns whether a digest has a stored artifact.
    pub async fn exists(&self, digest: &str) -> Result<bool, ArtifactStoreError> {
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM artifacts WHERE digest = $1)",
        )
        .bind(digest)
        .fetch_one(&self.pool)
        .await?;
        Ok(exists)
    }
}

fn artifact_from_row(row: sqlx::postgres::PgRow) -> Result<Artifact, ArtifactStoreError> {
    let stored_digest: String = row.try_get("digest")?;
    let content: Vec<u8> = row.try_get("content")?;
    let media_type: String = row.try_get("media_type")?;
    let provenance: String = row.try_get("provenance")?;
    if !valid_media_type(&media_type) {
        return Err(ArtifactStoreError::InvalidMediaType);
    }
    if digest(&content) != stored_digest {
        return Err(ArtifactStoreError::DigestMismatch);
    }
    Ok(Artifact {
        digest: stored_digest,
        content,
        media_type,
        provenance: Provenance::parse(&provenance)?,
    })
}

/// Derives the canonical artifact digest.
#[must_use]
pub fn digest(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("sha256:{}", hex::encode(hasher.finalize()))
}

fn valid_media_type(media_type: &str) -> bool {
    let Some((type_part, subtype)) = media_type.split_once('/') else {
        return false;
    };
    !type_part.is_empty()
        && !subtype.is_empty()
        && !subtype.contains('/')
        && media_type.bytes().all(|byte| (b'!'..=b'~').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::{Provenance, digest, valid_media_type};

    #[test]
    fn provenance_round_trips_every_variant_and_rejects_unknown_labels() {
        for provenance in [
            Provenance::Factory,
            Provenance::ImportedPostHoc,
            Provenance::OperatorAuthored,
        ] {
            assert_eq!(
                Provenance::parse(provenance.as_str()).expect("round-trip"),
                provenance
            );
        }
        assert_eq!(Provenance::OperatorAuthored.as_str(), "operator-authored");
        for unknown in ["", "operator", "Operator-Authored", "human"] {
            assert!(Provenance::parse(unknown).is_err(), "{unknown:?}");
        }
    }

    #[test]
    fn digest_uses_canonical_sha256_prefix_and_lowercase_hex() {
        assert_eq!(
            digest(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn media_type_validation_rejects_unsafe_values() {
        for media_type in [
            "",
            "text",
            "/plain",
            "text/",
            "text/plain/extra",
            "text /plain",
            "text/plain\n",
        ] {
            assert!(
                !valid_media_type(media_type),
                "{media_type:?} should be invalid"
            );
        }
        assert!(valid_media_type("application/vnd.salsa+json"));
    }
}
