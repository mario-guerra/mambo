//! Insert-only repositories over the SALSA-2-13 credential-audit schema
//! (`gh/0001_credential_audit.sql`): mint rows, revocation outcomes, the
//! one-row-per-mint audit projection, publication records, and operator
//! dispositions. The runtime role holds no UPDATE or DELETE grants on any
//! of these tables; immutability is enforced by the database, not by this
//! module's good manners.

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// The exact, ticket-mandated type prefix of a revocation-failure
/// exception (N10). The schema CHECK enforces the same prefix.
pub const REVOCATION_EXCEPTION_PREFIX: &str = "github-credential-revocation-failure: ";

/// Storage failures, carrying no token material ever.
#[derive(Debug)]
pub struct GhStoreError(pub String);

impl std::fmt::Display for GhStoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "credential store error: {}", self.0)
    }
}

impl std::error::Error for GhStoreError {}

impl From<sqlx::Error> for GhStoreError {
    fn from(error: sqlx::Error) -> Self {
        Self(error.to_string())
    }
}

/// One row of the `credential_audit` projection: a mint joined with its
/// outcome columns (both `None` exactly while the mint is unresolved).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialAuditRow {
    pub mint_id: Uuid,
    pub request_id: Uuid,
    pub installation_id: i64,
    pub repository: String,
    /// The recorded downscoped permission set, as JSON text.
    pub permissions: String,
    pub minted_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub revocation_exception: Option<String>,
}

/// One accountable operator disposition of a credential defect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialDispositionRow {
    pub mint_id: Uuid,
    pub resolved_by: String,
    pub note: String,
    pub created_at: DateTime<Utc>,
}

/// Where a publication landed (SALSA-3-08). Serialized as the exact
/// lowercase text the `publication_records.target` CHECK admits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationTarget {
    Github,
    Local,
}

impl PublicationTarget {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Local => "local",
        }
    }

    fn parse(text: &str) -> Result<Self, GhStoreError> {
        match text {
            "github" => Ok(Self::Github),
            "local" => Ok(Self::Local),
            other => Err(GhStoreError(format!("unknown publication target: {other}"))),
        }
    }
}

/// The durable idempotency record of one completed publication. The
/// PR-shaped fields are target-conditional: always present for `github`,
/// always absent for `local` (schema-enforced by
/// `publication_records_target_shape`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicationRecord {
    pub request_id: Uuid,
    pub result_tree_digest: String,
    pub branch: String,
    pub head_sha: String,
    pub target: PublicationTarget,
    pub pr_number: Option<i64>,
    pub pr_url: Option<String>,
    pub comment_id: Option<i64>,
    pub created_at: DateTime<Utc>,
}

/// Microsecond-epoch round trip keeps timestamp binding independent of
/// driver-level chrono support, matching the workspace's text-cast style.
fn bind_micros(at: DateTime<Utc>) -> i64 {
    at.timestamp_micros()
}

fn read_micros(micros: i64) -> Result<DateTime<Utc>, GhStoreError> {
    DateTime::from_timestamp_micros(micros)
        .ok_or_else(|| GhStoreError(format!("unrepresentable timestamp: {micros}µs")))
}

const AUDIT_COLUMNS: &str = "mint_id::text AS mint_id, request_id::text AS request_id, \
     installation_id, repository, permissions::text AS permissions, \
     (extract(epoch FROM minted_at) * 1000000)::bigint AS minted_at_us, \
     (extract(epoch FROM expires_at) * 1000000)::bigint AS expires_at_us, \
     (extract(epoch FROM revoked_at) * 1000000)::bigint AS revoked_at_us, \
     revocation_exception";

fn audit_row(row: &sqlx::postgres::PgRow) -> Result<CredentialAuditRow, GhStoreError> {
    let parse_uuid = |column: &str, text: String| {
        Uuid::parse_str(&text).map_err(|error| GhStoreError(format!("bad {column}: {error}")))
    };
    let revoked_at_us: Option<i64> = row.try_get("revoked_at_us")?;
    Ok(CredentialAuditRow {
        mint_id: parse_uuid("mint_id", row.try_get("mint_id")?)?,
        request_id: parse_uuid("request_id", row.try_get("request_id")?)?,
        installation_id: row.try_get("installation_id")?,
        repository: row.try_get("repository")?,
        permissions: row.try_get("permissions")?,
        minted_at: read_micros(row.try_get("minted_at_us")?)?,
        expires_at: read_micros(row.try_get("expires_at_us")?)?,
        revoked_at: revoked_at_us.map(read_micros).transpose()?,
        revocation_exception: row.try_get("revocation_exception")?,
    })
}

/// Insert-only access to the credential mint/outcome/disposition tables.
#[derive(Clone)]
pub struct CredentialLedger {
    pool: PgPool,
}

impl CredentialLedger {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Records one immutable mint row and returns its id. Called before
    /// the minted token is handed to any consumer.
    pub async fn insert_mint(
        &self,
        request_id: Uuid,
        installation_id: i64,
        repository: &str,
        permissions_json: &str,
        minted_at: DateTime<Utc>,
        expires_at: DateTime<Utc>,
    ) -> Result<Uuid, GhStoreError> {
        let mint_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO credential_mints \
             (mint_id, request_id, installation_id, repository, permissions, minted_at, expires_at) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5::jsonb, \
                     to_timestamp($6::bigint / 1000000.0), to_timestamp($7::bigint / 1000000.0))",
        )
        .bind(mint_id.to_string())
        .bind(request_id.to_string())
        .bind(installation_id)
        .bind(repository)
        .bind(permissions_json)
        .bind(bind_micros(minted_at))
        .bind(bind_micros(expires_at))
        .execute(&self.pool)
        .await?;
        Ok(mint_id)
    }

    /// Records a clean revocation outcome for a mint.
    pub async fn record_revoked(
        &self,
        mint_id: Uuid,
        revoked_at: DateTime<Utc>,
    ) -> Result<(), GhStoreError> {
        sqlx::query(
            "INSERT INTO credential_revocation_outcomes (mint_id, revoked_at) \
             VALUES ($1::uuid, to_timestamp($2::bigint / 1000000.0))",
        )
        .bind(mint_id.to_string())
        .bind(bind_micros(revoked_at))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Records a typed revocation-failure exception for a mint. The text
    /// must already carry the exact N10 prefix; anything else is refused
    /// here and again by the schema CHECK.
    pub async fn record_revocation_exception(
        &self,
        mint_id: Uuid,
        exception: &str,
    ) -> Result<(), GhStoreError> {
        if !exception.starts_with(REVOCATION_EXCEPTION_PREFIX) {
            return Err(GhStoreError(format!(
                "revocation exception must start with {REVOCATION_EXCEPTION_PREFIX:?}"
            )));
        }
        sqlx::query(
            "INSERT INTO credential_revocation_outcomes (mint_id, revocation_exception) \
             VALUES ($1::uuid, $2)",
        )
        .bind(mint_id.to_string())
        .bind(exception)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Every `credential_audit` row, oldest mint first.
    pub async fn audit_rows(&self) -> Result<Vec<CredentialAuditRow>, GhStoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {AUDIT_COLUMNS} FROM credential_audit ORDER BY minted_at, mint_id"
        ))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(audit_row).collect()
    }

    /// The audit row of one mint, if the mint exists.
    pub async fn audit_row(
        &self,
        mint_id: Uuid,
    ) -> Result<Option<CredentialAuditRow>, GhStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {AUDIT_COLUMNS} FROM credential_audit WHERE mint_id = $1::uuid"
        ))
        .bind(mint_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(audit_row).transpose()
    }

    /// Records the accountable operator disposition of one credential
    /// defect. At most one per mint (schema-enforced).
    pub async fn insert_disposition(
        &self,
        mint_id: Uuid,
        resolved_by: &str,
        note: &str,
    ) -> Result<(), GhStoreError> {
        sqlx::query(
            "INSERT INTO credential_dispositions (mint_id, resolved_by, note) \
             VALUES ($1::uuid, $2, $3)",
        )
        .bind(mint_id.to_string())
        .bind(resolved_by)
        .bind(note)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// All recorded dispositions.
    pub async fn dispositions(&self) -> Result<Vec<CredentialDispositionRow>, GhStoreError> {
        let rows = sqlx::query(
            "SELECT mint_id::text AS mint_id, resolved_by, note, \
             (extract(epoch FROM created_at) * 1000000)::bigint AS created_at_us \
             FROM credential_dispositions ORDER BY created_at, mint_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|row| {
                Ok(CredentialDispositionRow {
                    mint_id: Uuid::parse_str(row.try_get::<String, _>("mint_id")?.as_str())
                        .map_err(|error| GhStoreError(format!("bad mint_id: {error}")))?,
                    resolved_by: row.try_get("resolved_by")?,
                    note: row.try_get("note")?,
                    created_at: read_micros(row.try_get("created_at_us")?)?,
                })
            })
            .collect()
    }

    /// The disposition of one mint, if recorded.
    pub async fn disposition_for(
        &self,
        mint_id: Uuid,
    ) -> Result<Option<CredentialDispositionRow>, GhStoreError> {
        Ok(self
            .dispositions()
            .await?
            .into_iter()
            .find(|row| row.mint_id == mint_id))
    }
}

const PUBLICATION_COLUMNS: &str = "request_id::text AS request_id, result_tree_digest, branch, \
     head_sha, target, pr_number, pr_url, comment_id, \
     (extract(epoch FROM created_at) * 1000000)::bigint AS created_at_us";

fn publication_row(row: &sqlx::postgres::PgRow) -> Result<PublicationRecord, GhStoreError> {
    Ok(PublicationRecord {
        request_id: Uuid::parse_str(row.try_get::<String, _>("request_id")?.as_str())
            .map_err(|error| GhStoreError(format!("bad request_id: {error}")))?,
        result_tree_digest: row.try_get("result_tree_digest")?,
        branch: row.try_get("branch")?,
        head_sha: row.try_get::<String, _>("head_sha")?.trim().to_owned(),
        target: PublicationTarget::parse(row.try_get::<String, _>("target")?.as_str())?,
        pr_number: row.try_get("pr_number")?,
        pr_url: row.try_get("pr_url")?,
        comment_id: row.try_get("comment_id")?,
        created_at: read_micros(row.try_get("created_at_us")?)?,
    })
}

/// Insert-only access to the publication idempotency records.
#[derive(Clone)]
pub struct PublicationLedger {
    pool: PgPool,
}

impl PublicationLedger {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Records the durable facts of one completed publication. Inserted
    /// only after branch, draft PR, and evidence comment all exist.
    pub async fn insert(&self, record: &PublicationRecord) -> Result<(), GhStoreError> {
        sqlx::query(
            "INSERT INTO publication_records \
             (request_id, result_tree_digest, branch, head_sha, target, pr_number, pr_url, \
              comment_id) \
             VALUES ($1::uuid, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(record.request_id.to_string())
        .bind(&record.result_tree_digest)
        .bind(&record.branch)
        .bind(&record.head_sha)
        .bind(record.target.as_str())
        .bind(record.pr_number)
        .bind(&record.pr_url)
        .bind(record.comment_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The publication record of one request, if present.
    pub async fn get(&self, request_id: Uuid) -> Result<Option<PublicationRecord>, GhStoreError> {
        let row = sqlx::query(&format!(
            "SELECT {PUBLICATION_COLUMNS} FROM publication_records WHERE request_id = $1::uuid"
        ))
        .bind(request_id.to_string())
        .fetch_optional(&self.pool)
        .await?;
        row.as_ref().map(publication_row).transpose()
    }

    /// Every publication record, oldest first.
    pub async fn all(&self) -> Result<Vec<PublicationRecord>, GhStoreError> {
        let rows = sqlx::query(&format!(
            "SELECT {PUBLICATION_COLUMNS} FROM publication_records ORDER BY created_at, request_id"
        ))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(publication_row).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exception_prefix_is_the_exact_ticket_literal() {
        assert_eq!(
            REVOCATION_EXCEPTION_PREFIX,
            "github-credential-revocation-failure: "
        );
    }

    #[test]
    fn publication_target_text_round_trips_and_refuses_unknowns() {
        for target in [PublicationTarget::Github, PublicationTarget::Local] {
            assert_eq!(PublicationTarget::parse(target.as_str()).unwrap(), target);
        }
        assert!(PublicationTarget::parse("gitlab").is_err());
        assert!(PublicationTarget::parse("").is_err());
    }

    #[test]
    fn micros_round_trip() {
        let now = Utc::now();
        let round = read_micros(bind_micros(now)).unwrap();
        assert_eq!(round.timestamp_micros(), now.timestamp_micros());
    }
}
