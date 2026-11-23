//! Loopback HTTP tests for [`gh::api::HttpGitHubApi`] (SALSA-2-13): the
//! real reqwest client is pointed at a scripted local TCP server so every
//! wire fact is asserted — the RS256 App JWT, the exact downscoped mint
//! body, success/error status handling, the retry budget per operation
//! class, and token redaction in errors.
//!
//! No real GitHub endpoint is involved; the signing key below is a
//! TEST-ONLY throwaway generated for this suite and registered nowhere.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use gh::api::{GitHubApi, GitHubError, HttpGitHubApi, SecretToken};
use gh::config::GitHubAppConfig;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// TEST-ONLY RSA private key: generated for this test suite, committed on
/// purpose, registered with no GitHub App, and granting access to nothing.
/// Production keys are never committed — the loader refuses in-worktree
/// key files (see `gh::config::read_private_key_pem`).
const TEST_ONLY_PRIVATE_KEY_PEM: &str = "-----BEGIN RSA PRIVATE KEY-----
MIIEpQIBAAKCAQEA5toDGT++MGr4vYkndbKIacnpBcx95m9wVvUYjHOzsoO6GVF3
BIHGxvmYaM9bna5SLcLjSakOReQUZ6Ih4CdJaVqxKHT4EazYv2fIbCJLRAVIB8EP
K6UgVoTle/e8cvqRqyZwJPc4oIKfOeWxVQ3jhZLhJFZDb+WsDbC/yu4EYlwddZFC
x1pzS97NK58lBSZjTz0fKd5oHu0FUoJL9mYGMlOwZmlr56yoO87z/yM6HuMf08KS
OK1cngGdV5XSQbASqWz42K0XMidOhwxbBNtGN66T/VNsN5yCFYibmXRx86o6WXhl
QB+0tLzqzgmBFSrTroCbvt2ndYMnwFsgEcFhKwIDAQABAoIBAQCSyqRXxNGiJhM/
Klx+GeVmJ27WMh8IjWoI0Vcn0Fa+t8Z5XPTqV79XPNUuKFSgYn18/cTbTPV3eb2D
3HPf/ftPU8z85cvsKVW1+D9Yi0IC4bzYuWl1Hk3+1gi6mGArWKuSAiIjT1ShtA2d
mjH13JwFjs089uFw4MFT/0Ulu83r4GPsRR/N8b+euLu5l0si3lRuj5QVBNovquON
wXozL7N22rP6tTNmTYRYiEKB7D6IuhciwruyllIsdh5DmRGJNQ+5mxO8YZfZjbGc
QwzQdUnGlJET5HcfoZGd7iDuOX86hbLJbuQOpp7g5sDHtrIarkHh0sE9GRoDgl8S
mZ8IWo+BAoGBAPPtWi/bpArw+d9eeRQaY8jFN/yu5DWuN0Z4bZlJHGffuFoVrOxx
SF/MTCltbynb89w0+7cqbGvwZMb6JiURIztf4+qa3CMtQMWnhBljJeniryRGvOnZ
DxOZszo4Ebc3g2N2TicEFeNmlhUARcjnPNSiejUo8QYPKrB2xFsprgrBAoGBAPJG
/N4unpGuxpEvvqrsNpU53xShV1fUdelbobyknTpMQPrWIcQEGCdyb/shBDi53E0k
lGfwVKeblLlb8pQLXM13bnKqXkqcZC8WHZApWMI3MIWGQdCQWApo/PeYOnPknEMg
nCUTSYe9JZo0/u7/cV/kVKtNidr8vm/yWNS06ALrAoGBAOLwp6Cw+20Gh6MOdR2D
8+Q9wHoBiOZ8gIa60lTzlU768Lw3QFv2hTxDiXRdkTfjoHz2el4ORTMjQ89vuf9w
c1PxQc3qZ/b+Si3aTWeFPCfes83PVkFGpeU5cWsv8SOBrWbjEZDxFyArOGSvjT1+
DbVSuNoujhdyEuh8hvC91WPBAoGAVtOoBfxRKcaoNRoWS+0xtpMx5pPX2Is04rfL
I+8exejUFNEu8q/A9Eon5ak0eRvq3t6wLPvNau/wAen46qOT07Lsqz1xY23e3Z0g
ZSzcOWZMBl5SMeu5EaoElrtAn44bjlcefo8F+BaKZlR91KtJN2N+EJJOSGPx3+7L
dReMWpcCgYEA8bYxDR3KLFLaRpyivLvxnRXK/fp3f/20TKC83gHG0D0FpaRH8k0o
1Ss21eJ0cjN5ihFEz/JtZVgNUSOeI+i+7goccN8+8SH/U1OlQqSpWzNOjeyPjoO7
/7kkd8/CcOVZXuHsN32XSN72S5TZvlxTz0GSTH6SBps2vVSIyWmRNI8=
-----END RSA PRIVATE KEY-----
";

/// The matching TEST-ONLY public key, used to verify the App JWT.
const TEST_ONLY_PUBLIC_KEY_PEM: &str = "-----BEGIN PUBLIC KEY-----
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA5toDGT++MGr4vYkndbKI
acnpBcx95m9wVvUYjHOzsoO6GVF3BIHGxvmYaM9bna5SLcLjSakOReQUZ6Ih4CdJ
aVqxKHT4EazYv2fIbCJLRAVIB8EPK6UgVoTle/e8cvqRqyZwJPc4oIKfOeWxVQ3j
hZLhJFZDb+WsDbC/yu4EYlwddZFCx1pzS97NK58lBSZjTz0fKd5oHu0FUoJL9mYG
MlOwZmlr56yoO87z/yM6HuMf08KSOK1cngGdV5XSQbASqWz42K0XMidOhwxbBNtG
N66T/VNsN5yCFYibmXRx86o6WXhlQB+0tLzqzgmBFSrTroCbvt2ndYMnwFsgEcFh
KwIDAQAB
-----END PUBLIC KEY-----
";

/// One captured request: method, path-with-query, headers (lowercased
/// names), body.
#[derive(Debug, Clone)]
struct Captured {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Captured {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Serves exactly the scripted `(status, body)` responses, one connection
/// per request (`Connection: close`), capturing every request.
async fn scripted_server(responses: Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<Captured>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let captured = Arc::new(Mutex::new(Vec::new()));
    let capture = Arc::clone(&captured);
    tokio::spawn(async move {
        let mut script: VecDeque<(u16, String)> = responses.into();
        while let Some((status, body)) = script.pop_front() {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head_end, header_text) = loop {
                let read = socket.read(&mut chunk).await.unwrap();
                assert!(read > 0, "client closed mid-request");
                buffer.extend_from_slice(&chunk[..read]);
                if let Some(position) = find_blank_line(&buffer) {
                    break (
                        position + 4,
                        String::from_utf8_lossy(&buffer[..position]).into_owned(),
                    );
                }
            };
            let mut lines = header_text.lines();
            let request_line = lines.next().unwrap_or_default();
            let mut parts = request_line.split(' ');
            let method = parts.next().unwrap_or_default().to_owned();
            let path = parts.next().unwrap_or_default().to_owned();
            let headers: Vec<(String, String)> = lines
                .filter_map(|line| line.split_once(six_colon()))
                .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
                .collect();
            let content_length: usize = headers
                .iter()
                .find(|(name, _)| name == "content-length")
                .and_then(|(_, value)| value.parse().ok())
                .unwrap_or(0);
            while buffer.len() < head_end + content_length {
                let read = socket.read(&mut chunk).await.unwrap();
                assert!(read > 0, "client closed mid-body");
                buffer.extend_from_slice(&chunk[..read]);
            }
            let body_text =
                String::from_utf8_lossy(&buffer[head_end..head_end + content_length]).into_owned();
            capture.lock().unwrap().push(Captured {
                method,
                path,
                headers,
                body: body_text,
            });
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.ok();
        }
    });
    (base, captured)
}

/// `': '` as a `&str` without tripping the clippy single-char lint noise.
fn six_colon() -> &'static str {
    ": "
}

fn find_blank_line(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// A validated-shape config pointing at the loopback server. The struct is
/// built directly: the TOML loader (rightly) refuses non-https bases.
fn test_config(base: &str) -> GitHubAppConfig {
    GitHubAppConfig {
        app_client_id: "Iv1.testclient".to_owned(),
        installation_id: 42,
        repository: "mario-guerra/salsa".to_owned(),
        api_base_url: base.to_owned(),
        bot_name: "fab-salsa[bot]".to_owned(),
        bot_email: "0+fab-salsa[bot]@users.noreply.github.com".to_owned(),
    }
}

fn api(base: &str) -> HttpGitHubApi {
    HttpGitHubApi::new(&test_config(base), TEST_ONLY_PRIVATE_KEY_PEM.as_bytes()).unwrap()
}

#[derive(Debug, serde::Deserialize)]
struct JwtClaims {
    iat: i64,
    exp: i64,
    iss: String,
}

#[tokio::test]
async fn mint_sends_a_valid_rs256_app_jwt_and_the_exact_downscoped_body() {
    let (base, captured) = scripted_server(vec![(
        201,
        json!({"token": "ghs_scriptedtoken", "expires_at": "2099-01-01T00:00:00Z"}).to_string(),
    )])
    .await;
    let minted = api(&base).mint_installation_token().await.unwrap();
    assert_eq!(minted.token.reveal(), "ghs_scriptedtoken");
    assert_eq!(minted.expires_at.to_rfc3339(), "2099-01-01T00:00:00+00:00");

    let requests = captured.lock().unwrap().clone();
    assert_eq!(requests.len(), 1, "minting is a single request");
    let request = &requests[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/app/installations/42/access_tokens");
    // The mint body downscopes to the sole repository and the two write
    // permissions — nothing else, no extra fields.
    let body: Value = serde_json::from_str(&request.body).unwrap();
    assert_eq!(
        body,
        json!({
            "repositories": ["salsa"],
            "permissions": {"contents": "write", "pull_requests": "write"},
        })
    );
    // The Authorization header carries a verifiable RS256 App JWT with the
    // configured client id and a lifetime safely under the 10-minute cap.
    let authorization = request.header("authorization").unwrap();
    let jwt = authorization.strip_prefix("Bearer ").unwrap();
    let mut validation = jsonwebtoken::Validation::new(jsonwebtoken::Algorithm::RS256);
    validation.set_required_spec_claims(&["exp", "iss"]);
    validation.set_issuer(&["Iv1.testclient"]);
    let decoded = jsonwebtoken::decode::<JwtClaims>(
        jwt,
        &jsonwebtoken::DecodingKey::from_rsa_pem(TEST_ONLY_PUBLIC_KEY_PEM.as_bytes()).unwrap(),
        &validation,
    )
    .unwrap();
    assert_eq!(decoded.claims.iss, "Iv1.testclient");
    let lifetime = decoded.claims.exp - decoded.claims.iat;
    assert_eq!(lifetime, 600, "backdated iat + 9-minute exp");
    assert!(decoded.claims.iat <= chrono::Utc::now().timestamp());
}

#[tokio::test]
async fn mint_refusal_is_final_after_one_request() {
    let (base, captured) = scripted_server(vec![(422, json!({"message": "no"}).to_string())]).await;
    let error = api(&base).mint_installation_token().await.unwrap_err();
    match error {
        GitHubError::Status { status, .. } => assert_eq!(status, 422),
        other => panic!("expected status error, got {other:?}"),
    }
    assert_eq!(
        captured.lock().unwrap().len(),
        1,
        "a definitive mint answer is never retried"
    );
}

#[tokio::test]
async fn revoke_sends_one_bearer_delete_and_redacts_the_token_from_errors() {
    let (base, captured) = scripted_server(vec![(
        500,
        "boom: ghs_secret999 leaked in the body".to_owned(),
    )])
    .await;
    let token = SecretToken::new("ghs_secret999".to_owned());
    let error = api(&base)
        .revoke_installation_token(&token)
        .await
        .unwrap_err();
    let rendered = error.to_string();
    assert!(
        !rendered.contains("ghs_secret999"),
        "error must not leak the token: {rendered}"
    );
    assert!(rendered.contains("[REDACTED-TOKEN]"), "{rendered}");

    let requests = captured.lock().unwrap().clone();
    assert_eq!(
        requests.len(),
        1,
        "a definitive revocation answer is final; only transport silence retries"
    );
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].path, "/installation/token");
    assert_eq!(
        requests[0].header("authorization").unwrap(),
        "Bearer ghs_secret999"
    );
}

#[tokio::test]
async fn revoke_success_is_a_204() {
    let (base, captured) = scripted_server(vec![(204, String::new())]).await;
    let token = SecretToken::new("ghs_ok".to_owned());
    api(&base).revoke_installation_token(&token).await.unwrap();
    assert_eq!(captured.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn reads_retry_on_5xx_and_then_succeed() {
    let (base, captured) = scripted_server(vec![
        (500, "transient".to_owned()),
        (200, json!({"default_branch": "main"}).to_string()),
    ])
    .await;
    let token = SecretToken::new("ghs_reader".to_owned());
    let branch = api(&base).default_branch(&token).await.unwrap();
    assert_eq!(branch, "main");
    let requests = captured.lock().unwrap().clone();
    assert_eq!(requests.len(), 2, "one bounded retry consumed");
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/repos/mario-guerra/salsa");
}

#[tokio::test]
async fn mutations_are_never_retried() {
    let (base, captured) = scripted_server(vec![(500, "boom".to_owned())]).await;
    let token = SecretToken::new("ghs_writer".to_owned());
    let error = api(&base)
        .create_draft_pull_request(&token, "T: title", "body", "salsa/x", "main")
        .await
        .unwrap_err();
    match error {
        GitHubError::Status { status, .. } => assert_eq!(status, 500),
        other => panic!("expected status error, got {other:?}"),
    }
    assert_eq!(
        captured.lock().unwrap().len(),
        1,
        "a failed mutation must never be blindly re-sent"
    );
}

#[tokio::test]
async fn create_draft_pull_request_sends_draft_true_and_parses_the_facts() {
    let (base, captured) = scripted_server(vec![(
        201,
        json!({
            "number": 7,
            "html_url": "https://github.com/mario-guerra/salsa/pull/7",
            "head": {"ref": "salsa/req", "sha": "a".repeat(40)},
            "draft": true,
            "state": "open",
        })
        .to_string(),
    )])
    .await;
    let token = SecretToken::new("ghs_writer".to_owned());
    let pull = api(&base)
        .create_draft_pull_request(&token, "SALSA-2-13: title", "body", "salsa/req", "main")
        .await
        .unwrap();
    assert_eq!(pull.number, 7);
    assert!(pull.draft);
    assert_eq!(pull.head_ref, "salsa/req");

    let requests = captured.lock().unwrap().clone();
    let body: Value = serde_json::from_str(&requests[0].body).unwrap();
    assert_eq!(body["draft"], json!(true));
    assert_eq!(body["head"], json!("salsa/req"));
    assert_eq!(body["base"], json!("main"));
    assert_eq!(body["title"], json!("SALSA-2-13: title"));
    assert_eq!(requests[0].path, "/repos/mario-guerra/salsa/pulls");
}
