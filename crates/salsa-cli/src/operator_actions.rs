//! The operator-action audit record (MAMBO-5-09).
//!
//! Every write verb the MCP operator server exposes records every attempt
//! — accepted or refused — as a durable `operator_action_records` row:
//! who (the typed principal), what (the verb and an arguments digest),
//! and why it was allowed or refused. The evidence-envelope schemas are
//! frozen, so this audit trail lives in its own factory-owned, append-only
//! table (`crates/salsa-cli/migrations/0001_operator_actions.sql`) rather
//! than on the evidence chain. The same table backs the per-principal-class
//! ceilings: the agent daily acceptance budget counts accepted rows here.

use sha2::{Digest, Sha256};
use sqlx::{PgPool, Row};

/// The attempt outcome: the verb either executed or was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionOutcome {
    /// The verb was authorized and its effect completed.
    Accepted,
    /// The verb was refused (authorization, eligibility, or execution).
    Refused,
}

impl ActionOutcome {
    /// The outcome as its canonical column value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Refused => "refused",
        }
    }
}

/// One write attempt, ready to record.
#[derive(Debug, Clone)]
pub struct ActionAttempt<'a> {
    /// The typed principal that called the verb.
    pub principal: &'a str,
    /// The verb name, e.g. `kill_run`.
    pub verb: &'a str,
    /// The canonical digest of the verb arguments ([`arguments_digest`]).
    pub arguments_digest: &'a str,
    /// Whether the attempt was accepted or refused.
    pub outcome: ActionOutcome,
    /// Why: the refusal reason, or a short acceptance summary.
    pub reason: &'a str,
    /// The run the verb addressed, when it addresses one.
    pub request_id: Option<&'a str>,
}

/// The canonical `sha256:<hex>` digest of a verb's argument document:
/// serialized JSON hashed byte-for-byte. Callers pass the arguments with
/// any single-use confirm token already removed, so no secret — even
/// hashed — enters the audit trail.
#[must_use]
pub fn arguments_digest(arguments: &serde_json::Value) -> String {
    let bytes = serde_json::to_vec(arguments).unwrap_or_default();
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    format!("sha256:{:x}", hasher.finalize())
}

/// Records one attempt. Append-only: the writer role holds no privilege
/// to rewrite history, so a recorded refusal stays recorded.
pub async fn record_attempt(pool: &PgPool, attempt: &ActionAttempt<'_>) -> Result<(), String> {
    sqlx::query(
        "INSERT INTO operator_action_records \
         (principal, verb, arguments_digest, outcome, reason, request_id) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(attempt.principal)
    .bind(attempt.verb)
    .bind(attempt.arguments_digest)
    .bind(attempt.outcome.as_str())
    .bind(attempt.reason)
    .bind(attempt.request_id)
    .execute(pool)
    .await
    .map_err(|error| format!("recording the operator action failed: {error}"))?;
    Ok(())
}

/// How many attempts a principal had accepted for `verb` so far during the
/// current UTC day — the input to the agent daily-acceptance ceiling.
pub async fn accepted_today(pool: &PgPool, principal: &str, verb: &str) -> Result<i64, String> {
    let row = sqlx::query(
        "SELECT count(*) AS accepted FROM operator_action_records \
         WHERE principal = $1 AND verb = $2 AND outcome = 'accepted' \
         AND recorded_at >= date_trunc('day', now() AT TIME ZONE 'utc') AT TIME ZONE 'utc'",
    )
    .bind(principal)
    .bind(verb)
    .fetch_one(pool)
    .await
    .map_err(|error| format!("counting accepted operator actions failed: {error}"))?;
    Ok(row.get::<i64, _>("accepted"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn arguments_digest_is_canonical_sha256() {
        let digest = arguments_digest(&json!({"request_id": "abc"}));
        assert!(digest.starts_with("sha256:"));
        assert_eq!(digest.len(), "sha256:".len() + 64);
        // Deterministic: same document, same digest.
        assert_eq!(digest, arguments_digest(&json!({"request_id": "abc"})));
        // Sensitive to content.
        assert_ne!(digest, arguments_digest(&json!({"request_id": "abd"})));
    }

    #[test]
    fn outcome_strings_match_schema_check() {
        assert_eq!(ActionOutcome::Accepted.as_str(), "accepted");
        assert_eq!(ActionOutcome::Refused.as_str(), "refused");
    }
}
