//! Insert-only, hash-chained evidence persistence.

pub mod telemetry;

use std::{error::Error as StdError, fmt};

use contracts::{
    Accounting, EVIDENCE_SCHEMA_VERSION, EvidenceEnvelope, ExceptionKind, OutcomeStatus, StageKind,
    StageVerdict, VerdictKind,
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Row, Transaction, types::Json};

/// A stored evidence record, including its chain metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceRecord {
    pub seq: i64,
    pub request_id: String,
    pub prev_record_hash: String,
    pub record_hash: String,
    pub envelope: Vec<u8>,
}

/// The current factory-wide chain cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainHead {
    pub last_seq: i64,
    pub last_hash: String,
}

/// The outcome of a full evidence-chain verification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainVerification {
    Clean {
        records_checked: i64,
        chain_head: ChainHead,
    },
    Broken(ChainBreak),
}

/// The first inconsistency found while verifying the evidence chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainBreak {
    pub seq: i64,
    pub reason: ChainBreakReason,
}

/// A stable machine-readable classification for a chain inconsistency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainBreakReason {
    SequenceGap,
    PreviousHashMismatch,
    RecordHashMismatch,
    ChainHeadMismatch,
}

impl ChainBreakReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SequenceGap => "sequence_gap",
            Self::PreviousHashMismatch => "previous_hash_mismatch",
            Self::RecordHashMismatch => "record_hash_mismatch",
            Self::ChainHeadMismatch => "chain_head_mismatch",
        }
    }
}

/// An evidence-store failure.
#[derive(Debug)]
pub enum EvidenceError {
    InvalidEnvelope(String),
    Runtime(String),
    Database(sqlx::Error),
}

impl fmt::Display for EvidenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEnvelope(message) => {
                write!(formatter, "invalid evidence envelope: {message}")
            }
            Self::Runtime(message) => write!(formatter, "evidence runtime error: {message}"),
            Self::Database(error) => write!(formatter, "evidence database error: {error}"),
        }
    }
}

impl StdError for EvidenceError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::InvalidEnvelope(_) | Self::Runtime(_) => None,
            Self::Database(error) => Some(error),
        }
    }
}

impl From<sqlx::Error> for EvidenceError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

/// Access to the evidence store through the runtime writer connection pool.
#[derive(Clone)]
pub struct EvidenceStore {
    pool: PgPool,
}

impl EvidenceStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Validates and appends the exact bytes supplied by the caller.
    pub async fn append(&self, envelope_bytes: &[u8]) -> Result<(i64, String), EvidenceError> {
        let envelope = validate_envelope(envelope_bytes)?;
        let mut transaction = self.pool.begin().await?;
        let result = append_in_transaction(
            &mut transaction,
            &envelope.request_id.to_string(),
            envelope_bytes,
        )
        .await?;
        transaction.commit().await?;
        Ok(result)
    }

    /// Idempotently appends one terminal envelope for a serialized request workflow.
    ///
    /// A replay after the database commit returns the existing row when its exact
    /// envelope bytes match. A different terminal envelope for the same request is
    /// rejected. The caller must serialize writers for one request (Restate's
    /// request-keyed workflow provides that guarantee).
    pub async fn append_idempotent(
        &self,
        envelope_bytes: &[u8],
    ) -> Result<(i64, String), EvidenceError> {
        let envelope = validate_envelope(envelope_bytes)?;
        let request_id = envelope.request_id.to_string();
        let mut transaction = self.pool.begin().await?;
        if let Some(row) = sqlx::query(
            "SELECT seq, record_hash, envelope FROM evidence_records \
             WHERE request_id = $1::uuid ORDER BY seq LIMIT 1",
        )
        .bind(&request_id)
        .fetch_optional(&mut *transaction)
        .await?
        {
            let existing: Vec<u8> = row.try_get("envelope")?;
            if existing != envelope_bytes {
                return Err(EvidenceError::InvalidEnvelope(
                    "request already has a different terminal envelope".to_owned(),
                ));
            }
            let result = (row.try_get("seq")?, row.try_get("record_hash")?);
            transaction.commit().await?;
            return Ok(result);
        }
        let result = append_in_transaction(&mut transaction, &request_id, envelope_bytes).await?;
        transaction.commit().await?;
        Ok(result)
    }

    /// Retrieves a request's records in a repeatable, read-only transaction.
    pub async fn get_by_request_id(
        &self,
        request_id: &str,
    ) -> Result<Vec<EvidenceRecord>, EvidenceError> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *transaction)
            .await?;
        let rows = sqlx::query(
            "SELECT seq, request_id::text, prev_record_hash, record_hash, envelope \
             FROM evidence_records WHERE request_id = $1::uuid ORDER BY seq",
        )
        .bind(request_id)
        .fetch_all(&mut *transaction)
        .await?;
        let records = rows.into_iter().map(record_from_row).collect();
        transaction.commit().await?;
        records
    }

    pub async fn get_by_seq(&self, seq: i64) -> Result<Option<EvidenceRecord>, EvidenceError> {
        let row = sqlx::query(
            "SELECT seq, request_id::text, prev_record_hash, record_hash, envelope \
             FROM evidence_records WHERE seq = $1",
        )
        .bind(seq)
        .fetch_optional(&self.pool)
        .await?;

        row.map(record_from_row).transpose()
    }

    pub async fn head(&self) -> Result<ChainHead, EvidenceError> {
        let row = sqlx::query("SELECT last_seq, last_hash FROM chain_head WHERE singleton = TRUE")
            .fetch_one(&self.pool)
            .await?;
        Ok(ChainHead {
            last_seq: row.try_get("last_seq")?,
            last_hash: row.try_get("last_hash")?,
        })
    }
}

/// Verifies every record and the cursor in a repeatable, read-only transaction.
pub async fn verify_chain(pool: &PgPool) -> Result<ChainVerification, EvidenceError> {
    let mut transaction = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *transaction)
        .await?;

    let mut expected_seq = 1_i64;
    let mut expected_previous_hash = "0".repeat(64);
    let mut records_checked = 0_i64;

    loop {
        let row = sqlx::query(
            "SELECT seq, request_id::text, prev_record_hash, record_hash, envelope \
             FROM evidence_records WHERE seq >= $1 ORDER BY seq LIMIT 1",
        )
        .bind(expected_seq)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(row) = row else {
            break;
        };
        let record = record_from_row(row)?;

        if record.seq != expected_seq {
            return Ok(ChainVerification::Broken(ChainBreak {
                seq: expected_seq,
                reason: ChainBreakReason::SequenceGap,
            }));
        }
        if record.prev_record_hash != expected_previous_hash {
            return Ok(ChainVerification::Broken(ChainBreak {
                seq: record.seq,
                reason: ChainBreakReason::PreviousHashMismatch,
            }));
        }
        if record.record_hash != hash_record(record.seq, &record.prev_record_hash, &record.envelope)
        {
            return Ok(ChainVerification::Broken(ChainBreak {
                seq: record.seq,
                reason: ChainBreakReason::RecordHashMismatch,
            }));
        }

        expected_previous_hash = record.record_hash;
        records_checked += 1;
        expected_seq = expected_seq.checked_add(1).ok_or_else(|| {
            EvidenceError::InvalidEnvelope("chain sequence overflow during verification".to_owned())
        })?;
    }

    let head = sqlx::query("SELECT last_seq, last_hash FROM chain_head WHERE singleton = TRUE")
        .fetch_one(&mut *transaction)
        .await?;
    let chain_head = ChainHead {
        last_seq: head.try_get("last_seq")?,
        last_hash: head.try_get("last_hash")?,
    };
    if chain_head.last_seq != records_checked || chain_head.last_hash != expected_previous_hash {
        return Ok(ChainVerification::Broken(ChainBreak {
            seq: expected_seq,
            reason: ChainBreakReason::ChainHeadMismatch,
        }));
    }

    transaction.commit().await?;
    Ok(ChainVerification::Clean {
        records_checked,
        chain_head,
    })
}

/// Connects and verifies the chain for synchronous command-line callers.
pub fn verify_chain_database_url(database_url: &str) -> Result<ChainVerification, EvidenceError> {
    with_database_url(database_url, |pool| {
        Box::pin(async move { verify_chain(pool).await })
    })
}

/// Connects and retrieves a request for synchronous command-line callers.
pub fn get_by_request_id_database_url(
    database_url: &str,
    request_id: &str,
) -> Result<Vec<EvidenceRecord>, EvidenceError> {
    let request_id = request_id.to_owned();
    with_database_url(database_url, |pool| {
        Box::pin(async move {
            EvidenceStore::new(pool.clone())
                .get_by_request_id(&request_id)
                .await
        })
    })
}

/// Connects and appends exact envelope bytes for synchronous command-line callers.
pub fn append_database_url(
    database_url: &str,
    envelope_bytes: &[u8],
) -> Result<(i64, String), EvidenceError> {
    let envelope_bytes = envelope_bytes.to_vec();
    with_database_url(database_url, |pool| {
        Box::pin(async move {
            EvidenceStore::new(pool.clone())
                .append(&envelope_bytes)
                .await
        })
    })
}

fn with_database_url<T, F>(database_url: &str, operation: F) -> Result<T, EvidenceError>
where
    F: for<'pool> FnOnce(
        &'pool PgPool,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<T, EvidenceError>> + 'pool>,
    >,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| EvidenceError::Runtime(error.to_string()))?;
    runtime.block_on(async {
        let pool = PgPool::connect(database_url).await?;
        let result = operation(&pool).await;
        pool.close().await;
        result
    })
}

/// Validates envelope bytes against the landed typed evidence contract without writing.
pub fn validate_envelope(envelope_bytes: &[u8]) -> Result<EvidenceEnvelope, EvidenceError> {
    let envelope = Json::<EvidenceEnvelope>::decode_from_bytes(envelope_bytes)
        .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
        .0;
    validate_contract(&envelope)?;
    Ok(envelope)
}

fn validate_contract(envelope: &EvidenceEnvelope) -> Result<(), EvidenceError> {
    if envelope.schema_version != EVIDENCE_SCHEMA_VERSION {
        return invalid(format!("schema_version must be {EVIDENCE_SCHEMA_VERSION}"));
    }
    if envelope.request_id.get_version_num() != 7 {
        return invalid("request_id must be UUIDv7");
    }
    if let Some(skills) = &envelope.provenance.skill_versions {
        for skill in skills {
            let hash = skill.content_hash.strip_prefix("sha256:");
            if !hash.is_some_and(|value| {
                value.len() == 64
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            }) {
                return invalid("skill content_hash must be lowercase sha256 hex");
            }
        }
    }

    for stage in &envelope.stages {
        if stage.stage_id.get_version_num() != 7 {
            return invalid("stage_id must be UUIDv7");
        }
        if stage.attempts == 0 {
            return invalid("stage attempts must be at least one");
        }
        let verdict_matches = matches!(
            (stage.verdict_kind, stage.verdict),
            (
                VerdictKind::PassFail,
                StageVerdict::Pass | StageVerdict::Fail
            ) | (VerdictKind::GoHold, StageVerdict::Go | StageVerdict::Hold)
                | (VerdictKind::ReportOnly, StageVerdict::Report)
        );
        if !verdict_matches {
            return invalid("stage verdict does not match verdict_kind");
        }

        match stage.kind {
            StageKind::Deterministic => {
                if stage.model_invocations.is_some()
                    || stage.pre_invocation_failure.is_some()
                    || stage.format_repairs.is_some_and(|repairs| repairs != 0)
                {
                    return invalid("deterministic stage contains probabilistic fields");
                }
            }
            StageKind::Probabilistic if stage.pre_invocation_failure.is_some() => {
                if stage.model_invocations.is_some()
                    || stage.format_repairs.is_some_and(|repairs| repairs != 0)
                    || !matches!(
                        stage.verdict,
                        StageVerdict::Fail | StageVerdict::Hold | StageVerdict::Report
                    )
                {
                    return invalid("invalid pre-invocation failure stage");
                }
            }
            StageKind::Probabilistic => {
                if stage.model_invocations.as_ref().is_none_or(Vec::is_empty) {
                    return invalid("probabilistic stage must record a model invocation");
                }
            }
        }

        if let Some(invocations) = &stage.model_invocations {
            for invocation in invocations {
                if invocation.cost_usd.is_some_and(|cost| cost < 0.0) {
                    return invalid("model invocation cost_usd must be nonnegative");
                }
                let has_cost = invocation.cost_usd.is_some();
                match invocation.accounting {
                    Accounting::SubscriptionImputed => {
                        if invocation.imputation_method.is_none() {
                            return invalid("imputed invocation lacks imputation_method");
                        }
                    }
                    Accounting::GatewayMetered | Accounting::AgentReconciled => {
                        if !has_cost {
                            return invalid("metered invocation lacks cost_usd");
                        }
                    }
                }
            }
        }
    }

    if envelope.compensations.as_ref().is_some_and(|items| {
        items
            .iter()
            .any(|item| item.stage_id.get_version_num() != 7)
    }) {
        return invalid("compensation stage_id must be UUIDv7");
    }
    if envelope
        .policy
        .exceptions
        .as_ref()
        .is_some_and(|items| items.iter().any(|exception| exception.detail.is_empty()))
    {
        return invalid("policy exception detail must not be empty");
    }

    let economics = &envelope.economics;
    if economics.model_cost_usd < 0.0
        || economics.imputed_cost_usd.is_some_and(|cost| cost < 0.0)
        || !(0.0..=2.0).contains(&economics.budget_utilization)
    {
        return invalid("economics values are outside schema bounds");
    }
    if economics.budget_utilization > 1.0
        && !envelope.policy.exceptions.as_ref().is_some_and(|items| {
            items
                .iter()
                .any(|exception| exception.kind == ExceptionKind::BudgetOvershoot)
        })
    {
        return invalid("budget overshoot lacks budget-overshoot exception");
    }

    if envelope
        .outcome
        .acceptance_basis
        .as_ref()
        .is_some_and(Vec::is_empty)
        || (envelope.outcome.status == OutcomeStatus::Accepted
            && envelope.outcome.acceptance_basis.is_none())
    {
        return invalid("outcome acceptance_basis must be nonempty and present when accepted");
    }
    if let Some(release) = &envelope.release
        && release.pr_url.as_ref().is_some_and(|uri| !is_uri(uri))
    {
        return invalid("release pr_url must be a URI");
    }

    Ok(())
}

fn is_uri(value: &str) -> bool {
    if value.contains(char::is_whitespace) {
        return false;
    }
    value.split_once(':').is_some_and(|(scheme, rest)| {
        !rest.is_empty()
            && scheme
                .bytes()
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic())
            && scheme
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    })
}

fn invalid<T>(message: impl Into<String>) -> Result<T, EvidenceError> {
    Err(EvidenceError::InvalidEnvelope(message.into()))
}

async fn append_in_transaction(
    transaction: &mut Transaction<'_, Postgres>,
    request_id: &str,
    envelope_bytes: &[u8],
) -> Result<(i64, String), EvidenceError> {
    // ADR-0007 Counter assignment and Concurrency: this row lock serializes
    // writers; increment, record insert, and head update share one transaction.
    let head =
        sqlx::query("SELECT last_seq, last_hash FROM chain_head WHERE singleton = TRUE FOR UPDATE")
            .fetch_one(&mut **transaction)
            .await?;
    let last_seq: i64 = head.try_get("last_seq")?;
    let previous_hash: String = head.try_get("last_hash")?;
    let seq = last_seq
        .checked_add(1)
        .ok_or_else(|| EvidenceError::InvalidEnvelope("chain sequence overflow".to_owned()))?;
    let record_hash = hash_record(seq, &previous_hash, envelope_bytes);

    sqlx::query(
        "INSERT INTO evidence_records \
         (seq, request_id, prev_record_hash, record_hash, envelope) \
         VALUES ($1, $2::uuid, $3, $4, $5)",
    )
    .bind(seq)
    .bind(request_id)
    .bind(&previous_hash)
    .bind(&record_hash)
    .bind(envelope_bytes)
    .execute(&mut **transaction)
    .await?;

    sqlx::query("UPDATE chain_head SET last_seq = $1, last_hash = $2 WHERE singleton = TRUE")
        .bind(seq)
        .bind(&record_hash)
        .execute(&mut **transaction)
        .await?;

    Ok((seq, record_hash))
}

fn hash_record(seq: i64, previous_hash: &str, envelope_bytes: &[u8]) -> String {
    // ADR-0007 Hash definition: SHA-256(ASCII-decimal(seq) || LF ||
    // lowercase-hex(previous hash) || LF || verbatim envelope bytes).
    let mut hasher = Sha256::new();
    hasher.update(seq.to_string().as_bytes());
    hasher.update(b"\n");
    hasher.update(previous_hash.to_ascii_lowercase().as_bytes());
    hasher.update(b"\n");
    hasher.update(envelope_bytes);
    hex::encode(hasher.finalize())
}

fn record_from_row(row: sqlx::postgres::PgRow) -> Result<EvidenceRecord, EvidenceError> {
    Ok(EvidenceRecord {
        seq: row.try_get("seq")?,
        request_id: row.try_get("request_id")?,
        prev_record_hash: row.try_get("prev_record_hash")?,
        record_hash: row.try_get("record_hash")?,
        envelope: row.try_get("envelope")?,
    })
}

#[cfg(test)]
mod tests {
    use super::{hash_record, validate_envelope};

    #[test]
    fn hash_matches_shared_test_vector() {
        let previous_hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let envelope = br#"{"schema_version":"evidence-envelope.v0"}"#;
        assert_eq!(
            hash_record(42, previous_hash, envelope),
            "a5215cf60c08d0f26e57431c6a15c4e08e4dd2795a8cbc8256fb71efcb4e088f"
        );
    }

    #[test]
    fn contract_validation_accepts_valid_envelope() {
        let envelope = br#"{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"outcome":{"status":"pending"}}"#;
        assert!(validate_envelope(envelope).is_ok());
    }

    #[test]
    fn schema_invalid_envelope_is_rejected_before_storage() {
        assert!(validate_envelope(br#"{"schema_version":"wrong"}"#).is_err());
        assert!(validate_envelope(b"not json").is_err());

        let non_v7 = br#"{"schema_version":"evidence-envelope.v0","request_id":"550e8400-e29b-41d4-a716-446655440000","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"outcome":{"status":"pending"}}"#;
        assert!(validate_envelope(non_v7).is_err());
    }
}
