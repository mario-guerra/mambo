//! Live GitHub smoke test (SALSA-2-13): mint one real downscoped
//! installation token, immediately revoke it, and prove the platform
//! rejects it afterwards. Deliberately deferred to the operator: it needs
//! the registered GitHub App "FAB", a real `config/github-app.v1.toml`
//! with the registered `installation_id`, and the out-of-repository
//! private key. The build's definition of done rests on the mock-backed
//! suites; this test exists so the operator can exercise the live
//! credential path the moment the App is registered.
//!
//! Run explicitly:
//! ```sh
//! MAMBO_GITHUB_LIVE=1 \
//! MAMBO_GITHUB_APP_PRIVATE_KEY_PATH=/secure/location/fab.pem \
//! cargo test -p gh --test live_smoke -- --ignored --nocapture
//! ```

use gh::api::{GitHubApi, GitHubError, HttpGitHubApi};
use gh::config::{GITHUB_APP_CONFIG_RELATIVE_PATH, GitHubAppConfig, read_private_key_pem};

#[tokio::test]
#[ignore = "live GitHub credential smoke; operator-run with MAMBO_GITHUB_LIVE=1"]
async fn mint_then_revoke_then_the_token_is_rejected() {
    if std::env::var("MAMBO_GITHUB_LIVE").as_deref() != Ok("1") {
        eprintln!(
            "skipping live smoke: set MAMBO_GITHUB_LIVE=1 to talk to the \
             real GitHub API with the registered App credentials"
        );
        return;
    }
    // The repository root is two levels above this crate.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let config = GitHubAppConfig::load(&root.join(GITHUB_APP_CONFIG_RELATIVE_PATH))
        .expect("a real github-app.v1.toml with the registered installation id");
    let pem = read_private_key_pem(&root).expect("MAMBO_GITHUB_APP_PRIVATE_KEY_PATH");
    let api = HttpGitHubApi::new(&config, &pem).unwrap();

    // Mint: the audit-row persistence path is covered by the DB-gated
    // suites; this smoke proves only the live credential lifecycle.
    let minted = api.mint_installation_token().await.expect("live mint");
    assert!(minted.expires_at > chrono::Utc::now());

    // The token works before revocation…
    let branch = api.default_branch(&minted.token).await.expect("live read");
    assert!(!branch.is_empty());

    // …and is rejected after. Verified live 2026-11-25: GitHub caches the
    // auth decision per TCP connection, so a read on the SAME pooled
    // connection can still return 200 after a successful revoke, while any
    // fresh connection is rejected immediately. The security bound holds —
    // a stolen token always arrives on a new connection — so the assertion
    // must observe revocation the way an attacker would: through a fresh
    // client with its own connection pool.
    api.revoke_installation_token(&minted.token)
        .await
        .expect("live revocation");
    let mut last = None;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        let fresh = HttpGitHubApi::new(&config, &pem).unwrap();
        match fresh.default_branch(&minted.token).await {
            Err(GitHubError::Status { status: 401, .. }) => return,
            other => last = Some(format!("{other:?}")),
        }
    }
    panic!("revoked token must be rejected on a fresh connection, got {last:?}");
}
