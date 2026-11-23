//! The factory's GitHub boundary: short-lived installation-token minting
//! and the minimal REST surface publication needs, behind a trait so every
//! test runs against the house loopback scripted mock (SALSA-2-13 N6/N8).
//!
//! Tokens are memory-only [`SecretToken`]s: no `Debug`/`Display`/`Serialize`
//! leak path exists and every error string is redacted before it leaves
//! this module.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use chrono::{DateTime, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::Serialize;
use serde_json::{Value, json};

use crate::config::GitHubAppConfig;

/// An installation access token that must never be persisted or printed.
///
/// The wrapper deliberately implements no `Clone`, `Serialize`, or
/// `Display`, and its `Debug` form is a fixed redaction marker. The raw
/// value is reachable only through [`SecretToken::reveal`], whose call
/// sites are the audit surface for token handling.
pub struct SecretToken(String);

impl SecretToken {
    /// Wraps a freshly minted token value.
    pub fn new(value: String) -> Self {
        Self(value)
    }

    /// The raw token. Every call site hands the value either to GitHub
    /// (Authorization header) or to a child `git` process via a
    /// process-private environment variable — never to logs, errors,
    /// files, URLs, or argv.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SecretToken(<redacted>)")
    }
}

/// A minted installation token with its platform-reported expiry.
#[derive(Debug)]
pub struct MintedToken {
    pub token: SecretToken,
    pub expires_at: DateTime<Utc>,
}

/// The pull-request facts publication consumes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestFacts {
    pub number: u64,
    pub html_url: String,
    pub head_ref: String,
    pub head_sha: String,
    pub draft: bool,
    pub state: String,
}

/// An issue comment with its author login (adoption checks the configured
/// bot identity).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueComment {
    pub id: u64,
    pub body: String,
    pub author_login: String,
}

/// Typed, token-redacted failures of the GitHub boundary.
#[derive(Debug)]
pub enum GitHubError {
    /// App JWT construction failed (bad key material).
    Jwt(String),
    /// The request never produced an HTTP response.
    Transport {
        operation: &'static str,
        detail: String,
    },
    /// GitHub answered with a non-success status.
    Status {
        operation: &'static str,
        status: u16,
        detail: String,
    },
    /// The response arrived but did not have the promised shape.
    Protocol {
        operation: &'static str,
        detail: String,
    },
}

impl std::fmt::Display for GitHubError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Jwt(detail) => write!(formatter, "github app jwt failed: {detail}"),
            Self::Transport { operation, detail } => {
                write!(formatter, "github {operation} transport failed: {detail}")
            }
            Self::Status {
                operation,
                status,
                detail,
            } => write!(
                formatter,
                "github {operation} failed with HTTP {status}: {detail}"
            ),
            Self::Protocol { operation, detail } => {
                write!(formatter, "github {operation} response malformed: {detail}")
            }
        }
    }
}

impl std::error::Error for GitHubError {}

/// Boxed future alias: the house pattern for async traits without the
/// `async_trait` macro (see `model-gateway`'s store futures).
pub type ApiFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, GitHubError>> + Send + 'a>>;

/// The complete GitHub surface publication uses. Production is
/// [`HttpGitHubApi`]; tests script this trait or the loopback HTTP mock.
pub trait GitHubApi: Send + Sync {
    /// Mints a short-lived installation token downscoped to the sole
    /// target repository with `contents: write` + `pull_requests: write`.
    fn mint_installation_token(&self) -> ApiFuture<'_, MintedToken>;
    /// Revokes the installation token (`DELETE /installation/token`).
    fn revoke_installation_token<'a>(&'a self, token: &'a SecretToken) -> ApiFuture<'a, ()>;
    /// The target repository's default branch (draft-PR base).
    fn default_branch<'a>(&'a self, token: &'a SecretToken) -> ApiFuture<'a, String>;
    /// All pull requests whose head is `owner:head_ref`, any state.
    fn pull_requests_for_head<'a>(
        &'a self,
        token: &'a SecretToken,
        head_ref: &'a str,
    ) -> ApiFuture<'a, Vec<PullRequestFacts>>;
    /// Opens a draft pull request.
    fn create_draft_pull_request<'a>(
        &'a self,
        token: &'a SecretToken,
        title: &'a str,
        body: &'a str,
        head_ref: &'a str,
        base_ref: &'a str,
    ) -> ApiFuture<'a, PullRequestFacts>;
    /// All comments on the pull request's issue thread.
    fn issue_comments<'a>(
        &'a self,
        token: &'a SecretToken,
        pr_number: u64,
    ) -> ApiFuture<'a, Vec<IssueComment>>;
    /// Appends one comment to the pull request's issue thread.
    fn create_issue_comment<'a>(
        &'a self,
        token: &'a SecretToken,
        pr_number: u64,
        body: &'a str,
    ) -> ApiFuture<'a, IssueComment>;
}

/// App JWT claims (RFC 7519 registered claims only).
#[derive(Serialize)]
struct AppJwtClaims {
    iat: i64,
    exp: i64,
    iss: String,
}

/// Maximum app JWT lifetime GitHub accepts is 10 minutes; we mint well
/// inside that bound and backdate `iat` for clock skew.
const JWT_LIFETIME_SECONDS: i64 = 540;
const JWT_BACKDATE_SECONDS: i64 = 60;
// Compile-time proof the JWT lifetime stays inside GitHub's 10-minute
// platform maximum and the backdate never produces a future `iat`.
const _: () = {
    assert!(JWT_LIFETIME_SECONDS <= 600);
    assert!(JWT_BACKDATE_SECONDS >= 0);
};

/// Per-request timeout for every GitHub call.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Extra attempts for idempotent reads (bounded, jittered).
const READ_RETRIES: u32 = 2;

/// The production GitHub REST client.
pub struct HttpGitHubApi {
    client: reqwest::Client,
    base: String,
    app_client_id: String,
    installation_id: u64,
    /// `owner/repo`.
    repository: String,
    /// Bare repository name (mint downscoping).
    repository_name: String,
    encoding_key: EncodingKey,
}

impl HttpGitHubApi {
    /// Builds the client from the validated config and the PEM-encoded App
    /// private key (which is dropped after key parsing).
    pub fn new(config: &GitHubAppConfig, private_key_pem: &[u8]) -> Result<Self, GitHubError> {
        let encoding_key = EncodingKey::from_rsa_pem(private_key_pem)
            .map_err(|error| GitHubError::Jwt(format!("unusable RSA private key: {error}")))?;
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .user_agent("salsa-publication/0.1")
            .build()
            .map_err(|error| GitHubError::Transport {
                operation: "client-build",
                detail: error.to_string(),
            })?;
        Ok(Self {
            client,
            base: config.api_base_url.trim_end_matches('/').to_owned(),
            app_client_id: config.app_client_id.clone(),
            installation_id: config.installation_id,
            repository: config.repository.clone(),
            repository_name: config.repository_name().to_owned(),
            encoding_key,
        })
    }

    /// A fresh RS256 App JWT: `iss` = client id, lifetime well under the
    /// 10-minute platform maximum, `iat` backdated for clock skew.
    fn app_jwt(&self) -> Result<String, GitHubError> {
        let now = Utc::now().timestamp();
        let claims = AppJwtClaims {
            iat: now - JWT_BACKDATE_SECONDS,
            exp: now + JWT_LIFETIME_SECONDS,
            iss: self.app_client_id.clone(),
        };
        encode(&Header::new(Algorithm::RS256), &claims, &self.encoding_key)
            .map_err(|error| GitHubError::Jwt(error.to_string()))
    }

    /// Removes any token substring from text that could travel into an
    /// error. Defense in depth: no GitHub response should echo the token,
    /// but no error leaves this module unredacted either way.
    fn redact(text: String, token: Option<&SecretToken>) -> String {
        match token {
            Some(token) if !token.reveal().is_empty() => {
                text.replace(token.reveal(), "[REDACTED-TOKEN]")
            }
            _ => text,
        }
    }

    /// Issues one request and classifies the outcome. `expect` is the sole
    /// success status.
    async fn execute(
        &self,
        operation: &'static str,
        request: reqwest::RequestBuilder,
        expect: u16,
        token: Option<&SecretToken>,
    ) -> Result<Value, GitHubError> {
        let response = request
            .send()
            .await
            .map_err(|error| GitHubError::Transport {
                operation,
                detail: Self::redact(error.to_string(), token),
            })?;
        let status = response.status().as_u16();
        let body = response.text().await.unwrap_or_default();
        if status != expect {
            return Err(GitHubError::Status {
                operation,
                status,
                detail: Self::redact(truncate(&body), token),
            });
        }
        if body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&body).map_err(|error| GitHubError::Protocol {
            operation,
            detail: Self::redact(format!("{error}: {}", truncate(&body)), token),
        })
    }

    /// Bounded, jittered retry for idempotent reads: transport failures
    /// and 5xx answers retry; everything else is final.
    async fn execute_read(
        &self,
        operation: &'static str,
        build: impl Fn() -> reqwest::RequestBuilder,
        token: &SecretToken,
    ) -> Result<Value, GitHubError> {
        let mut attempt = 0;
        loop {
            let outcome = self.execute(operation, build(), 200, Some(token)).await;
            let retryable = match &outcome {
                Err(GitHubError::Transport { .. }) => true,
                Err(GitHubError::Status { status, .. }) => *status >= 500,
                _ => false,
            };
            if !retryable || attempt >= READ_RETRIES {
                return outcome;
            }
            attempt += 1;
            tokio::time::sleep(jittered_backoff(attempt)).await;
        }
    }

    fn repo_url(&self, suffix: &str) -> String {
        format!("{}/repos/{}{suffix}", self.base, self.repository)
    }

    fn bearer(
        &self,
        request: reqwest::RequestBuilder,
        token: &SecretToken,
    ) -> reqwest::RequestBuilder {
        request
            .header("Authorization", format!("Bearer {}", token.reveal()))
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }
}

/// 100–400ms pseudo-random backoff derived from the clock; no extra
/// dependency for randomness.
fn jittered_backoff(attempt: u32) -> Duration {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    Duration::from_millis(100 * u64::from(attempt) + u64::from(nanos % 300))
}

fn truncate(body: &str) -> String {
    const LIMIT: usize = 600;
    if body.len() <= LIMIT {
        body.to_owned()
    } else {
        let mut end = LIMIT;
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &body[..end])
    }
}

fn parse_pull_request(
    operation: &'static str,
    value: &Value,
) -> Result<PullRequestFacts, GitHubError> {
    let field = |name: &str| {
        value.get(name).cloned().ok_or(GitHubError::Protocol {
            operation,
            detail: format!("pull request missing `{name}`"),
        })
    };
    let head = field("head")?;
    Ok(PullRequestFacts {
        number: field("number")?.as_u64().ok_or(GitHubError::Protocol {
            operation,
            detail: "pull request `number` is not an unsigned integer".to_owned(),
        })?,
        html_url: field("html_url")?.as_str().unwrap_or_default().to_owned(),
        head_ref: head
            .get("ref")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        head_sha: head
            .get("sha")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        draft: field("draft")?.as_bool().unwrap_or(false),
        state: field("state")?.as_str().unwrap_or_default().to_owned(),
    })
}

fn parse_comment(operation: &'static str, value: &Value) -> Result<IssueComment, GitHubError> {
    Ok(IssueComment {
        id: value
            .get("id")
            .and_then(Value::as_u64)
            .ok_or(GitHubError::Protocol {
                operation,
                detail: "comment missing unsigned `id`".to_owned(),
            })?,
        body: value
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        author_login: value
            .get("user")
            .and_then(|user| user.get("login"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

impl GitHubApi for HttpGitHubApi {
    fn mint_installation_token(&self) -> ApiFuture<'_, MintedToken> {
        Box::pin(async move {
            const OPERATION: &str = "mint-installation-token";
            let jwt = self.app_jwt()?;
            // Downscope at mint time: the sole target repository and the
            // two write permissions publication needs — nothing else.
            let body = json!({
                "repositories": [self.repository_name],
                "permissions": {"contents": "write", "pull_requests": "write"},
            });
            let request = self
                .client
                .post(format!(
                    "{}/app/installations/{}/access_tokens",
                    self.base, self.installation_id
                ))
                .header("Authorization", format!("Bearer {jwt}"))
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .json(&body);
            // Minting is never blindly retried: an unobserved outcome must
            // not silently widen the number of live tokens.
            let value = self.execute(OPERATION, request, 201, None).await?;
            let token = value
                .get("token")
                .and_then(Value::as_str)
                .filter(|token| !token.is_empty())
                .ok_or(GitHubError::Protocol {
                    operation: OPERATION,
                    detail: "mint response missing non-empty `token`".to_owned(),
                })?
                .to_owned();
            let expires_at = value
                .get("expires_at")
                .and_then(Value::as_str)
                .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
                .map(|at| at.with_timezone(&Utc))
                .ok_or(GitHubError::Protocol {
                    operation: OPERATION,
                    detail: "mint response missing RFC 3339 `expires_at`".to_owned(),
                })?;
            Ok(MintedToken {
                token: SecretToken::new(token),
                expires_at,
            })
        })
    }

    fn revoke_installation_token<'a>(&'a self, token: &'a SecretToken) -> ApiFuture<'a, ()> {
        Box::pin(async move {
            const OPERATION: &str = "revoke-installation-token";
            let build = || {
                self.bearer(
                    self.client
                        .delete(format!("{}/installation/token", self.base)),
                    token,
                )
            };
            // One retry, and only when the first attempt never produced an
            // HTTP response; a definitive platform answer is final.
            match self.execute(OPERATION, build(), 204, Some(token)).await {
                Err(GitHubError::Transport { .. }) => self
                    .execute(OPERATION, build(), 204, Some(token))
                    .await
                    .map(|_| ()),
                outcome => outcome.map(|_| ()),
            }
        })
    }

    fn default_branch<'a>(&'a self, token: &'a SecretToken) -> ApiFuture<'a, String> {
        Box::pin(async move {
            const OPERATION: &str = "get-repository";
            let value = self
                .execute_read(
                    OPERATION,
                    || self.bearer(self.client.get(self.repo_url("")), token),
                    token,
                )
                .await?;
            value
                .get("default_branch")
                .and_then(Value::as_str)
                .filter(|branch| !branch.is_empty())
                .map(str::to_owned)
                .ok_or(GitHubError::Protocol {
                    operation: OPERATION,
                    detail: "repository response missing `default_branch`".to_owned(),
                })
        })
    }

    fn pull_requests_for_head<'a>(
        &'a self,
        token: &'a SecretToken,
        head_ref: &'a str,
    ) -> ApiFuture<'a, Vec<PullRequestFacts>> {
        Box::pin(async move {
            const OPERATION: &str = "list-pull-requests";
            let owner = self.repository.split('/').next().unwrap_or_default();
            let value = self
                .execute_read(
                    OPERATION,
                    || {
                        self.bearer(
                            self.client.get(self.repo_url("/pulls")).query(&[
                                ("state", "all"),
                                ("head", &format!("{owner}:{head_ref}")),
                                ("per_page", "100"),
                            ]),
                            token,
                        )
                    },
                    token,
                )
                .await?;
            value
                .as_array()
                .ok_or(GitHubError::Protocol {
                    operation: OPERATION,
                    detail: "pull-request list is not an array".to_owned(),
                })?
                .iter()
                .map(|item| parse_pull_request(OPERATION, item))
                .collect()
        })
    }

    fn create_draft_pull_request<'a>(
        &'a self,
        token: &'a SecretToken,
        title: &'a str,
        body: &'a str,
        head_ref: &'a str,
        base_ref: &'a str,
    ) -> ApiFuture<'a, PullRequestFacts> {
        Box::pin(async move {
            const OPERATION: &str = "create-pull-request";
            let request = self.bearer(
                self.client.post(self.repo_url("/pulls")).json(&json!({
                    "title": title,
                    "body": body,
                    "head": head_ref,
                    "base": base_ref,
                    "draft": true,
                })),
                token,
            );
            // Mutations are never blindly retried.
            let value = self.execute(OPERATION, request, 201, Some(token)).await?;
            parse_pull_request(OPERATION, &value)
        })
    }

    fn issue_comments<'a>(
        &'a self,
        token: &'a SecretToken,
        pr_number: u64,
    ) -> ApiFuture<'a, Vec<IssueComment>> {
        Box::pin(async move {
            const OPERATION: &str = "list-comments";
            let value = self
                .execute_read(
                    OPERATION,
                    || {
                        self.bearer(
                            self.client
                                .get(self.repo_url(&format!("/issues/{pr_number}/comments")))
                                .query(&[("per_page", "100")]),
                            token,
                        )
                    },
                    token,
                )
                .await?;
            value
                .as_array()
                .ok_or(GitHubError::Protocol {
                    operation: OPERATION,
                    detail: "comment list is not an array".to_owned(),
                })?
                .iter()
                .map(|item| parse_comment(OPERATION, item))
                .collect()
        })
    }

    fn create_issue_comment<'a>(
        &'a self,
        token: &'a SecretToken,
        pr_number: u64,
        body: &'a str,
    ) -> ApiFuture<'a, IssueComment> {
        Box::pin(async move {
            const OPERATION: &str = "create-comment";
            let request = self.bearer(
                self.client
                    .post(self.repo_url(&format!("/issues/{pr_number}/comments")))
                    .json(&json!({"body": body})),
                token,
            );
            let value = self.execute(OPERATION, request, 201, Some(token)).await?;
            parse_comment(OPERATION, &value)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_token_debug_is_redacted() {
        let token = SecretToken::new("ghs_supersecretvalue".to_owned());
        let printed = format!("{token:?}");
        assert_eq!(printed, "SecretToken(<redacted>)");
        assert!(!printed.contains("supersecret"));
    }

    #[test]
    fn redaction_strips_token_substrings_from_error_detail() {
        let token = SecretToken::new("ghs_abc123".to_owned());
        let detail = HttpGitHubApi::redact(
            "server echoed Authorization: Bearer ghs_abc123 in body".to_owned(),
            Some(&token),
        );
        assert!(!detail.contains("ghs_abc123"));
        assert!(detail.contains("[REDACTED-TOKEN]"));
    }
}
