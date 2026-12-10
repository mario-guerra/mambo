//! Insert-only, hash-chained evidence persistence.

pub mod telemetry;

use std::{collections::HashSet, error::Error as StdError, fmt};

use contracts::{
    AcceptanceBasis, Accounting, EVIDENCE_SCHEMA_VERSION, EVIDENCE_SCHEMA_VERSION_V1,
    EVIDENCE_SCHEMA_VERSION_V2, EVIDENCE_SCHEMA_VERSION_V3, EvidenceConsumptionV2,
    EvidenceEnvelope, EvidenceEnvelopeV1, EvidenceEnvelopeV2, EvidenceOutcome, EvidenceOutcomeV1,
    EvidenceOutcomeV2, EvidenceRequestTypeV1, EvidenceSchemaVersionProbe, ExceptionKind,
    OutcomeStatus, PROGRAM_EVIDENCE_SCHEMA_VERSION, ProgramEvidenceEnvelope, ProgramStageName,
    ProgramStageRecord, StageKind, StageName, StageRecord, StageVerdict, VerdictKind,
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
    /// SALSA-2-14: the conditional disposition-resolution append re-verified
    /// the request's latest record under the chain-head lock and found it no
    /// longer matches the escalation the caller observed. Nothing was
    /// written; the failure is stable (no retry is promised or implied).
    StaleResolution(String),
    /// SALSA-2-08 (E2-18): a consumption narration reused an `approval_id`
    /// — the immutable consumption-event identity — with a differing gate,
    /// approved digest, or consumer key. Nothing was written; the failure
    /// is a fail-closed integrity error, never retried into success.
    ConflictingConsumption(String),
}

impl fmt::Display for EvidenceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEnvelope(message) => {
                write!(formatter, "invalid evidence envelope: {message}")
            }
            Self::Runtime(message) => write!(formatter, "evidence runtime error: {message}"),
            Self::Database(error) => write!(formatter, "evidence database error: {error}"),
            Self::StaleResolution(message) => {
                write!(formatter, "stale escalation resolution: {message}")
            }
            Self::ConflictingConsumption(message) => {
                write!(formatter, "conflicting consumption narration: {message}")
            }
        }
    }
}

impl StdError for EvidenceError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::InvalidEnvelope(_)
            | Self::Runtime(_)
            | Self::StaleResolution(_)
            | Self::ConflictingConsumption(_) => None,
            Self::Database(error) => Some(error),
        }
    }
}

impl From<sqlx::Error> for EvidenceError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

/// The result of [`EvidenceStore::append_consumption`]: the chain position
/// of the single semantic narration for one consumed approval, the entry as
/// recorded, and whether this call appended it (`appended`) or returned a
/// previously committed narration (append-or-return, E2-18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsumptionNarration {
    pub seq: i64,
    pub record_hash: String,
    pub entry: EvidenceConsumptionV2,
    pub appended: bool,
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
        let request_id = validate_declared_envelope(envelope_bytes)?;
        let mut transaction = self.pool.begin().await?;
        let result = append_in_transaction(&mut transaction, &request_id, envelope_bytes).await?;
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
        let request_id = validate_declared_envelope(envelope_bytes)?;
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

    /// Idempotently appends one envelope against the request's LATEST record
    /// (SALSA-3-34): a replay after the database commit returns the existing
    /// row when the request's most recent record carries the exact same
    /// bytes; otherwise the envelope is appended. Program-layer workflows
    /// use this because one program request legitimately accrues multiple
    /// run-terminal records (initial run, Gate P rejection, bounded retry) —
    /// `append_idempotent`'s one-terminal-envelope rule does not apply. The
    /// caller must serialize writers for one request (Restate's
    /// request-keyed workflow provides that guarantee).
    pub async fn append_latest_idempotent(
        &self,
        envelope_bytes: &[u8],
    ) -> Result<(i64, String), EvidenceError> {
        let request_id = validate_declared_envelope(envelope_bytes)?;
        let mut transaction = self.pool.begin().await?;
        if let Some(row) = sqlx::query(
            "SELECT seq, record_hash, envelope FROM evidence_records \
             WHERE request_id = $1::uuid ORDER BY seq DESC LIMIT 1",
        )
        .bind(&request_id)
        .fetch_optional(&mut *transaction)
        .await?
        {
            let existing: Vec<u8> = row.try_get("envelope")?;
            if existing == envelope_bytes {
                let result = (row.try_get("seq")?, row.try_get("record_hash")?);
                transaction.commit().await?;
                return Ok(result);
            }
        }
        let result = append_in_transaction(&mut transaction, &request_id, envelope_bytes).await?;
        transaction.commit().await?;
        Ok(result)
    }

    /// Appends a prevalidated v3 disposition-resolution envelope if and only
    /// if the named escalation is still the request's latest record
    /// (SALSA-2-14 §4.4, the observe-then-append TOCTOU fix).
    ///
    /// MAMBO-8-03: a **new** disposition resolution must declare
    /// `evidence-envelope.v3` and carry the author's one-line summary —
    /// v2 is no longer accepted for this record kind. Reading and chain
    /// verification stay version-agnostic: historical v2 resolutions are
    /// untouched and never backfilled.
    ///
    /// In one transaction: (1) take the same global `chain_head` row lock
    /// every append path uses; (2) take a transaction-scoped advisory lock
    /// derived deterministically from the request UUID; (3) re-read the
    /// request's latest record while both locks are held; (4) require it to
    /// match the expected escalation (sequence, record hash, escalated
    /// outcome); (5) append using the already-held chain-head cursor without
    /// releasing or reacquiring the lock; (6) commit. Lock order is always
    /// global chain head first, then the request advisory lock.
    ///
    /// On mismatch the transaction aborts with
    /// [`EvidenceError::StaleResolution`] and nothing is written. The
    /// failure is stable: no retry is promised or implied.
    pub async fn append_disposition_resolution(
        &self,
        request_id: &str,
        expected_escalation_seq: i64,
        expected_escalation_record_hash: &str,
        envelope_bytes: &[u8],
    ) -> Result<(i64, String), EvidenceError> {
        // Full declared-version validation first: only an explicit v3
        // disposition-resolution envelope for this exact escalation is
        // eligible; anything else fails closed before any lock is taken.
        let probe = Json::<EvidenceSchemaVersionProbe>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        if probe.schema_version != EVIDENCE_SCHEMA_VERSION_V3 {
            return invalid(format!(
                "a new disposition resolution must declare {EVIDENCE_SCHEMA_VERSION_V3} and \
                 carry outcome.disposition.summary; {:?} is no longer accepted for this \
                 record kind",
                probe.schema_version
            ));
        }
        let envelope = Json::<EvidenceEnvelopeV2>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        validate_v2_contract(&envelope)?;
        let Some(disposition) = &envelope.outcome.disposition else {
            return invalid("disposition resolution must carry outcome.disposition");
        };
        if envelope.request_id.to_string() != request_id {
            return invalid("disposition resolution request_id does not match the target request");
        }
        if i64::try_from(disposition.resolves_evidence_seq) != Ok(expected_escalation_seq)
            || disposition.resolves_record_hash != expected_escalation_record_hash
        {
            return invalid("disposition linkage does not name the expected escalation record");
        }

        let mut transaction = self.pool.begin().await?;
        // (1) Global chain-head lock — the same serialization point as every
        // other append — then (2) the request-scoped advisory lock, always
        // in that order so concurrent resolvers cannot deadlock.
        let (last_seq, previous_hash) = lock_chain_head(&mut transaction).await?;
        let advisory_key = request_advisory_key(envelope.request_id.as_bytes());
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(advisory_key)
            .execute(&mut *transaction)
            .await?;

        // (3) Re-read the request's latest record while both locks are held.
        let latest = sqlx::query(
            "SELECT seq, request_id::text, prev_record_hash, record_hash, envelope \
             FROM evidence_records WHERE request_id = $1::uuid ORDER BY seq DESC LIMIT 1",
        )
        .bind(request_id)
        .fetch_optional(&mut *transaction)
        .await?
        .map(record_from_row)
        .transpose()?;

        // (4) The expected escalation must still be the latest record.
        let Some(latest) = latest else {
            return Err(EvidenceError::StaleResolution(
                "request has no evidence records".to_owned(),
            ));
        };
        if latest.seq != expected_escalation_seq
            || latest.record_hash != expected_escalation_record_hash
        {
            return Err(EvidenceError::StaleResolution(format!(
                "latest record for the request is seq {} (hash {}), not the expected \
                 escalation at seq {expected_escalation_seq}",
                latest.seq, latest.record_hash
            )));
        }
        if declared_outcome_status(&latest.envelope)? != OutcomeStatus::Escalated {
            return Err(EvidenceError::StaleResolution(
                "latest record for the request is not an escalation".to_owned(),
            ));
        }

        // (5) Append with the cursor values read under the still-held lock.
        let result = insert_chained_record(
            &mut transaction,
            last_seq,
            &previous_hash,
            request_id,
            envelope_bytes,
        )
        .await?;
        // (6) Commit releases both locks together.
        transaction.commit().await?;
        Ok(result)
    }

    /// Appends the single semantic consumption narration for one consumed
    /// approval (SALSA-2-08, T3 authorization E2-18), or returns the
    /// narration already committed for it — append-or-return keyed by
    /// `approval_id`, the immutable consumption-event identity.
    ///
    /// In one transaction: (1) take the same global `chain_head` row lock
    /// every append path uses — all appends serialize on it, so two
    /// concurrent narrators of one consumption can never both miss an
    /// existing record (the E2-18 event-scoped serialization requirement);
    /// (2) take a transaction-scoped advisory lock derived from the
    /// approval UUID (event-scoped, mirroring the disposition pattern; lock
    /// order is always global chain head first); (3) scan the request's
    /// records under both locks for an existing narration carrying this
    /// `approval_id`; (4) a semantically identical entry (same gate,
    /// approved digest, and consumer key) returns the committed record
    /// unchanged — including its original `consumed_at`; a record reusing
    /// the `approval_id` with ANY differing identity field is an integrity
    /// failure ([`EvidenceError::ConflictingConsumption`]) and nothing is
    /// written; (5) otherwise derive the narration envelope from the
    /// request's latest record (provenance, policy, and economics carry
    /// forward; `stages` is empty; outcome is `pending` — the record
    /// narrates the consumption event, the approvals row stays
    /// authoritative for consumption state) and append it with the
    /// already-held chain cursor.
    ///
    /// [`EvidenceStore::append_idempotent`] is request-keyed and is
    /// deliberately NOT reused here (E2-18 binding semantics, point 4).
    pub async fn append_consumption(
        &self,
        request_id: &str,
        entry: &EvidenceConsumptionV2,
    ) -> Result<ConsumptionNarration, EvidenceError> {
        validate_consumption_entry(entry)?;

        let mut transaction = self.pool.begin().await?;
        // (1) Global chain-head lock, then (2) the event-scoped advisory
        // lock, always in that order so narrators cannot deadlock against
        // any other append path.
        let (last_seq, previous_hash) = lock_chain_head(&mut transaction).await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(request_advisory_key(entry.approval_id.as_bytes()))
            .execute(&mut *transaction)
            .await?;

        // (3) Scan the request's history under the locks.
        let rows = sqlx::query(
            "SELECT seq, request_id::text, prev_record_hash, record_hash, envelope \
             FROM evidence_records WHERE request_id = $1::uuid ORDER BY seq",
        )
        .bind(request_id)
        .fetch_all(&mut *transaction)
        .await?;
        let records = rows
            .into_iter()
            .map(record_from_row)
            .collect::<Result<Vec<_>, EvidenceError>>()?;
        let Some(latest) = records.last() else {
            return invalid("cannot narrate consumption: request has no evidence records");
        };

        // (4) Append-or-return, fail closed on conflicting reuse.
        for record in &records {
            for existing in declared_consumptions(&record.envelope)? {
                if existing.approval_id != entry.approval_id {
                    continue;
                }
                if existing.gate == entry.gate
                    && existing.approved_digest == entry.approved_digest
                    && existing.consumer_key == entry.consumer_key
                {
                    transaction.commit().await?;
                    return Ok(ConsumptionNarration {
                        seq: record.seq,
                        record_hash: record.record_hash.clone(),
                        entry: existing,
                        appended: false,
                    });
                }
                return Err(EvidenceError::ConflictingConsumption(format!(
                    "approval {} is already narrated at seq {} binding gate {:?}, digest {}, \
                     consumer key {:?}; refusing reuse with differing identity fields",
                    entry.approval_id,
                    record.seq,
                    existing.gate,
                    existing.approved_digest,
                    existing.consumer_key
                )));
            }
        }

        // (5) Build, validate, and append the narration envelope with the
        // cursor values read under the still-held chain-head lock.
        let envelope_bytes = narration_bytes(&latest.envelope, request_id, entry)?;
        let (seq, record_hash) = insert_chained_record(
            &mut transaction,
            last_seq,
            &previous_hash,
            request_id,
            &envelope_bytes,
        )
        .await?;
        transaction.commit().await?;
        Ok(ConsumptionNarration {
            seq,
            record_hash,
            entry: entry.clone(),
            appended: true,
        })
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

/// The single version-dispatching validation step used by every append path
/// before any write (SALSA-2-01, extended by SALSA-2-14): peek the declared
/// `schema_version`, route to v0, v1, or v2 typed validation accordingly,
/// and reject any other value. Dispatch is by declared version only — never
/// by guessing; a v1 record is never reinterpreted as v2 and vice versa.
/// Returns the request id the append paths need.
fn validate_declared_envelope(envelope_bytes: &[u8]) -> Result<String, EvidenceError> {
    let probe = Json::<EvidenceSchemaVersionProbe>::decode_from_bytes(envelope_bytes)
        .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
        .0;
    if probe.schema_version == EVIDENCE_SCHEMA_VERSION {
        Ok(validate_envelope(envelope_bytes)?.request_id.to_string())
    } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V1 {
        let envelope = Json::<EvidenceEnvelopeV1>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        validate_v1_contract(&envelope)?;
        Ok(envelope.request_id.to_string())
    } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V2
        || probe.schema_version == EVIDENCE_SCHEMA_VERSION_V3
    {
        let envelope = Json::<EvidenceEnvelopeV2>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        validate_v2_contract(&envelope)?;
        Ok(envelope.request_id.to_string())
    } else if probe.schema_version == PROGRAM_EVIDENCE_SCHEMA_VERSION {
        let envelope = Json::<ProgramEvidenceEnvelope>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        validate_program_contract(&envelope)?;
        Ok(envelope.request_id.to_string())
    } else {
        invalid(format!(
            "unsupported declared schema_version {:?}",
            probe.schema_version
        ))
    }
}

/// Validates exact envelope bytes by their declared schema version (v0, v1,
/// v2, or program-evidence.v0) without writing, returning the request id.
/// Read-side consumers (e.g. `mambo escalation list`) use this to fail
/// closed on any malformed record instead of silently skipping it.
pub fn validate_declared(envelope_bytes: &[u8]) -> Result<String, EvidenceError> {
    validate_declared_envelope(envelope_bytes)
}

/// Complete coded validation for `evidence-envelope.v1`: every
/// schema-expressible rule typed serde decoding cannot guarantee, plus the
/// two schema-inexpressible invariants (`stage_id` uniqueness and
/// producers-never-approve-their-own-output). Runs after a successful typed
/// decode; all failures surface as [`EvidenceError::InvalidEnvelope`].
#[allow(clippy::too_many_lines)]
fn validate_v1_contract(envelope: &EvidenceEnvelopeV1) -> Result<(), EvidenceError> {
    if envelope.schema_version != EVIDENCE_SCHEMA_VERSION_V1 {
        return invalid(format!(
            "schema_version must be {EVIDENCE_SCHEMA_VERSION_V1}"
        ));
    }
    if envelope.request_id.get_version_num() != 7 {
        return invalid("request_id must be UUIDv7");
    }
    if let Some(skills) = &envelope.provenance.skill_versions {
        for skill in skills {
            if !is_digest(&skill.content_hash) {
                return invalid("skill content_hash must be lowercase sha256 hex");
            }
        }
    }

    let mut stage_ids = HashSet::new();
    for stage in &envelope.stages {
        if stage.stage_id.get_version_num() != 7 {
            return invalid("stage_id must be UUIDv7");
        }
        if !stage_ids.insert(stage.stage_id) {
            return invalid("stage_id must be unique within an envelope");
        }
        if stage.name.is_execution() && envelope.request_type != EvidenceRequestTypeV1::Execute {
            return invalid("execution stage names are valid only when request_type is execute");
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

        // Actor is required on every probabilistic stage; optional on
        // deterministic. All identity rules bind on `accountable`.
        match &stage.actor {
            None if stage.kind == StageKind::Probabilistic => {
                return invalid("probabilistic stage must name its actor");
            }
            Some(actor) if !is_principal(&actor.accountable) => {
                return invalid("actor accountable must be a canonical principal");
            }
            _ => {}
        }

        for input in stage.inputs.iter().flatten() {
            if !is_digest(input) {
                return invalid("stage input must be a sha256 digest reference");
            }
        }
        for artifact in stage.artifacts.iter().flatten() {
            if !is_digest(artifact) {
                return invalid("stage artifact must be a sha256 digest reference");
            }
        }
        for lineage in stage.digest_lineage.iter().flatten() {
            if !is_digest(&lineage.current_digest) || !is_digest(&lineage.previous_digest) {
                return invalid("digest_lineage entries must reference sha256 digests");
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

    // Producers never approve their own output: for every approval,
    // `approver` ≠ the `actor.accountable` of any stage whose `artifacts`
    // contain `approved_digest`. Plain string membership over the digest
    // strings; a stage without `actor` (deterministic) has no accountable,
    // so it can never match — that is the intended semantics.
    for approval in envelope.approvals.iter().flatten() {
        if !is_principal(&approval.approver) {
            return invalid("approval approver must be a canonical principal");
        }
        if !is_digest(&approval.approved_digest) {
            return invalid("approval approved_digest must be a sha256 digest reference");
        }
        for stage in &envelope.stages {
            let produced_digest = stage
                .artifacts
                .iter()
                .flatten()
                .any(|artifact| *artifact == approval.approved_digest);
            if produced_digest
                && stage
                    .actor
                    .as_ref()
                    .is_some_and(|actor| actor.accountable == approval.approver)
            {
                return invalid("producers never approve their own output");
            }
        }
    }

    if let Some(pull_request) = &envelope.pull_request {
        if envelope.request_type != EvidenceRequestTypeV1::Execute {
            return invalid("pull_request is permitted only when request_type is execute");
        }
        if pull_request.repo.is_empty() {
            return invalid("pull_request repo must not be empty");
        }
        if pull_request.number == 0 {
            return invalid("pull_request number must be at least one");
        }
        if pull_request.url.is_empty() {
            return invalid("pull_request url must not be empty");
        }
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
    match &envelope.outcome.escalation {
        Some(escalation) => {
            if envelope.outcome.status != OutcomeStatus::Escalated {
                return invalid("escalation diagnosis is permitted only on an escalated outcome");
            }
            if escalation.iterations == 0 || escalation.defects.is_empty() {
                return invalid("escalation diagnosis must record iterations and named defects");
            }
            if let Some(disposition) = &escalation.disposition {
                if !is_principal(&disposition.author) {
                    return invalid("disposition author must be a canonical principal");
                }
                for digest in &disposition.defect_digests {
                    if !is_digest(digest) {
                        return invalid(
                            "disposition defect_digests must be sha256 digest references",
                        );
                    }
                }
            }
        }
        None => {
            if envelope.outcome.status == OutcomeStatus::Escalated {
                return invalid("escalated outcome requires an escalation diagnosis");
            }
        }
    }
    if let Some(release) = &envelope.release
        && release.pr_url.as_ref().is_some_and(|uri| !is_uri(uri))
    {
        return invalid("release pr_url must be a URI");
    }

    Ok(())
}

/// Complete coded validation for `evidence-envelope.v2` and
/// `evidence-envelope.v3` (SALSA-2-14, E2-16; consumptions added by
/// SALSA-2-08, E2-18; the disposition summary by MAMBO-8-03).
///
/// v3 is v2 plus `outcome.disposition.summary`, so the two share this
/// validator and one typed view; what differs is decided by the *declared*
/// version alone — a v3 disposition must carry a valid summary and a v2
/// one must not carry the field at all.
///
/// v2 is v1 plus two authorized additions — `outcome.disposition` and the
/// top-level `consumptions` array — so every shared rule is checked by
/// delegating to the frozen v1 validator over a v1 view of the envelope
/// (identical fields, minus the v2 additions).
/// The v1 code path itself is untouched. The v2-only rules follow: the
/// disposition object is valid only on accepted/rejected
/// disposition-resolution outcomes, its fields are shape-checked, an
/// accepted resolution claims the human verdict, and a rejected one never
/// does. Linkage against the chain (same request, escalated record at the
/// named seq/hash, immediately preceding) requires history and is enforced
/// by the conditional append and the read-side interpreters.
fn validate_v2_contract(envelope: &EvidenceEnvelopeV2) -> Result<(), EvidenceError> {
    if envelope.schema_version != EVIDENCE_SCHEMA_VERSION_V2
        && envelope.schema_version != EVIDENCE_SCHEMA_VERSION_V3
    {
        return invalid(format!(
            "schema_version must be {EVIDENCE_SCHEMA_VERSION_V2} or {EVIDENCE_SCHEMA_VERSION_V3}"
        ));
    }
    let v1_view = EvidenceEnvelopeV1 {
        schema_version: EVIDENCE_SCHEMA_VERSION_V1.to_owned(),
        request_id: envelope.request_id,
        request_type: envelope.request_type,
        provenance: envelope.provenance.clone(),
        stages: envelope.stages.clone(),
        compensations: envelope.compensations.clone(),
        checks: envelope.checks.clone(),
        policy: envelope.policy.clone(),
        economics: envelope.economics.clone(),
        decisions: envelope.decisions.clone(),
        approvals: envelope.approvals.clone(),
        pull_request: envelope.pull_request.clone(),
        release: envelope.release.clone(),
        outcome: EvidenceOutcomeV1 {
            status: envelope.outcome.status,
            acceptance_basis: envelope.outcome.acceptance_basis.clone(),
            measures: envelope.outcome.measures.clone(),
            escalation: envelope.outcome.escalation.clone(),
        },
    };
    validate_v1_contract(&v1_view)?;

    // SALSA-2-08 (E2-18): consumption narration entries. Shape rules per
    // entry, plus the schema-inexpressible invariant that `approval_id` —
    // the immutable consumption-event identity — is never repeated within
    // one envelope (exactly one semantic narration per consumed approval;
    // cross-record uniqueness is enforced by the event-scoped append).
    if let Some(consumptions) = &envelope.consumptions {
        let mut approval_ids = HashSet::new();
        for consumption in consumptions {
            validate_consumption_entry(consumption)?;
            if !approval_ids.insert(consumption.approval_id) {
                return invalid("consumption approval_id must be unique within an envelope");
            }
        }
    }

    if let Some(disposition) = &envelope.outcome.disposition {
        if !matches!(
            envelope.outcome.status,
            OutcomeStatus::Accepted | OutcomeStatus::Rejected
        ) {
            return invalid(
                "outcome disposition is valid only on accepted or rejected \
                 disposition-resolution outcomes",
            );
        }
        if envelope.outcome.escalation.is_some() {
            return invalid("a disposition-resolution record never carries outcome escalation");
        }
        if !is_digest(&disposition.artifact_digest) {
            return invalid("disposition artifact_digest must be a sha256 digest reference");
        }
        if !is_principal(&disposition.author) {
            return invalid("disposition author must be a canonical principal");
        }
        if disposition.resolves_evidence_seq == 0 {
            return invalid("disposition resolves_evidence_seq must be at least one");
        }
        if !is_record_hash(&disposition.resolves_record_hash) {
            return invalid("disposition resolves_record_hash must be 64 lowercase hex characters");
        }
        // MAMBO-8-03: the single v3 addition, enforced by declared version
        // alone. A v3 disposition states its reason; a v2 one never carries
        // the field (additionalProperties stays false in v2), and no
        // historical record is ever backfilled to acquire it.
        match (
            envelope.schema_version.as_str(),
            disposition.summary.as_deref(),
        ) {
            (EVIDENCE_SCHEMA_VERSION_V3, Some(summary)) => {
                if let Err(reason) = contracts::validate_disposition_summary(summary) {
                    return invalid(reason);
                }
            }
            (EVIDENCE_SCHEMA_VERSION_V3, None) => {
                return invalid(
                    "an evidence-envelope.v3 disposition must carry outcome.disposition.summary: \
                     state, in one line, why this ruling was made",
                );
            }
            (_, Some(_)) => {
                return invalid(format!(
                    "outcome.disposition.summary exists only on {EVIDENCE_SCHEMA_VERSION_V3} \
                     records; this record declares {}",
                    envelope.schema_version
                ));
            }
            (_, None) => {}
        }
        let claims_human_verdict = envelope
            .outcome
            .acceptance_basis
            .as_ref()
            .is_some_and(|basis| basis.contains(&AcceptanceBasis::HumanVerdict));
        match envelope.outcome.status {
            OutcomeStatus::Accepted if !claims_human_verdict => {
                return invalid(
                    "an accepted disposition resolution must claim human-verdict acceptance",
                );
            }
            OutcomeStatus::Rejected if claims_human_verdict => {
                return invalid(
                    "a rejected disposition resolution never claims human-verdict acceptance",
                );
            }
            _ => {}
        }
    }

    Ok(())
}

/// Shape rules for one consumption narration entry (E2-18): `approval_id`
/// is UUIDv7 (the approvals state machine mints its identities with
/// `Uuid::now_v7`), the gate and consumer key are non-empty, and the
/// approved digest uses the canonical form. Shared by the v2 envelope
/// validator and the upfront check in `append_consumption`.
fn validate_consumption_entry(entry: &EvidenceConsumptionV2) -> Result<(), EvidenceError> {
    if entry.approval_id.get_version_num() != 7 {
        return invalid("consumption approval_id must be UUIDv7");
    }
    if entry.gate.is_empty() {
        return invalid("consumption gate must not be empty");
    }
    if !is_digest(&entry.approved_digest) {
        return invalid("consumption approved_digest must be a sha256 digest reference");
    }
    if entry.consumer_key.is_empty() {
        return invalid("consumption consumer_key must not be empty");
    }
    Ok(())
}

/// The consumption entries of one stored record, by declared version only:
/// v0 and v1 records have none by definition; a declared v2 record is
/// decoded typed and any malformed record fails closed — never skipped.
fn declared_consumptions(
    envelope_bytes: &[u8],
) -> Result<Vec<EvidenceConsumptionV2>, EvidenceError> {
    let probe = Json::<EvidenceSchemaVersionProbe>::decode_from_bytes(envelope_bytes)
        .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
        .0;
    if probe.schema_version == PROGRAM_EVIDENCE_SCHEMA_VERSION {
        let envelope = Json::<ProgramEvidenceEnvelope>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        return Ok(envelope.consumptions.unwrap_or_default());
    }
    if probe.schema_version != EVIDENCE_SCHEMA_VERSION_V2 {
        return Ok(Vec::new());
    }
    let envelope = Json::<EvidenceEnvelopeV2>::decode_from_bytes(envelope_bytes)
        .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
        .0;
    Ok(envelope.consumptions.unwrap_or_default())
}

/// Builds the v2 consumption-narration envelope for a request from its
/// latest record, by declared version only: provenance, policy, economics,
/// and (for v1/v2) `request_type` carry forward; `stages` is empty — the
/// record narrates the consumption event and never re-asserts pipeline
/// stages; the outcome is `pending` because the request itself is neither
/// concluded nor re-adjudicated by a consumption.
fn narration_envelope(
    latest_envelope_bytes: &[u8],
    entry: &EvidenceConsumptionV2,
) -> Result<EvidenceEnvelopeV2, EvidenceError> {
    let probe = Json::<EvidenceSchemaVersionProbe>::decode_from_bytes(latest_envelope_bytes)
        .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
        .0;
    let (request_id, request_type, provenance, policy, economics) =
        if probe.schema_version == EVIDENCE_SCHEMA_VERSION {
            let latest = Json::<EvidenceEnvelope>::decode_from_bytes(latest_envelope_bytes)
                .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
                .0;
            (
                latest.request_id,
                EvidenceRequestTypeV1::Plan,
                latest.provenance,
                latest.policy,
                latest.economics,
            )
        } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V1 {
            let latest = Json::<EvidenceEnvelopeV1>::decode_from_bytes(latest_envelope_bytes)
                .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
                .0;
            (
                latest.request_id,
                latest.request_type,
                latest.provenance,
                latest.policy,
                latest.economics,
            )
        } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V2 {
            let latest = Json::<EvidenceEnvelopeV2>::decode_from_bytes(latest_envelope_bytes)
                .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
                .0;
            (
                latest.request_id,
                latest.request_type,
                latest.provenance,
                latest.policy,
                latest.economics,
            )
        } else {
            return invalid(format!(
                "unsupported declared schema_version {:?}",
                probe.schema_version
            ));
        };
    Ok(EvidenceEnvelopeV2 {
        schema_version: EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
        request_id,
        request_type,
        provenance,
        stages: Vec::new(),
        compensations: None,
        checks: None,
        policy,
        economics,
        decisions: None,
        approvals: None,
        consumptions: Some(vec![entry.clone()]),
        pull_request: None,
        release: None,
        outcome: EvidenceOutcomeV2 {
            status: OutcomeStatus::Pending,
            acceptance_basis: None,
            measures: None,
            escalation: None,
            disposition: None,
        },
    })
}

/// Builds, validates, and serializes the consumption-narration record for
/// a request from its latest record, by declared version only (SALSA-3-34):
/// a program-evidence.v0 chain narrates with a program envelope so program
/// chains stay homogeneous; every other version narrates with the v2
/// envelope exactly as before.
fn narration_bytes(
    latest_envelope_bytes: &[u8],
    request_id: &str,
    entry: &EvidenceConsumptionV2,
) -> Result<Vec<u8>, EvidenceError> {
    let probe = Json::<EvidenceSchemaVersionProbe>::decode_from_bytes(latest_envelope_bytes)
        .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
        .0;
    if probe.schema_version == PROGRAM_EVIDENCE_SCHEMA_VERSION {
        let latest = Json::<ProgramEvidenceEnvelope>::decode_from_bytes(latest_envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        let envelope = ProgramEvidenceEnvelope {
            schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
            request_id: latest.request_id,
            provenance: latest.provenance,
            stages: Vec::new(),
            compensations: None,
            checks: None,
            policy: latest.policy,
            economics: latest.economics,
            approvals: None,
            consumptions: Some(vec![entry.clone()]),
            decisions: None,
            release: None,
            outcome: EvidenceOutcome {
                status: OutcomeStatus::Pending,
                acceptance_basis: None,
                measures: None,
                escalation: None,
            },
        };
        if envelope.request_id.to_string() != request_id {
            return invalid("consumption narration request_id does not match the target request");
        }
        validate_program_contract(&envelope)?;
        return serde_json::to_vec(&envelope)
            .map_err(|error| EvidenceError::Runtime(error.to_string()));
    }
    let envelope = narration_envelope(latest_envelope_bytes, entry)?;
    if envelope.request_id.to_string() != request_id {
        return invalid("consumption narration request_id does not match the target request");
    }
    validate_v2_contract(&envelope)?;
    serde_json::to_vec(&envelope).map_err(|error| EvidenceError::Runtime(error.to_string()))
}

/// A chain record hash as stored: 64 lowercase hex characters, unprefixed.
fn is_record_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// The only artifact identity in v1: `sha256:` + 64 lowercase hex.
fn is_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Canonical principal form `^[a-z0-9][a-z0-9-]*(/[a-z0-9][a-z0-9-]*)?$`,
/// compared by byte equality only — no aliasing or normalization.
fn is_principal(value: &str) -> bool {
    let mut segments = value.split('/');
    let Some(first) = segments.next() else {
        return false;
    };
    let second = segments.next();
    segments.next().is_none()
        && is_principal_segment(first)
        && second.is_none_or(is_principal_segment)
}

fn is_principal_segment(segment: &str) -> bool {
    let mut bytes = segment.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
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

/// Complete coded validation for `program-evidence.v0` (SALSA-3-34): the
/// envelope is the v0 shape with the program stage vocabulary plus the
/// digest-bound `approvals` and `consumptions` arrays, so validation reuses
/// the v0 contract on a name-erased view (the v0 validator never reads
/// stage names) and then checks the program-specific additions.
fn validate_program_contract(envelope: &ProgramEvidenceEnvelope) -> Result<(), EvidenceError> {
    if envelope.schema_version != PROGRAM_EVIDENCE_SCHEMA_VERSION {
        return invalid(format!(
            "schema_version must be {PROGRAM_EVIDENCE_SCHEMA_VERSION}"
        ));
    }
    let v0_view = EvidenceEnvelope {
        schema_version: EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: envelope.request_id,
        provenance: envelope.provenance.clone(),
        stages: envelope
            .stages
            .iter()
            .cloned()
            .map(planning_stage_view)
            .collect(),
        compensations: envelope.compensations.clone(),
        checks: envelope.checks.clone(),
        policy: envelope.policy.clone(),
        economics: envelope.economics.clone(),
        decisions: envelope.decisions.clone(),
        release: envelope.release.clone(),
        outcome: envelope.outcome.clone(),
    };
    validate_contract(&v0_view)?;

    if let Some(approvals) = &envelope.approvals {
        for approval in approvals {
            if approval.gate.is_empty() {
                return invalid("approval gate must not be empty");
            }
            if !is_principal(&approval.approver) {
                return invalid("approval approver must be a canonical principal");
            }
            if !is_digest(&approval.approved_digest) {
                return invalid("approval approved_digest must be a sha256 digest reference");
            }
        }
    }
    if let Some(consumptions) = &envelope.consumptions {
        let mut approval_ids = HashSet::new();
        for consumption in consumptions {
            validate_consumption_entry(consumption)?;
            if !approval_ids.insert(consumption.approval_id) {
                return invalid("consumption approval_id must be unique within an envelope");
            }
        }
    }
    Ok(())
}

/// The name-erased v0 view of a program stage record: every field the v0
/// validator reads carries over verbatim; the stage name is mapped onto the
/// closest v0 vocabulary entry (never read by `validate_contract`).
fn planning_stage_view(stage: ProgramStageRecord) -> StageRecord {
    StageRecord {
        stage_id: stage.stage_id,
        name: match stage.name {
            ProgramStageName::IntakeClassify => StageName::IntakeClassify,
            ProgramStageName::ContextSnapshot => StageName::ContextSnapshot,
            ProgramStageName::Critique => StageName::Critique,
            ProgramStageName::Revise => StageName::Revise,
            ProgramStageName::Pm => StageName::Architect,
            ProgramStageName::PrdLint => StageName::PolicyDecision,
        },
        kind: stage.kind,
        verdict_kind: stage.verdict_kind,
        verdict: stage.verdict,
        defects: stage.defects,
        started_at: stage.started_at,
        ended_at: stage.ended_at,
        attempts: stage.attempts,
        format_repairs: stage.format_repairs,
        execution_plane: stage.execution_plane,
        artifacts: stage.artifacts,
        pre_invocation_failure: stage.pre_invocation_failure,
        model_invocations: stage.model_invocations,
    }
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
    let (last_seq, previous_hash) = lock_chain_head(transaction).await?;
    insert_chained_record(
        transaction,
        last_seq,
        &previous_hash,
        request_id,
        envelope_bytes,
    )
    .await
}

/// ADR-0007 Counter assignment and Concurrency: this row lock serializes
/// writers for the remainder of the transaction; increment, record insert,
/// and head update share that transaction.
async fn lock_chain_head(
    transaction: &mut Transaction<'_, Postgres>,
) -> Result<(i64, String), EvidenceError> {
    let head =
        sqlx::query("SELECT last_seq, last_hash FROM chain_head WHERE singleton = TRUE FOR UPDATE")
            .fetch_one(&mut **transaction)
            .await?;
    Ok((head.try_get("last_seq")?, head.try_get("last_hash")?))
}

/// Inserts the next chained record and advances the head, using the cursor
/// values read while the chain-head row lock was taken — the lock is held
/// until commit, never released or reacquired.
async fn insert_chained_record(
    transaction: &mut Transaction<'_, Postgres>,
    last_seq: i64,
    previous_hash: &str,
    request_id: &str,
    envelope_bytes: &[u8],
) -> Result<(i64, String), EvidenceError> {
    let seq = last_seq
        .checked_add(1)
        .ok_or_else(|| EvidenceError::InvalidEnvelope("chain sequence overflow".to_owned()))?;
    let record_hash = hash_record(seq, previous_hash, envelope_bytes);

    sqlx::query(
        "INSERT INTO evidence_records \
         (seq, request_id, prev_record_hash, record_hash, envelope) \
         VALUES ($1, $2::uuid, $3, $4, $5)",
    )
    .bind(seq)
    .bind(request_id)
    .bind(previous_hash)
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

/// Deterministic advisory-lock key for one request: the first eight bytes
/// of the request UUID, big-endian. Transaction-scoped
/// (`pg_advisory_xact_lock`), so it always releases with the transaction.
fn request_advisory_key(request_uuid_bytes: &[u8; 16]) -> i64 {
    let mut key = [0_u8; 8];
    key.copy_from_slice(&request_uuid_bytes[..8]);
    i64::from_be_bytes(key)
}

/// Decodes stored envelope bytes by their declared schema version only and
/// returns the recorded outcome status. Any undeclared or malformed record
/// is an error — never a guess.
fn declared_outcome_status(envelope_bytes: &[u8]) -> Result<OutcomeStatus, EvidenceError> {
    let probe = Json::<EvidenceSchemaVersionProbe>::decode_from_bytes(envelope_bytes)
        .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
        .0;
    if probe.schema_version == EVIDENCE_SCHEMA_VERSION {
        let envelope = Json::<EvidenceEnvelope>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        Ok(envelope.outcome.status)
    } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V1 {
        let envelope = Json::<EvidenceEnvelopeV1>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        Ok(envelope.outcome.status)
    } else if probe.schema_version == EVIDENCE_SCHEMA_VERSION_V2
        || probe.schema_version == EVIDENCE_SCHEMA_VERSION_V3
    {
        let envelope = Json::<EvidenceEnvelopeV2>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        Ok(envelope.outcome.status)
    } else if probe.schema_version == PROGRAM_EVIDENCE_SCHEMA_VERSION {
        let envelope = Json::<ProgramEvidenceEnvelope>::decode_from_bytes(envelope_bytes)
            .map_err(|error| EvidenceError::InvalidEnvelope(error.to_string()))?
            .0;
        Ok(envelope.outcome.status)
    } else {
        invalid(format!(
            "unsupported declared schema_version {:?}",
            probe.schema_version
        ))
    }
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
    use super::{
        declared_outcome_status, hash_record, request_advisory_key, validate_declared_envelope,
        validate_envelope,
    };

    const DIGEST_A: &str =
        "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DIGEST_B: &str =
        "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// A minimal valid v1 envelope builder for the coded-invariant tests.
    fn v1_envelope(request_type: &str, stages: &str, extra: &str) -> Vec<u8> {
        format!(
            r#"{{"schema_version":"evidence-envelope.v1","request_id":"01900000-0000-7000-8000-000000000002","request_type":"{request_type}","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{stages}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},{extra}"outcome":{{"status":"pending"}}}}"#
        )
        .into_bytes()
    }

    fn v1_stage(name: &str, stage_suffix: &str, accountable: &str, artifact: &str) -> String {
        format!(
            r#"{{"stage_id":"01900000-0000-7000-8000-000000{stage_suffix}","name":"{name}","kind":"probabilistic","actor":{{"performer":{{"kind":"model","id":"route:standard"}},"accountable":"{accountable}"}},"verdict_kind":"pass-fail","verdict":"pass","started_at":"2026-11-20T16:00:00Z","ended_at":"2026-11-20T16:01:00Z","attempts":1,"artifacts":["{artifact}"],"model_invocations":[{{"provider":"example","model":"m","input_tokens":1,"output_tokens":1,"cost_usd":0.0,"accounting":"gateway-metered"}}]}}"#
        )
    }

    fn approval(approver: &str, approved_digest: &str) -> String {
        format!(
            r#""approvals":[{{"gate":"happy-gate","approver":"{approver}","approved_digest":"{approved_digest}","granted_at":"2026-11-20T16:05:00Z"}}],"#
        )
    }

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

    #[test]
    fn dispatch_routes_by_declared_version_never_by_guessing() {
        // A valid v0 envelope validates as v0 through the dispatcher — even
        // one that would violate v1 (decisions.approvals, dropped stage
        // vocabulary are v0-legal), because dispatch follows the declared
        // version rather than structural inference.
        let v0_with_v1_violations = br#"{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"decisions":{"approvals":[{"approver":"mario","surface":"plan-approval","at":"2026-11-20T16:05:00Z"}]},"outcome":{"status":"pending"}}"#;
        assert_eq!(
            validate_declared_envelope(v0_with_v1_violations).unwrap(),
            "01900000-0000-7000-8000-000000000001"
        );

        // A valid v1 envelope exercising the new fields validates as v1.
        let v1 = v1_envelope(
            "execute",
            &v1_stage("code", "000001", "factory/coder", DIGEST_A),
            &format!(
                r#"{}"pull_request":{{"repo":"example/app","number":1,"url":"recorded as plain text"}},"#,
                approval("mario", DIGEST_A)
            ),
        );
        assert_eq!(
            validate_declared_envelope(&v1).unwrap(),
            "01900000-0000-7000-8000-000000000002"
        );
    }

    #[test]
    fn dispatch_rejects_missing_malformed_and_unsupported_versions() {
        assert!(validate_declared_envelope(b"not json").is_err());
        assert!(validate_declared_envelope(br#"{}"#).is_err());
        assert!(validate_declared_envelope(br#"{"schema_version":42}"#).is_err());
        assert!(
            validate_declared_envelope(br#"{"schema_version":"evidence-envelope.v3"}"#).is_err()
        );
        // Declared v1 or v2 whose body is not a document of that version is
        // rejected, not re-guessed as another version.
        assert!(
            validate_declared_envelope(br#"{"schema_version":"evidence-envelope.v1"}"#).is_err()
        );
        assert!(
            validate_declared_envelope(br#"{"schema_version":"evidence-envelope.v2"}"#).is_err()
        );
    }

    #[test]
    fn v1_duplicate_stage_id_is_rejected() {
        let stages = format!(
            "{},{}",
            v1_stage("code", "000001", "factory/coder", DIGEST_A),
            v1_stage("review", "000001", "factory/reviewer", DIGEST_B)
        );
        assert!(validate_declared_envelope(&v1_envelope("execute", &stages, "")).is_err());

        let distinct = format!(
            "{},{}",
            v1_stage("code", "000001", "factory/coder", DIGEST_A),
            v1_stage("review", "000002", "factory/reviewer", DIGEST_B)
        );
        assert!(validate_declared_envelope(&v1_envelope("execute", &distinct, "")).is_ok());
    }

    #[test]
    fn v1_producers_never_approve_their_own_output() {
        let stage = v1_stage("code", "000001", "factory/coder", DIGEST_A);

        // The accountable producer of the approved digest approves it: rejected.
        let self_approved = v1_envelope("execute", &stage, &approval("factory/coder", DIGEST_A));
        assert!(validate_declared_envelope(&self_approved).is_err());

        // An independent approver of the same digest: accepted.
        let independent = v1_envelope("execute", &stage, &approval("mario", DIGEST_A));
        assert!(validate_declared_envelope(&independent).is_ok());

        // The producer approving a digest its stage did NOT produce: accepted.
        let other_digest = v1_envelope("execute", &stage, &approval("factory/coder", DIGEST_B));
        assert!(validate_declared_envelope(&other_digest).is_ok());

        // A deterministic stage has no actor, so it can never match — a
        // deterministic artifact's digest is approvable by anyone (intended).
        let deterministic_stage = format!(
            r#"{{"stage_id":"01900000-0000-7000-8000-000000000001","name":"context-snapshot","kind":"deterministic","verdict_kind":"pass-fail","verdict":"pass","started_at":"2026-11-20T16:00:00Z","ended_at":"2026-11-20T16:01:00Z","attempts":1,"artifacts":["{DIGEST_A}"]}}"#
        );
        let deterministic = v1_envelope(
            "execute",
            &deterministic_stage,
            &approval("mario", DIGEST_A),
        );
        assert!(validate_declared_envelope(&deterministic).is_ok());
    }

    #[test]
    fn v1_execution_scope_is_rejected_on_plan_envelopes() {
        // Execution stage name on a plan envelope: rejected.
        let code_stage = v1_stage("code", "000001", "factory/coder", DIGEST_A);
        assert!(validate_declared_envelope(&v1_envelope("plan", &code_stage, "")).is_err());

        // Planning stage name on a plan envelope: accepted ('tickets' included).
        let tickets_stage = v1_stage("tickets", "000001", "factory/planner", DIGEST_A);
        assert!(validate_declared_envelope(&v1_envelope("plan", &tickets_stage, "")).is_ok());

        // pull_request on a plan envelope: rejected; on execute: accepted.
        let pull_request =
            r#""pull_request":{"repo":"example/app","number":1,"url":"recorded as plain text"},"#;
        assert!(
            validate_declared_envelope(&v1_envelope("plan", &tickets_stage, pull_request)).is_err()
        );
        let critique_stage = v1_stage("critique", "000001", "factory/critic", DIGEST_A);
        assert!(
            validate_declared_envelope(&v1_envelope("execute", &critique_stage, pull_request))
                .is_ok()
        );
    }

    #[test]
    fn v1_rejects_malformed_principals_and_digests() {
        // Non-canonical accountable principal (uppercase).
        let bad_principal = v1_stage("code", "000001", "Factory/Coder", DIGEST_A);
        assert!(validate_declared_envelope(&v1_envelope("execute", &bad_principal, "")).is_err());

        // Arbitrary-string artifact reference (v0-legal, v1-rejected).
        let bad_artifact = v1_stage("code", "000001", "factory/coder", "artifact:review");
        assert!(validate_declared_envelope(&v1_envelope("execute", &bad_artifact, "")).is_err());

        let good_stage = v1_stage("code", "000001", "factory/coder", DIGEST_A);
        // Non-canonical approver principal.
        assert!(
            validate_declared_envelope(&v1_envelope(
                "execute",
                &good_stage,
                &approval("Mario!", DIGEST_A)
            ))
            .is_err()
        );
        // Non-digest approved_digest.
        assert!(
            validate_declared_envelope(&v1_envelope(
                "execute",
                &good_stage,
                &approval("mario", "plan-v2")
            ))
            .is_err()
        );
    }

    #[test]
    fn v1_probabilistic_stage_requires_actor() {
        let no_actor = format!(
            r#"{{"stage_id":"01900000-0000-7000-8000-000000000001","name":"code","kind":"probabilistic","verdict_kind":"pass-fail","verdict":"pass","started_at":"2026-11-20T16:00:00Z","ended_at":"2026-11-20T16:01:00Z","attempts":1,"artifacts":["{DIGEST_A}"],"model_invocations":[{{"provider":"example","model":"m","input_tokens":1,"output_tokens":1,"cost_usd":0.0,"accounting":"gateway-metered"}}]}}"#
        );
        assert!(validate_declared_envelope(&v1_envelope("execute", &no_actor, "")).is_err());
    }

    #[test]
    fn v1_pull_request_bounds_are_enforced() {
        let stage = v1_stage("code", "000001", "factory/coder", DIGEST_A);
        for pull_request in [
            r#""pull_request":{"repo":"example/app","number":0,"url":"x"},"#,
            r#""pull_request":{"repo":"example/app","number":1,"url":""},"#,
            r#""pull_request":{"repo":"","number":1,"url":"x"},"#,
        ] {
            assert!(
                validate_declared_envelope(&v1_envelope("execute", &stage, pull_request)).is_err()
            );
        }
    }

    #[test]
    fn v1_escalation_and_disposition_are_enforced() {
        let stage = v1_stage("critique", "000001", "factory/critic", DIGEST_A);
        let escalated = |escalation: &str| -> Vec<u8> {
            format!(
                r#"{{"schema_version":"evidence-envelope.v1","request_id":"01900000-0000-7000-8000-000000000002","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[{stage}],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{{"status":"escalated"{escalation}}}}}"#
            )
            .into_bytes()
        };

        // Escalated without a diagnosis: rejected.
        assert!(validate_declared_envelope(&escalated("")).is_err());

        // Full diagnosis with a well-formed disposition: accepted.
        let disposition = format!(
            r#","escalation":{{"gate":"critique","iterations":3,"defects":["d"],"disposition":{{"text":"reject by default","author":"mario","ruling":"reject","defect_digests":["{DIGEST_A}"]}}}}"#
        );
        assert!(validate_declared_envelope(&escalated(&disposition)).is_ok());

        // Disposition with a non-canonical author: rejected.
        let bad_author = format!(
            r#","escalation":{{"gate":"critique","iterations":3,"defects":["d"],"disposition":{{"text":"t","author":"The Architect","ruling":"reject","defect_digests":["{DIGEST_A}"]}}}}"#
        );
        assert!(validate_declared_envelope(&escalated(&bad_author)).is_err());

        // Disposition with a non-digest defect reference: rejected.
        let bad_digest = r#","escalation":{"gate":"critique","iterations":3,"defects":["d"],"disposition":{"text":"t","author":"mario","ruling":"reject","defect_digests":["defect-1"]}}"#;
        assert!(validate_declared_envelope(&escalated(bad_digest)).is_err());
    }

    /// A minimal v2 disposition-resolution envelope builder: `outcome` is
    /// supplied whole so every disposition conditional can be exercised.
    fn v2_envelope(outcome: &str) -> Vec<u8> {
        format!(
            r#"{{"schema_version":"evidence-envelope.v2","request_id":"01900000-0000-7000-8000-000000000002","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"outcome":{outcome}}}"#
        )
        .into_bytes()
    }

    fn v2_disposition(seq: u64, record_hash: &str) -> String {
        format!(
            r#"{{"artifact_digest":"{DIGEST_A}","author":"mario","resolves_evidence_seq":{seq},"resolves_record_hash":"{record_hash}"}}"#
        )
    }

    const RECORD_HASH: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    #[test]
    fn v2_accepts_both_disposition_resolution_shapes() {
        let accepted = v2_envelope(&format!(
            r#"{{"status":"accepted","acceptance_basis":["human-verdict"],"disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        ));
        assert_eq!(
            validate_declared_envelope(&accepted).unwrap(),
            "01900000-0000-7000-8000-000000000002"
        );

        let rejected = v2_envelope(&format!(
            r#"{{"status":"rejected","disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        ));
        assert!(validate_declared_envelope(&rejected).is_ok());
    }

    #[test]
    fn v2_disposition_is_valid_only_on_accepted_or_rejected_outcomes() {
        for status in ["pending", "abandoned"] {
            let envelope = v2_envelope(&format!(
                r#"{{"status":"{status}","disposition":{}}}"#,
                v2_disposition(7, RECORD_HASH)
            ));
            assert!(validate_declared_envelope(&envelope).is_err(), "{status}");
        }
        // Escalated with disposition: rejected (and a resolution record can
        // never carry outcome.escalation — the v1 exactly-when-escalated
        // rule plus the explicit v2 check both fail it closed).
        let escalated = v2_envelope(&format!(
            r#"{{"status":"escalated","escalation":{{"gate":"critique","iterations":3,"defects":["d"]}},"disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        ));
        assert!(validate_declared_envelope(&escalated).is_err());
    }

    #[test]
    fn v2_human_verdict_claims_are_enforced() {
        // Accepted without any basis.
        let no_basis = v2_envelope(&format!(
            r#"{{"status":"accepted","disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        ));
        assert!(validate_declared_envelope(&no_basis).is_err());
        // Accepted with a basis that omits the human verdict.
        let wrong_basis = v2_envelope(&format!(
            r#"{{"status":"accepted","acceptance_basis":["ci-green"],"disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        ));
        assert!(validate_declared_envelope(&wrong_basis).is_err());
        // Rejected claiming the human verdict.
        let rejected_claiming = v2_envelope(&format!(
            r#"{{"status":"rejected","acceptance_basis":["human-verdict"],"disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        ));
        assert!(validate_declared_envelope(&rejected_claiming).is_err());
    }

    #[test]
    fn v2_disposition_field_shapes_are_enforced() {
        let with_disposition = |disposition: &str| -> Vec<u8> {
            v2_envelope(&format!(
                r#"{{"status":"accepted","acceptance_basis":["human-verdict"],"disposition":{disposition}}}"#
            ))
        };
        // Non-digest artifact reference.
        let bad_digest = format!(
            r#"{{"artifact_digest":"plan-v2","author":"mario","resolves_evidence_seq":7,"resolves_record_hash":"{RECORD_HASH}"}}"#
        );
        assert!(validate_declared_envelope(&with_disposition(&bad_digest)).is_err());
        // Non-canonical author.
        let bad_author = format!(
            r#"{{"artifact_digest":"{DIGEST_A}","author":"The Architect","resolves_evidence_seq":7,"resolves_record_hash":"{RECORD_HASH}"}}"#
        );
        assert!(validate_declared_envelope(&with_disposition(&bad_author)).is_err());
        // Sequence zero.
        assert!(
            validate_declared_envelope(&with_disposition(&v2_disposition(0, RECORD_HASH))).is_err()
        );
        // Record hash: wrong length, uppercase, and sha256:-prefixed.
        for bad_hash in [
            &"c".repeat(63),
            &"C".repeat(64),
            &format!("sha256:{}", "c".repeat(64)),
        ] {
            assert!(
                validate_declared_envelope(&with_disposition(&v2_disposition(7, bad_hash)))
                    .is_err(),
                "{bad_hash}"
            );
        }
        // Unknown field (typed decode is closed).
        let unknown_field = format!(
            r#"{{"artifact_digest":"{DIGEST_A}","author":"mario","resolves_evidence_seq":7,"resolves_record_hash":"{RECORD_HASH}","ruling":"approve"}}"#
        );
        assert!(validate_declared_envelope(&with_disposition(&unknown_field)).is_err());
    }

    #[test]
    fn v2_without_disposition_behaves_like_v1_and_v1_never_carries_disposition() {
        // v2 is additive: a pending v2 record with no disposition is valid.
        assert!(validate_declared_envelope(&v2_envelope(r#"{"status":"pending"}"#)).is_ok());
        // v1 stays frozen: the closed v1 typed model rejects a disposition.
        let v1_with_disposition = String::from_utf8(v2_envelope(&format!(
            r#"{{"status":"accepted","acceptance_basis":["human-verdict"],"disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        )))
        .unwrap()
        .replace("evidence-envelope.v2", "evidence-envelope.v1")
        .into_bytes();
        assert!(validate_declared_envelope(&v1_with_disposition).is_err());
    }

    /// A v2 envelope carrying a `consumptions` array (E2-18 narration).
    fn v2_consumptions_envelope(consumptions: &str) -> Vec<u8> {
        format!(
            r#"{{"schema_version":"evidence-envelope.v2","request_id":"01900000-0000-7000-8000-000000000002","request_type":"plan","provenance":{{"workflow_version":"test","policy_version":"test"}},"stages":[],"policy":{{"risk_tier":"T0","decisions":[]}},"economics":{{"model_cost_usd":0.0,"budget_utilization":0.0}},"consumptions":{consumptions},"outcome":{{"status":"pending"}}}}"#
        )
        .into_bytes()
    }

    fn consumption(approval_id: &str, gate: &str, digest: &str, consumer_key: &str) -> String {
        format!(
            r#"{{"approval_id":"{approval_id}","gate":"{gate}","approved_digest":"{digest}","consumer_key":"{consumer_key}","consumed_at":"2026-11-22T20:00:00Z"}}"#
        )
    }

    const APPROVAL_A: &str = "01900000-0000-7000-8000-00000000c0a1";
    const APPROVAL_B: &str = "01900000-0000-7000-8000-00000000c0a2";

    #[test]
    fn v2_consumption_entries_validate_shape_and_identity_rules() {
        let key = "01900000-0000-7000-8000-000000000002/code/1";
        // One well-formed entry, an empty array, and two distinct
        // approvals: all valid.
        let one = consumption(APPROVAL_A, "plan-approval", DIGEST_A, key);
        assert!(validate_declared_envelope(&v2_consumptions_envelope(&format!("[{one}]"))).is_ok());
        assert!(validate_declared_envelope(&v2_consumptions_envelope("[]")).is_ok());
        let two = format!(
            "[{one},{}]",
            consumption(APPROVAL_B, "plan-approval", DIGEST_B, key)
        );
        assert!(validate_declared_envelope(&v2_consumptions_envelope(&two)).is_ok());

        // approval_id must be UUIDv7.
        let non_v7 = consumption(
            "550e8400-e29b-41d4-a716-446655440000",
            "plan-approval",
            DIGEST_A,
            key,
        );
        assert!(
            validate_declared_envelope(&v2_consumptions_envelope(&format!("[{non_v7}]"))).is_err()
        );
        // Gate and consumer key must be non-empty.
        let empty_gate = consumption(APPROVAL_A, "", DIGEST_A, key);
        assert!(
            validate_declared_envelope(&v2_consumptions_envelope(&format!("[{empty_gate}]")))
                .is_err()
        );
        let empty_key = consumption(APPROVAL_A, "plan-approval", DIGEST_A, "");
        assert!(
            validate_declared_envelope(&v2_consumptions_envelope(&format!("[{empty_key}]")))
                .is_err()
        );
        // The approved digest must use the canonical form.
        let bad_digest = consumption(APPROVAL_A, "plan-approval", "plan-v2", key);
        assert!(
            validate_declared_envelope(&v2_consumptions_envelope(&format!("[{bad_digest}]")))
                .is_err()
        );
        // approval_id is the immutable consumption-event identity: it is
        // never repeated within one envelope, even with identical fields.
        let duplicated = format!("[{one},{one}]");
        assert!(validate_declared_envelope(&v2_consumptions_envelope(&duplicated)).is_err());
    }

    #[test]
    fn v1_never_carries_consumptions_and_unknown_entry_fields_are_rejected() {
        let key = "01900000-0000-7000-8000-000000000002/code/1";
        let one = consumption(APPROVAL_A, "plan-approval", DIGEST_A, key);
        // v1 stays frozen: the closed v1 typed model rejects consumptions.
        let v1_with_consumptions = String::from_utf8(v2_consumptions_envelope(&format!("[{one}]")))
            .unwrap()
            .replace("evidence-envelope.v2", "evidence-envelope.v1")
            .into_bytes();
        assert!(validate_declared_envelope(&v1_with_consumptions).is_err());
        // An entry with an unknown field is rejected (closed typed model).
        let unknown_field = format!(
            r#"[{{"approval_id":"{APPROVAL_A}","gate":"plan-approval","approved_digest":"{DIGEST_A}","consumer_key":"{key}","consumed_at":"2026-11-22T20:00:00Z","approver":"mario"}}]"#
        );
        assert!(validate_declared_envelope(&v2_consumptions_envelope(&unknown_field)).is_err());
    }

    #[test]
    fn narration_envelope_carries_forward_and_narrates_only_the_consumption() {
        let entry = contracts::EvidenceConsumptionV2 {
            approval_id: APPROVAL_A.parse().unwrap(),
            gate: "plan-approval".to_owned(),
            approved_digest: DIGEST_A.to_owned(),
            consumer_key: "01900000-0000-7000-8000-000000000002/code/1".to_owned(),
            consumed_at: "2026-11-22T20:00:00Z".parse().unwrap(),
        };
        // Derivation works from any declared version; the result is a valid
        // v2 record with empty stages, a pending outcome, and exactly the
        // narrated entry.
        let latest = v1_envelope(
            "plan",
            &v1_stage("architect", "000001", "planner", DIGEST_A),
            &approval("mario", DIGEST_A),
        );
        let narration = super::narration_envelope(&latest, &entry).unwrap();
        assert_eq!(narration.schema_version, "evidence-envelope.v2");
        assert!(narration.stages.is_empty());
        assert_eq!(narration.approvals, None);
        assert_eq!(narration.outcome.status, contracts::OutcomeStatus::Pending);
        assert_eq!(narration.consumptions, Some(vec![entry.clone()]));
        let bytes = serde_json::to_vec(&narration).unwrap();
        assert_eq!(
            validate_declared_envelope(&bytes).unwrap(),
            "01900000-0000-7000-8000-000000000002"
        );
        // An unsupported declared version in the latest record fails closed.
        assert!(
            super::narration_envelope(br#"{"schema_version":"evidence-envelope.v3"}"#, &entry)
                .is_err()
        );
    }

    #[test]
    fn declared_outcome_status_reads_all_three_versions_and_never_guesses() {
        let v0 = br#"{"schema_version":"evidence-envelope.v0","request_id":"01900000-0000-7000-8000-000000000001","provenance":{"workflow_version":"test","policy_version":"test"},"stages":[],"policy":{"risk_tier":"T0","decisions":[]},"economics":{"model_cost_usd":0.0,"budget_utilization":0.0},"outcome":{"status":"pending"}}"#;
        assert_eq!(
            declared_outcome_status(v0).unwrap(),
            contracts::OutcomeStatus::Pending
        );
        assert_eq!(
            declared_outcome_status(&v1_envelope("plan", "", "")).unwrap(),
            contracts::OutcomeStatus::Pending
        );
        let v2 = v2_envelope(&format!(
            r#"{{"status":"accepted","acceptance_basis":["human-verdict"],"disposition":{}}}"#,
            v2_disposition(7, RECORD_HASH)
        ));
        assert_eq!(
            declared_outcome_status(&v2).unwrap(),
            contracts::OutcomeStatus::Accepted
        );
        assert!(declared_outcome_status(br#"{"schema_version":"evidence-envelope.v3"}"#).is_err());
    }

    #[test]
    fn request_advisory_key_is_deterministic_over_the_uuid_prefix() {
        let uuid_bytes: [u8; 16] = [
            0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x02,
        ];
        assert_eq!(
            request_advisory_key(&uuid_bytes),
            i64::from_be_bytes([0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00])
        );
        assert_eq!(
            request_advisory_key(&uuid_bytes),
            request_advisory_key(&uuid_bytes)
        );
    }
}
