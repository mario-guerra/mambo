//! Approval state machine: `reserved → consumed | revoked`.
//!
//! One row per approval; both transitions are a single-row atomic
//! compare-and-swap (`UPDATE … WHERE state = 'reserved'`), so revocation
//! and consumption can never both win. `consume` is digest-asserting
//! (defect 8): the caller states the digest it is about to act on and the
//! CAS predicate includes `approved_digest`, so an approval can only ever
//! be consumed against the exact digest it binds. `consume` is also an
//! idempotent handler in the defect-2 sense: replaying a committed
//! consumption with the same `consumer_key` and the same digest returns
//! the committed row instead of acting twice; a replay with a different
//! digest fails closed. There is no other write path to the table.

use std::{error::Error as StdError, fmt, str::FromStr};

use identity::{Action, AuthorizationError, IdentityPolicy};
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

/// Sentinel stored in `consumer_key` when a reserved approval is revoked.
/// It satisfies the table CHECK; the `state` column stays authoritative.
pub const REVOKED_CONSUMER_KEY: &str = "revoked";

/// The lifecycle of one approval row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalState {
    Reserved,
    Consumed,
    Revoked,
}

impl ApprovalState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Consumed => "consumed",
            Self::Revoked => "revoked",
        }
    }

    fn parse(value: &str) -> Result<Self, ApprovalsError> {
        match value {
            "reserved" => Ok(Self::Reserved),
            "consumed" => Ok(Self::Consumed),
            "revoked" => Ok(Self::Revoked),
            other => Err(ApprovalsError::Corrupt(format!(
                "approval row has unknown state {other:?}"
            ))),
        }
    }
}

/// How a successful [`Approvals::consume`] call concluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsumeOutcome {
    /// This call performed the `reserved → consumed` transition.
    Consumed,
    /// The approval was already consumed by the same `consumer_key`
    /// against the same digest; the committed row is returned unchanged.
    Replayed,
}

/// The result of a successful digest-asserting consumption: the approval
/// row as committed plus whether this call transitioned it or replayed a
/// prior committed consumption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsumeResult {
    pub approval: ApprovalRow,
    pub outcome: ConsumeOutcome,
}

/// One approval row as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRow {
    pub approval_id: String,
    pub request_id: String,
    pub gate: String,
    pub approved_digest: String,
    pub approver: String,
    pub state: ApprovalState,
    pub consumer_key: Option<String>,
    pub state_changed_by: Option<String>,
}

/// Errors returned by [`Approvals`]. Lost CAS races fail closed naming the
/// exact recorded state.
#[derive(Debug)]
pub enum ApprovalsError {
    InvalidId(String),
    InvalidDigest(String),
    InvalidPrincipal(String),
    InvalidGate,
    InvalidConsumerKey(String),
    NotFound(String),
    AlreadyConsumed {
        consumer_key: String,
    },
    AlreadyRevoked {
        by: String,
    },
    DigestMismatch {
        approved_digest: String,
        asserted_digest: String,
    },
    /// The identity policy refused the principal/action pair (SALSA-2-06).
    /// Raised before any write; a denied call leaves the table unchanged.
    Denied {
        principal: String,
        action: Action,
        rule: &'static str,
    },
    Corrupt(String),
    Database(sqlx::Error),
}

impl fmt::Display for ApprovalsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId(value) => write!(formatter, "invalid approval UUID: {value}"),
            Self::InvalidDigest(value) => write!(
                formatter,
                "invalid approved digest (expected sha256: + 64 lowercase hex): {value}"
            ),
            Self::InvalidPrincipal(value) => write!(
                formatter,
                "invalid principal (expected v1 canonical form): {value}"
            ),
            Self::InvalidGate => formatter.write_str("gate must not be empty"),
            Self::InvalidConsumerKey(value) => {
                write!(formatter, "invalid consumer key: {value:?}")
            }
            Self::NotFound(approval_id) => {
                write!(formatter, "approval not found: {approval_id}")
            }
            Self::AlreadyConsumed { consumer_key } => write!(
                formatter,
                "approval is already consumed with consumer key {consumer_key}"
            ),
            Self::AlreadyRevoked { by } => {
                write!(formatter, "approval is already revoked by {by}")
            }
            Self::DigestMismatch {
                approved_digest,
                asserted_digest,
            } => write!(
                formatter,
                "digest mismatch: approval binds {approved_digest} but the \
                 consumer asserted {asserted_digest}"
            ),
            // One source of truth for the denial text (including the
            // operator remedy naming the identity roster): the identity
            // crate's own Display.
            Self::Denied {
                principal,
                action,
                rule,
            } => AuthorizationError::Denied {
                principal: principal.clone(),
                action: *action,
                rule,
            }
            .fmt(formatter),
            Self::Corrupt(message) => formatter.write_str(message),
            Self::Database(error) => error.fmt(formatter),
        }
    }
}

impl StdError for ApprovalsError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Self::Database(error) => Some(error),
            _ => None,
        }
    }
}

impl From<sqlx::Error> for ApprovalsError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

impl From<AuthorizationError> for ApprovalsError {
    fn from(error: AuthorizationError) -> Self {
        let AuthorizationError::Denied {
            principal,
            action,
            rule,
        } = error;
        Self::Denied {
            principal,
            action,
            rule,
        }
    }
}

/// The rule name when a reserve call names an action that can never mint
/// an approval row (only `approve` and `resolve-escalation` grant).
pub const RULE_ACTION_NOT_RESERVABLE: &str = "action_not_reservable";

/// Access to the approval state machine through the runtime writer pool.
#[derive(Clone)]
pub struct Approvals {
    pool: PgPool,
}

impl Approvals {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Inserts a new `reserved` approval bound to `approved_digest` and
    /// returns the generated UUIDv7 `approval_id`.
    ///
    /// Identity enforcement (SALSA-2-06): the caller names the `action` it
    /// is exercising (`approve` for an ordinary grant, `resolve-escalation`
    /// for a disposition-driven grant; nothing else can mint an approval
    /// row) and the `policy` must grant it to `approver`. Denials are
    /// raised before the insert, so a refused reserve writes nothing.
    pub async fn reserve(
        &self,
        policy: &IdentityPolicy,
        action: Action,
        request_id: &str,
        gate: &str,
        approved_digest: &str,
        approver: &str,
    ) -> Result<String, ApprovalsError> {
        let request_id = parse_uuid(request_id)?;
        if gate.is_empty() {
            return Err(ApprovalsError::InvalidGate);
        }
        if !is_digest(approved_digest) {
            return Err(ApprovalsError::InvalidDigest(approved_digest.to_owned()));
        }
        if !is_principal(approver) {
            return Err(ApprovalsError::InvalidPrincipal(approver.to_owned()));
        }
        if !matches!(action, Action::Approve | Action::ResolveEscalation) {
            return Err(ApprovalsError::Denied {
                principal: approver.to_owned(),
                action,
                rule: RULE_ACTION_NOT_RESERVABLE,
            });
        }
        policy.require(approver, action)?;
        let approval_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO approvals (approval_id, request_id, gate, approved_digest, approver) \
             VALUES ($1::uuid, $2::uuid, $3, $4, $5)",
        )
        .bind(approval_id.to_string())
        .bind(request_id.to_string())
        .bind(gate)
        .bind(approved_digest)
        .bind(approver)
        .execute(&self.pool)
        .await?;
        Ok(approval_id.to_string())
    }

    /// Atomically consumes a reserved approval against an asserted digest
    /// (defect 8: consumption is digest-asserting). `consumer_key` is the
    /// caller's durable-step identity (`<request_id>/<stage>/<attempt>`,
    /// see [`consumer_key`]); `asserted_digest` is the exact digest the
    /// consumer is about to act on and participates in the CAS predicate,
    /// so the transition can only commit when it equals the row's
    /// `approved_digest`. Replaying a committed consumption with the same
    /// key and the same digest returns the committed row with
    /// [`ConsumeOutcome::Replayed`]; a replay or attempt with a different
    /// digest fails closed with [`ApprovalsError::DigestMismatch`]; any
    /// other lost race fails closed naming the recorded state.
    pub async fn consume(
        &self,
        approval_id: &str,
        key: &str,
        asserted_digest: &str,
    ) -> Result<ConsumeResult, ApprovalsError> {
        let approval_id = parse_uuid(approval_id)?;
        if key.is_empty() || key == REVOKED_CONSUMER_KEY {
            return Err(ApprovalsError::InvalidConsumerKey(key.to_owned()));
        }
        if !is_digest(asserted_digest) {
            return Err(ApprovalsError::InvalidDigest(asserted_digest.to_owned()));
        }
        let updated = sqlx::query(
            "UPDATE approvals SET state = 'consumed', consumer_key = $2, \
             state_changed_by = $2, state_changed_at = now() \
             WHERE approval_id = $1::uuid AND state = 'reserved' \
             AND approved_digest = $3 \
             RETURNING approval_id::text, request_id::text, gate, approved_digest, \
             approver, state, consumer_key, state_changed_by",
        )
        .bind(approval_id.to_string())
        .bind(key)
        .bind(asserted_digest)
        .fetch_optional(&self.pool)
        .await?;
        if let Some(row) = updated {
            return Ok(ConsumeResult {
                approval: row_from_pg(row)?,
                outcome: ConsumeOutcome::Consumed,
            });
        }
        // Zero rows: the CAS lost (wrong state or wrong digest). Read the
        // row to classify exactly. Revocation is reported as such; for any
        // live row the digest verdict comes before replay detection so a
        // wrong-digest attempt is never softened into a replay.
        let row = self.require(&approval_id).await?;
        if row.state == ApprovalState::Revoked {
            return Err(lost_race(&row, ApprovalState::Revoked));
        }
        if row.approved_digest != asserted_digest {
            return Err(ApprovalsError::DigestMismatch {
                approved_digest: row.approved_digest,
                asserted_digest: asserted_digest.to_owned(),
            });
        }
        match row.state {
            ApprovalState::Consumed if row.consumer_key.as_deref() == Some(key) => {
                Ok(ConsumeResult {
                    approval: row,
                    outcome: ConsumeOutcome::Replayed,
                })
            }
            other => Err(lost_race(&row, other)),
        }
    }

    /// Atomically revokes a reserved approval. A lost race (already
    /// consumed or already revoked) fails closed naming the recorded state.
    ///
    /// Identity enforcement (SALSA-2-06): `by` must hold the `revoke`
    /// grant in `policy`. Denials are raised before the update, so a
    /// refused revoke leaves the row unchanged.
    pub async fn revoke(
        &self,
        policy: &IdentityPolicy,
        approval_id: &str,
        by: &str,
    ) -> Result<(), ApprovalsError> {
        let approval_id = parse_uuid(approval_id)?;
        if !is_principal(by) {
            return Err(ApprovalsError::InvalidPrincipal(by.to_owned()));
        }
        policy.require(by, Action::Revoke)?;
        let affected = sqlx::query(
            "UPDATE approvals SET state = 'revoked', state_changed_by = $2, \
             state_changed_at = now(), consumer_key = $3 \
             WHERE approval_id = $1::uuid AND state = 'reserved'",
        )
        .bind(approval_id.to_string())
        .bind(by)
        .bind(REVOKED_CONSUMER_KEY)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if affected == 1 {
            return Ok(());
        }
        let row = self.require(&approval_id).await?;
        Err(lost_race(&row, row.state))
    }

    /// Retrieves one approval row.
    pub async fn get(&self, approval_id: &str) -> Result<Option<ApprovalRow>, ApprovalsError> {
        let approval_id = parse_uuid(approval_id)?;
        let row = sqlx::query(SELECT_ROW)
            .bind(approval_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(row_from_pg).transpose()
    }

    /// Retrieves every approval row for a request, oldest first.
    pub async fn for_request(&self, request_id: &str) -> Result<Vec<ApprovalRow>, ApprovalsError> {
        let request_id = parse_uuid(request_id)?;
        let rows = sqlx::query(
            "SELECT approval_id::text, request_id::text, gate, approved_digest, approver, \
             state, consumer_key, state_changed_by \
             FROM approvals WHERE request_id = $1::uuid ORDER BY granted_at, approval_id",
        )
        .bind(request_id.to_string())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(row_from_pg).collect()
    }

    async fn require(&self, approval_id: &Uuid) -> Result<ApprovalRow, ApprovalsError> {
        let row = sqlx::query(SELECT_ROW)
            .bind(approval_id.to_string())
            .fetch_optional(&self.pool)
            .await?;
        row.map(row_from_pg)
            .transpose()?
            .ok_or_else(|| ApprovalsError::NotFound(approval_id.to_string()))
    }
}

const SELECT_ROW: &str = "SELECT approval_id::text, request_id::text, gate, approved_digest, \
     approver, state, consumer_key, state_changed_by \
     FROM approvals WHERE approval_id = $1::uuid";

fn lost_race(row: &ApprovalRow, state: ApprovalState) -> ApprovalsError {
    match state {
        ApprovalState::Consumed => ApprovalsError::AlreadyConsumed {
            consumer_key: row
                .consumer_key
                .clone()
                .unwrap_or_else(|| "unknown".to_owned()),
        },
        ApprovalState::Revoked => ApprovalsError::AlreadyRevoked {
            by: row
                .state_changed_by
                .clone()
                .unwrap_or_else(|| "unknown".to_owned()),
        },
        ApprovalState::Reserved => ApprovalsError::Corrupt(
            "approval row reads reserved after a failed state transition".to_owned(),
        ),
    }
}

fn row_from_pg(row: PgRow) -> Result<ApprovalRow, ApprovalsError> {
    let state: String = row.try_get("state")?;
    Ok(ApprovalRow {
        approval_id: row.try_get("approval_id")?,
        request_id: row.try_get("request_id")?,
        gate: row.try_get("gate")?,
        approved_digest: row.try_get("approved_digest")?,
        approver: row.try_get("approver")?,
        state: ApprovalState::parse(&state)?,
        consumer_key: row.try_get("consumer_key")?,
        state_changed_by: row.try_get("state_changed_by")?,
    })
}

fn parse_uuid(value: &str) -> Result<Uuid, ApprovalsError> {
    Uuid::from_str(value).map_err(|_| ApprovalsError::InvalidId(value.to_owned()))
}

/// Formats a durable-step consumer key: `<request_id>/<stage>/<attempt>`.
#[must_use]
pub fn consumer_key(request_id: &str, stage: &str, attempt: u64) -> String {
    format!("{request_id}/{stage}/{attempt}")
}

/// The canonical artifact digest form: `sha256:` + 64 lowercase hex.
#[must_use]
pub fn is_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

/// Canonical principal form `^[a-z0-9][a-z0-9-]*(/[a-z0-9][a-z0-9-]*)?$`,
/// byte equality only — mirrors the evidence-envelope.v1 `principal` shape.
/// Since SALSA-2-06 the implementation is owned by `crates/identity`; this
/// re-export keeps the existing call sites and tests stable.
#[must_use]
pub fn is_principal(value: &str) -> bool {
    identity::is_principal(value)
}

#[cfg(test)]
mod tests {
    use super::{consumer_key, is_digest, is_principal};

    #[test]
    fn consumer_key_is_the_durable_step_identity() {
        assert_eq!(
            consumer_key("01900000-0000-7000-8000-000000000001", "code", 2),
            "01900000-0000-7000-8000-000000000001/code/2"
        );
    }

    #[test]
    fn digest_form_requires_sha256_prefix_and_64_lowercase_hex() {
        assert!(is_digest(&format!("sha256:{}", "a".repeat(64))));
        assert!(!is_digest(&format!("sha256:{}", "A".repeat(64))));
        assert!(!is_digest(&format!("sha256:{}", "a".repeat(63))));
        assert!(!is_digest(&format!("sha512:{}", "a".repeat(64))));
        assert!(!is_digest("plan-v2"));
        assert!(!is_digest(""));
    }

    #[test]
    fn principal_form_matches_the_v1_canonical_pattern() {
        for valid in ["mario", "operator/mario", "a1-b2", "0x/0y-9"] {
            assert!(is_principal(valid), "{valid:?} should be valid");
        }
        for invalid in [
            "",
            "Mario",
            "-mario",
            "mario/",
            "/mario",
            "a/b/c",
            "user@example.com",
        ] {
            assert!(!is_principal(invalid), "{invalid:?} should be invalid");
        }
    }
}
