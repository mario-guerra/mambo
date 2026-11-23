//! Credential lifecycle around one publication: mint exactly one
//! short-lived downscoped installation token, record the immutable mint
//! row before the token reaches any consumer, and always finalize with a
//! revocation outcome — a clean revocation timestamp or a typed
//! revocation-failure exception (SALSA-2-13 FR; ticket N9.2/N10).

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::api::{GitHubApi, GitHubError, SecretToken};
use crate::persistence::{CredentialLedger, GhStoreError, REVOCATION_EXCEPTION_PREFIX};

/// The downscoped permission set recorded on every mint row; must mirror
/// the mint request body in `api.rs`.
pub const MINT_PERMISSIONS_JSON: &str = r#"{"contents":"write","pull_requests":"write"}"#;

/// The crash bound on token validity (ticket N9.2): a token whose expiry
/// plus this grace has passed without a recorded revocation is a defect,
/// not an in-flight publication.
pub const TOKEN_EXPIRY_GRACE_SECONDS: i64 = 300;

/// A minted token together with its already-persisted audit row.
pub struct MintedCredential {
    pub mint_id: Uuid,
    pub token: SecretToken,
    pub expires_at: DateTime<Utc>,
}

/// Failures of the mint step.
#[derive(Debug)]
pub enum MintError {
    GitHub(GitHubError),
    /// The token was minted but its audit row could not be persisted; a
    /// best-effort immediate revocation was attempted (`revoked` reports
    /// whether it succeeded). No unaudited token is ever returned.
    Unaudited {
        store: GhStoreError,
        revoked: bool,
    },
}

impl std::fmt::Display for MintError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::GitHub(error) => write!(formatter, "credential mint failed: {error}"),
            Self::Unaudited { store, revoked } => write!(
                formatter,
                "credential mint audit row failed ({store}); immediate revocation {}",
                if *revoked { "succeeded" } else { "FAILED" }
            ),
        }
    }
}

impl std::error::Error for MintError {}

/// Mints one installation token and persists its immutable mint row
/// before returning. A token whose audit row cannot be written is revoked
/// on the spot and never returned.
pub async fn mint_credential(
    api: &dyn GitHubApi,
    ledger: &CredentialLedger,
    request_id: Uuid,
    installation_id: u64,
    repository: &str,
) -> Result<MintedCredential, MintError> {
    let minted = api
        .mint_installation_token()
        .await
        .map_err(MintError::GitHub)?;
    let minted_at = Utc::now();
    match ledger
        .insert_mint(
            request_id,
            installation_id as i64,
            repository,
            MINT_PERMISSIONS_JSON,
            minted_at,
            minted.expires_at,
        )
        .await
    {
        Ok(mint_id) => Ok(MintedCredential {
            mint_id,
            token: minted.token,
            expires_at: minted.expires_at,
        }),
        Err(store) => {
            let revoked = api.revoke_installation_token(&minted.token).await.is_ok();
            Err(MintError::Unaudited { store, revoked })
        }
    }
}

/// How finalization ended. `Failed` is a security event: the caller must
/// exit non-success and the defect stays visible in `salsa check
/// consistency` until an operator disposition (N10/N10a).
#[derive(Debug)]
pub enum RevocationOutcome {
    Revoked,
    Failed { mint_id: Uuid, exception: String },
}

/// Revokes the token and records the immutable outcome row. Revocation
/// failures are represented exactly as the ticket demands: a typed
/// exception on the audit row — never an evidence-envelope entry.
pub async fn finalize_credential(
    api: &dyn GitHubApi,
    ledger: &CredentialLedger,
    mint_id: Uuid,
    token: &SecretToken,
) -> Result<RevocationOutcome, GhStoreError> {
    match api.revoke_installation_token(token).await {
        Ok(()) => {
            ledger.record_revoked(mint_id, Utc::now()).await?;
            Ok(RevocationOutcome::Revoked)
        }
        Err(error) => {
            let category = match &error {
                GitHubError::Transport { .. } => "transport",
                GitHubError::Status { .. } => "platform-rejection",
                GitHubError::Protocol { .. } => "protocol",
                GitHubError::Jwt(_) => "jwt",
            };
            // `GitHubError` text is already token-redacted at the API
            // boundary; the exception row never carries token material.
            let exception = format!("{REVOCATION_EXCEPTION_PREFIX}{category}: {error}");
            ledger
                .record_revocation_exception(mint_id, &exception)
                .await?;
            Ok(RevocationOutcome::Failed { mint_id, exception })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mint_permissions_json_matches_the_downscoped_set() {
        let value: serde_json::Value = serde_json::from_str(MINT_PERMISSIONS_JSON).unwrap();
        assert_eq!(
            value,
            serde_json::json!({"contents": "write", "pull_requests": "write"})
        );
    }
}
