//! Database-gated end-to-end tests for the publication pipeline
//! (SALSA-2-13): a real disposable PostgreSQL carrying the execution,
//! CAS, approvals, and credential schemas; a real local bare Git remote;
//! and a scripted in-process [`GitHubApi`] fake. These prove the complete
//! durable-fact admission, branch/PR/comment idempotency, conflict
//! refusal, credential finalization, and the N10 revocation-failure
//! containment path — with zero network access.
//!
//! `#[ignore]`d: they require a disposable PostgreSQL with the factory
//! role topology (infra/compose) via `MAMBO_TEST_ADMIN_DATABASE_URL`,
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, and `MAMBO_TEST_WRITER_DATABASE_URL`.

use std::path::Path;
use std::str::FromStr;
use std::sync::Mutex;

mod common;

use artifact_store::{ArtifactStore, Provenance};
use chrono::{Duration, TimeZone, Utc};
use contracts::{EvidenceConsumptionV2, ModelInvocation, RiskTier, StageVerdict};
use gh::api::{
    ApiFuture, GitHubApi, GitHubError, IssueComment, MintedToken, PullRequestFacts, SecretToken,
};
use gh::check::{PublicationObservation, credentials_report};
use gh::config::GitHubAppConfig;
use gh::persistence::{
    CredentialLedger, PublicationLedger, PublicationRecord, PublicationTarget,
    REVOCATION_EXCEPTION_PREFIX,
};
use gh::publish::{
    BranchAction, DryRunContext, DryRunTarget, PublicationIntent, PublishContext, PublishError,
    PublishTarget, plan_publish, publication_branch, publication_marker, publish,
};
use identity::IdentityPolicy;
use orchestration::execution::machine::{
    CompletedStageRecord, EnvelopeIdentity, ExecStage, NamedDigest, RESULT_TREE_CLAIM_KEY,
    TerminalOutcome, build_terminal_envelope,
};
use orchestration::execution::persistence::{
    CompletionDisposition, ExecutionStateRepo, OperationOutput, PendingClaim,
};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
use uuid::Uuid;

// ---------------------------------------------------------------------
// Disposable database with every schema publication touches.
// ---------------------------------------------------------------------

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

struct Disposable {
    writer: PgPool,
    maintenance: PgPool,
    database: String,
}

async fn disposable_db() -> Disposable {
    let database = format!(
        "mambo_gh_pub_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    );
    let maintenance = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();
    let migrator = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    for sql in [
        include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
        include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
        include_str!("../../approvals/migrations/0001_approvals.sql"),
        include_str!("../../orchestration/migrations/0001_execution_state.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&migrator).await.unwrap();
    }
    // MAMBO-3-64: directory-driven, so a future gh migration cannot
    // silently go unapplied the way 0002_publication_target.sql did.
    common::apply_gh_migrations(&migrator).await;
    migrator.close().await;
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    Disposable {
        writer,
        maintenance,
        database,
    }
}

impl Disposable {
    async fn drop_database(self) {
        self.writer.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.maintenance)
            .await
            .unwrap();
        self.maintenance.close().await;
    }
}

// ---------------------------------------------------------------------
// Local bare remote.
// ---------------------------------------------------------------------

fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "seed")
        .env("GIT_AUTHOR_EMAIL", "seed@example.invalid")
        .env("GIT_COMMITTER_NAME", "seed")
        .env("GIT_COMMITTER_EMAIL", "seed@example.invalid")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Creates a bare remote with one seed commit on `main`; returns
/// `(remote_url, base_sha)`.
fn seeded_remote(root: &Path) -> (String, String) {
    let bare = root.join("remote.git");
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    // Serve pinned, unadvertised commits by sha, as GitHub does.
    for key in [
        "uploadpack.allowAnySHA1InWant",
        "uploadpack.allowTipSHA1InWant",
    ] {
        git(
            root,
            &["--git-dir", bare.to_str().unwrap(), "config", key, "true"],
        );
    }
    git(&seed, &["init", "-q"]);
    std::fs::write(seed.join("README.md"), "# seed\n").unwrap();
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "seed"]);
    git(
        &seed,
        &["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"],
    );
    let base_sha = git(&seed, &["rev-parse", "HEAD"]);
    (bare.to_str().unwrap().to_owned(), base_sha)
}

fn remote_branch_head(root: &Path, remote_url: &str, branch: &str) -> Option<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "--git-dir",
            remote_url,
            "rev-parse",
            &format!("refs/heads/{branch}"),
        ])
        .output()
        .unwrap();
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

// ---------------------------------------------------------------------
// Result-tree archive (strict ustar, the shape `git archive` emits).
// ---------------------------------------------------------------------

const BLOCK: usize = 512;

fn entry(name: &str, type_flag: u8, mode: u32, data: &[u8]) -> Vec<u8> {
    let mut header = vec![0u8; BLOCK];
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[100..108].copy_from_slice(format!("{mode:07o}\0").as_bytes());
    header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
    header[156] = type_flag;
    header[257..263].copy_from_slice(b"ustar\0");
    header[263..265].copy_from_slice(b"00");
    let checksum: usize = header
        .iter()
        .enumerate()
        .map(|(index, &byte)| {
            if (148..156).contains(&index) {
                b' ' as usize
            } else {
                byte as usize
            }
        })
        .sum();
    header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
    let mut out = header;
    out.extend_from_slice(data);
    out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    out
}

fn archive_bytes(files: &[(&str, u32, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, mode, content) in files {
        out.extend_from_slice(&entry(path, b'0', *mode, content));
    }
    out.extend_from_slice(&vec![0u8; 2 * BLOCK]);
    out
}

fn published_files() -> Vec<(&'static str, u32, &'static [u8])> {
    vec![
        ("README.md", 0o644, b"# published result\n".as_slice()),
        (
            "src/lib.rs",
            0o644,
            b"pub fn answer() -> u8 { 42 }\n".as_slice(),
        ),
        ("run.sh", 0o755, b"#!/bin/sh\necho ok\n".as_slice()),
    ]
}

// ---------------------------------------------------------------------
// Scripted GitHub API fake.
// ---------------------------------------------------------------------

#[derive(Default)]
struct FakeState {
    mint_calls: usize,
    revoke_calls: usize,
    fail_revocation: bool,
    pulls: Vec<PullRequestFacts>,
    comments: Vec<IssueComment>,
    created_pulls: Vec<(String, String, String, String)>,
    created_comments: Vec<(u64, String)>,
}

#[derive(Default)]
struct FakeApi {
    state: Mutex<FakeState>,
}

impl FakeApi {
    fn failing_revocation() -> Self {
        let api = Self::default();
        api.state.lock().unwrap().fail_revocation = true;
        api
    }
}

impl GitHubApi for FakeApi {
    fn mint_installation_token(&self) -> ApiFuture<'_, MintedToken> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            state.mint_calls += 1;
            Ok(MintedToken {
                token: SecretToken::new("ghs_faketoken".to_owned()),
                expires_at: Utc::now() + Duration::hours(1),
            })
        })
    }

    fn revoke_installation_token<'a>(&'a self, _token: &'a SecretToken) -> ApiFuture<'a, ()> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            state.revoke_calls += 1;
            if state.fail_revocation {
                Err(GitHubError::Transport {
                    operation: "revoke-installation-token",
                    detail: "scripted transport failure".to_owned(),
                })
            } else {
                Ok(())
            }
        })
    }

    fn default_branch<'a>(&'a self, _token: &'a SecretToken) -> ApiFuture<'a, String> {
        Box::pin(async move { Ok("main".to_owned()) })
    }

    fn pull_requests_for_head<'a>(
        &'a self,
        _token: &'a SecretToken,
        head_ref: &'a str,
    ) -> ApiFuture<'a, Vec<PullRequestFacts>> {
        Box::pin(async move {
            Ok(self
                .state
                .lock()
                .unwrap()
                .pulls
                .iter()
                .filter(|pull| pull.head_ref == head_ref)
                .cloned()
                .collect())
        })
    }

    fn create_draft_pull_request<'a>(
        &'a self,
        _token: &'a SecretToken,
        title: &'a str,
        body: &'a str,
        head_ref: &'a str,
        base_ref: &'a str,
    ) -> ApiFuture<'a, PullRequestFacts> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            state.created_pulls.push((
                title.to_owned(),
                body.to_owned(),
                head_ref.to_owned(),
                base_ref.to_owned(),
            ));
            let pull = PullRequestFacts {
                number: 7,
                html_url: "https://github.com/mario-guerra/mambo/pull/7".to_owned(),
                head_ref: head_ref.to_owned(),
                head_sha: String::new(),
                draft: true,
                state: "open".to_owned(),
            };
            state.pulls.push(pull.clone());
            Ok(pull)
        })
    }

    fn issue_comments<'a>(
        &'a self,
        _token: &'a SecretToken,
        _pr_number: u64,
    ) -> ApiFuture<'a, Vec<IssueComment>> {
        Box::pin(async move { Ok(self.state.lock().unwrap().comments.clone()) })
    }

    fn create_issue_comment<'a>(
        &'a self,
        _token: &'a SecretToken,
        pr_number: u64,
        body: &'a str,
    ) -> ApiFuture<'a, IssueComment> {
        Box::pin(async move {
            let mut state = self.state.lock().unwrap();
            state.created_comments.push((pr_number, body.to_owned()));
            let comment = IssueComment {
                id: 500 + state.created_comments.len() as u64,
                body: body.to_owned(),
                author_login: "fab-mambo[bot]".to_owned(),
            };
            state.comments.push(comment.clone());
            Ok(comment)
        })
    }
}

// ---------------------------------------------------------------------
// Seeding: CAS archive + ticket, completed operation + claim, approval
// row, and the terminal execute envelope.
// ---------------------------------------------------------------------

fn test_config() -> GitHubAppConfig {
    GitHubAppConfig {
        app_client_id: "Iv1.testclient".to_owned(),
        installation_id: 42,
        repository: "mario-guerra/mambo".to_owned(),
        api_base_url: "https://api.github.com".to_owned(),
        bot_name: "fab-mambo[bot]".to_owned(),
        bot_email: "0+fab-mambo[bot]@users.noreply.github.com".to_owned(),
    }
}

/// The repository's real identity policy, which grants `open-pr` to
/// `service/orchestration` via the `publisher` role (SALSA-2-13).
fn granting_policy() -> IdentityPolicy {
    IdentityPolicy::from_toml_str(include_str!("../../../config/identity.v1.toml")).unwrap()
}

/// The same policy with the `publisher` role withheld from orchestration.
fn denying_policy() -> IdentityPolicy {
    let toml = include_str!("../../../config/identity.v1.toml").replace(
        r#"roles = ["service", "publisher"]"#,
        r#"roles = ["service"]"#,
    );
    IdentityPolicy::from_toml_str(&toml).unwrap()
}

struct Seeded {
    request_id: Uuid,
    claimed_digest: String,
    evidence: Vec<Vec<u8>>,
}

async fn seed_accepted_execution(pool: &PgPool, base_sha: &str) -> Seeded {
    let request_id = Uuid::now_v7();
    let store = ArtifactStore::new(pool.clone());
    let claimed_digest = store
        .put(
            &archive_bytes(&published_files()),
            "application/x-tar",
            Provenance::Factory,
        )
        .await
        .unwrap();
    let ticket_digest = store
        .put(
            b"# SALSA-2-13: GitHub App identity, draft PR, evidence envelope as PR comment\n\nBody.\n",
            "text/markdown",
            Provenance::Factory,
        )
        .await
        .unwrap();

    // The durable final operation and the request-scoped result-tree claim.
    let repo = ExecutionStateRepo::new(pool.clone());
    repo.insert_dispatched(
        request_id,
        "test",
        1,
        Uuid::now_v7(),
        std::slice::from_ref(&ticket_digest),
    )
    .await
    .unwrap();
    repo.complete_operation(
        request_id,
        "test",
        1,
        "pass",
        CompletionDisposition::Completed,
        &[OperationOutput {
            name: "result-tree.v1".to_owned(),
            digest: claimed_digest.clone(),
        }],
        &[PendingClaim {
            key: RESULT_TREE_CLAIM_KEY.to_owned(),
            digest: claimed_digest.clone(),
        }],
    )
    .await
    .unwrap();

    // One consumed plan approval for the evidence comment's approval facts.
    let approval_id = Uuid::now_v7();
    let plan_digest = format!("sha256:{}", "9".repeat(64));
    sqlx::query(
        "INSERT INTO approvals (approval_id, request_id, gate, approved_digest, approver) \
         VALUES ($1::uuid, $2::uuid, $3, $4, $5)",
    )
    .bind(approval_id.to_string())
    .bind(Uuid::now_v7().to_string())
    .bind("plan-approval")
    .bind(&plan_digest)
    .bind("operator/mario-guerra")
    .execute(pool)
    .await
    .unwrap();

    let stage = |stage: ExecStage, verdict: StageVerdict, artifacts: Vec<NamedDigest>| {
        CompletedStageRecord {
            stage,
            stage_id: Uuid::now_v7(),
            attempt: 1,
            verdict,
            started_at: Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
            ended_at: Utc.timestamp_opt(1_700_000_060, 0).unwrap(),
            inputs: vec![NamedDigest::new("ticket.v1", &ticket_digest)],
            artifacts,
            invocations: if stage == ExecStage::Test {
                Vec::new()
            } else {
                vec![ModelInvocation {
                    provider: "fake-provider".to_owned(),
                    model: "fake-model".to_owned(),
                    input_tokens: 10,
                    cached_input_tokens: None,
                    output_tokens: 5,
                    cost_usd: Some(0.01),
                    accounting: contracts::Accounting::GatewayMetered,
                    imputation_method: None,
                }]
            },
            performer: (stage != ExecStage::Test).then(|| "fake-model".to_owned()),
            measures: vec![],
        }
    };
    let envelope = build_terminal_envelope(
        &EnvelopeIdentity {
            request_id,
            planning_request_id: Uuid::now_v7(),
            workflow_version: "execution-workflow.v1".to_owned(),
            policy_version: "policy.v1".to_owned(),
            target_refs: vec![format!("mario-guerra/mambo@{base_sha}")],
            risk_tier: RiskTier::T2,
            budget_usd: 15.0,
            binding_measures: vec![
                format!("admission.decomposition_digest=sha256:{}", "8".repeat(64)),
                "admission.ticket_index=0".to_owned(),
                format!("admission.ticket_digest={ticket_digest}"),
            ],
            consumption: Some(EvidenceConsumptionV2 {
                approval_id,
                gate: "plan-approval".to_owned(),
                approved_digest: plan_digest,
                consumer_key: format!("{request_id}/plan/1"),
                consumed_at: Utc.timestamp_opt(1_699_999_999, 0).unwrap(),
            }),
        },
        &[
            stage(
                ExecStage::Code,
                StageVerdict::Report,
                vec![NamedDigest::new(
                    "patch.v1",
                    &format!("sha256:{}", "1".repeat(64)),
                )],
            ),
            stage(
                ExecStage::Review,
                StageVerdict::Go,
                vec![NamedDigest::new(
                    "review.v1",
                    &format!("sha256:{}", "2".repeat(64)),
                )],
            ),
            stage(
                ExecStage::Test,
                StageVerdict::Pass,
                vec![NamedDigest::new("result-tree.v1", &claimed_digest)],
            ),
        ],
        &TerminalOutcome::Converged {
            result_tree_digest: claimed_digest.clone(),
        },
    );
    Seeded {
        request_id,
        claimed_digest,
        evidence: vec![serde_json::to_vec(&envelope).unwrap()],
    }
}

async fn run_publish(
    seeded: &Seeded,
    policy: &IdentityPolicy,
    api: &FakeApi,
    remote_url: &str,
    pool: PgPool,
) -> Result<gh::publish::PublicationFacts, PublishError> {
    let config = test_config();
    // SALSA-3-02: production scanner resolution against this repository's
    // committed policy files. These gated tests therefore additionally
    // require the pinned gitleaks on PATH (or MAMBO_GITLEAKS_BIN); the
    // published fixture trees carry no Cargo state, so cargo-deny and the
    // advisory database are not exercised here (see tests/scanners.rs).
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scanners = gh::scan::ScannerConfig::resolve(&repo_root).expect("scanner configuration");
    publish(PublishContext {
        request_id: seeded.request_id,
        target: PublishTarget::GitHub {
            config: &config,
            api,
            remote_url,
        },
        policy,
        pool,
        evidence: &seeded.evidence,
        scanners: &scanners,
    })
    .await
}

/// Drives a publication at the SALSA-3-08 local target: no GitHub App
/// config, no API double, no credential inputs exist on this path by
/// construction.
async fn run_publish_local(
    seeded: &Seeded,
    policy: &IdentityPolicy,
    repository: &Path,
    pool: PgPool,
) -> Result<gh::publish::PublicationFacts, PublishError> {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scanners = gh::scan::ScannerConfig::resolve(&repo_root).expect("scanner configuration");
    publish(PublishContext {
        request_id: seeded.request_id,
        target: PublishTarget::Local { repository },
        policy,
        pool,
        evidence: &seeded.evidence,
        scanners: &scanners,
    })
    .await
}

// ---------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn publish_creates_branch_draft_pr_comment_record_and_revokes() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let api = FakeApi::default();
    let policy = granting_policy();

    let facts = run_publish(&seeded, &policy, &api, &remote_url, db.writer.clone())
        .await
        .unwrap();
    assert!(!facts.reused);
    let branch = publication_branch(seeded.request_id);
    assert_eq!(facts.record.branch, branch);
    assert_eq!(facts.record.result_tree_digest, seeded.claimed_digest);
    assert_eq!(facts.record.pr_number, Some(7));

    // The branch exists on the remote, parented on the pinned base, and
    // authored by the config-pinned bot identity.
    let head = remote_branch_head(root.path(), &remote_url, &branch).unwrap();
    assert_eq!(head, facts.record.head_sha);
    let parent = git(
        root.path(),
        &["--git-dir", &remote_url, "rev-parse", &format!("{head}^")],
    );
    assert_eq!(parent, base_sha);
    let identity = git(
        root.path(),
        &[
            "--git-dir",
            &remote_url,
            "show",
            "-s",
            "--format=%an <%ae>|%cn <%ce>",
            &head,
        ],
    );
    assert_eq!(
        identity,
        "fab-mambo[bot] <0+fab-mambo[bot]@users.noreply.github.com>|\
         fab-mambo[bot] <0+fab-mambo[bot]@users.noreply.github.com>"
    );

    // Exactly one draft PR from the admitted ticket title, and exactly one
    // marker comment carrying the result-tree digest and approval facts.
    {
        let state = api.state.lock().unwrap();
        assert_eq!(state.mint_calls, 1);
        assert_eq!(state.revoke_calls, 1);
        assert_eq!(state.created_pulls.len(), 1);
        let (title, body, head_ref, base_ref) = &state.created_pulls[0];
        assert_eq!(
            title,
            "SALSA-2-13: GitHub App identity, draft PR, evidence envelope as PR comment"
        );
        assert!(body.contains(&seeded.request_id.to_string()));
        assert!(body.contains(&seeded.claimed_digest));
        assert_eq!(head_ref, &branch);
        assert_eq!(base_ref, "main");
        assert_eq!(state.created_comments.len(), 1);
        let (pr_number, comment) = &state.created_comments[0];
        assert_eq!(*pr_number, 7);
        assert!(comment.contains(&publication_marker(seeded.request_id)));
        assert!(comment.contains(&seeded.claimed_digest));
        assert!(comment.contains("operator/mario-guerra"));
        assert!(comment.contains("| test |"));
        assert!(comment.contains("mambo verify-chain"));
        assert!(!comment.contains("ghs_faketoken"), "no token in evidence");
    }

    // Durable facts and a cleanly revoked credential audit row.
    let record = PublicationLedger::new(db.writer.clone())
        .get(seeded.request_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.head_sha, facts.record.head_sha);
    let audits = CredentialLedger::new(db.writer.clone())
        .audit_rows()
        .await
        .unwrap();
    assert_eq!(audits.len(), 1);
    assert!(audits[0].revoked_at.is_some());
    assert!(audits[0].revocation_exception.is_none());

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn replay_returns_the_durable_record_without_minting_again() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let policy = granting_policy();

    let first_api = FakeApi::default();
    let first = run_publish(&seeded, &policy, &first_api, &remote_url, db.writer.clone())
        .await
        .unwrap();

    let second_api = FakeApi::default();
    let second = run_publish(
        &seeded,
        &policy,
        &second_api,
        &remote_url,
        db.writer.clone(),
    )
    .await
    .unwrap();
    assert!(second.reused);
    // `created_at` round-trips through PostgreSQL clock precision; every
    // identifying fact must be byte-identical.
    assert_eq!(second.record.request_id, first.record.request_id);
    assert_eq!(
        second.record.result_tree_digest,
        first.record.result_tree_digest
    );
    assert_eq!(second.record.branch, first.record.branch);
    assert_eq!(second.record.head_sha, first.record.head_sha);
    assert_eq!(second.record.pr_number, first.record.pr_number);
    assert_eq!(second.record.pr_url, first.record.pr_url);
    assert_eq!(second.record.comment_id, first.record.comment_id);
    {
        let state = second_api.state.lock().unwrap();
        assert_eq!(state.mint_calls, 0, "replay must not mint a credential");
        assert_eq!(state.created_pulls.len(), 0);
        assert_eq!(state.created_comments.len(), 0);
    }

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn a_publication_record_with_a_different_digest_is_a_conflict() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    PublicationLedger::new(db.writer.clone())
        .insert(&PublicationRecord {
            request_id: seeded.request_id,
            result_tree_digest: format!("sha256:{}", "f".repeat(64)),
            branch: publication_branch(seeded.request_id),
            head_sha: "e".repeat(40),
            target: PublicationTarget::Github,
            pr_number: Some(3),
            pr_url: Some("https://example.invalid/pr/3".to_owned()),
            comment_id: Some(4),
            created_at: Utc::now(),
        })
        .await
        .unwrap();

    let api = FakeApi::default();
    let policy = granting_policy();
    let error = run_publish(&seeded, &policy, &api, &remote_url, db.writer.clone())
        .await
        .unwrap_err();
    assert!(matches!(error, PublishError::Conflict(_)), "{error}");
    assert_eq!(
        api.state.lock().unwrap().mint_calls,
        0,
        "a durable conflict refuses before any credential exists"
    );

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn an_existing_branch_with_identical_content_is_adopted() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let branch = publication_branch(seeded.request_id);

    // A prior interrupted run pushed the identical tree — with a different
    // committer identity and commit message, which must not matter:
    // adoption equality is canonical tree content only.
    let prior = root.path().join("prior");
    std::fs::create_dir_all(&prior).unwrap();
    git(&prior, &["init", "-q"]);
    git(&prior, &["fetch", "-q", &remote_url, &base_sha]);
    git(&prior, &["checkout", "-q", &base_sha]);
    for (path, mode, content) in published_files() {
        let target = prior.join(path);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, content).unwrap();
        if mode == 0o755 {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    git(&prior, &["add", "-A"]);
    git(&prior, &["commit", "-q", "-m", "interrupted prior attempt"]);
    git(
        &prior,
        &[
            "push",
            "-q",
            &remote_url,
            &format!("HEAD:refs/heads/{branch}"),
        ],
    );
    let prior_head = remote_branch_head(root.path(), &remote_url, &branch).unwrap();

    let api = FakeApi::default();
    let policy = granting_policy();
    let facts = run_publish(&seeded, &policy, &api, &remote_url, db.writer.clone())
        .await
        .unwrap();
    assert_eq!(facts.record.head_sha, prior_head, "the branch was adopted");
    assert_eq!(
        remote_branch_head(root.path(), &remote_url, &branch).unwrap(),
        prior_head,
        "adoption never pushes"
    );
    {
        let state = api.state.lock().unwrap();
        assert_eq!(state.created_pulls.len(), 1, "the PR is still created");
        assert_eq!(state.created_comments.len(), 1);
    }

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn an_existing_branch_with_different_content_fails_closed() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let branch = publication_branch(seeded.request_id);

    // Someone else's commit occupies the publication branch.
    let other = root.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    git(&other, &["init", "-q"]);
    git(&other, &["fetch", "-q", &remote_url, &base_sha]);
    git(&other, &["checkout", "-q", &base_sha]);
    std::fs::write(other.join("README.md"), "# different content\n").unwrap();
    git(&other, &["add", "-A"]);
    git(&other, &["commit", "-q", "-m", "squatter"]);
    git(
        &other,
        &[
            "push",
            "-q",
            &remote_url,
            &format!("HEAD:refs/heads/{branch}"),
        ],
    );
    let squatter_head = remote_branch_head(root.path(), &remote_url, &branch).unwrap();

    let api = FakeApi::default();
    let policy = granting_policy();
    let error = run_publish(&seeded, &policy, &api, &remote_url, db.writer.clone())
        .await
        .unwrap_err();
    assert!(matches!(error, PublishError::Conflict(_)), "{error}");

    // The occupied branch is untouched, no PR or comment was created, no
    // publication record exists, and the credential was still revoked.
    assert_eq!(
        remote_branch_head(root.path(), &remote_url, &branch).unwrap(),
        squatter_head
    );
    {
        let state = api.state.lock().unwrap();
        assert_eq!(state.created_pulls.len(), 0);
        assert_eq!(state.created_comments.len(), 0);
        assert_eq!(state.mint_calls, 1);
        assert_eq!(state.revoke_calls, 1);
    }
    assert!(
        PublicationLedger::new(db.writer.clone())
            .get(seeded.request_id)
            .await
            .unwrap()
            .is_none()
    );
    let audits = CredentialLedger::new(db.writer.clone())
        .audit_rows()
        .await
        .unwrap();
    assert!(audits[0].revoked_at.is_some());

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn a_revocation_failure_is_a_security_event_until_dispositioned() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let api = FakeApi::failing_revocation();
    let policy = granting_policy();

    let error = run_publish(&seeded, &policy, &api, &remote_url, db.writer.clone())
        .await
        .unwrap_err();
    let PublishError::RevocationFailure {
        mint_id,
        exception,
        facts,
        publication_error,
    } = error
    else {
        panic!("expected a revocation failure");
    };
    assert!(facts.is_some(), "publication itself completed");
    assert!(publication_error.is_none());
    assert!(exception.starts_with(REVOCATION_EXCEPTION_PREFIX));
    assert!(exception.contains("transport"));

    // The typed exception lives on the audit row — never in evidence.
    let ledger = CredentialLedger::new(db.writer.clone());
    let row = ledger.audit_row(mint_id).await.unwrap().unwrap();
    assert!(row.revoked_at.is_none());
    assert_eq!(
        row.revocation_exception.as_deref(),
        Some(exception.as_str())
    );

    // The checker reports a persistent defect until an accountable
    // disposition exists, and an informational finding afterwards.
    let observe =
        |audits, dispositions| credentials_report(Utc::now(), None, audits, dispositions, &[]);
    let audits = ledger.audit_rows().await.unwrap();
    let before = observe(&audits, &[]);
    assert_eq!(before.issues.len(), 1, "{:?}", before.issues);
    assert!(before.issues[0].contains(&mint_id.to_string()));

    ledger
        .insert_disposition(
            mint_id,
            "operator/mario-guerra",
            "app key rotated; token expired",
        )
        .await
        .unwrap();
    let dispositions = ledger.dispositions().await.unwrap();
    let after = observe(&audits, &dispositions);
    assert!(after.is_clean(), "{:?}", after.issues);
    assert_eq!(after.informational.len(), 1);
    assert!(after.informational[0].contains("operator/mario-guerra"));

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn the_publication_observation_binds_record_claim_and_envelope() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let api = FakeApi::default();
    let policy = granting_policy();
    let facts = run_publish(&seeded, &policy, &api, &remote_url, db.writer.clone())
        .await
        .unwrap();

    // A faithful observation is clean; a divergent claim is an issue.
    let clean = credentials_report(
        Utc::now(),
        None,
        &CredentialLedger::new(db.writer.clone())
            .audit_rows()
            .await
            .unwrap(),
        &[],
        &[PublicationObservation {
            record: facts.record.clone(),
            claimed_digest: Some(seeded.claimed_digest.clone()),
            terminal_envelope_present: true,
        }],
    );
    assert!(clean.is_clean(), "{:?}", clean.issues);

    let divergent = credentials_report(
        Utc::now(),
        None,
        &[],
        &[],
        &[PublicationObservation {
            record: facts.record.clone(),
            claimed_digest: Some(format!("sha256:{}", "0".repeat(64))),
            terminal_envelope_present: true,
        }],
    );
    assert_eq!(divergent.issues.len(), 1);

    let unevidenced = credentials_report(
        Utc::now(),
        None,
        &[],
        &[],
        &[PublicationObservation {
            record: facts.record,
            claimed_digest: Some(seeded.claimed_digest.clone()),
            terminal_envelope_present: false,
        }],
    );
    assert_eq!(unevidenced.issues.len(), 1);

    db.drop_database().await;
}

#[tokio::test]
async fn authorization_is_refused_before_any_store_or_remote_io() {
    // No database and no remote exist: a lazy pool that cannot connect and
    // an unreachable remote prove the refusal happens first.
    let pool = PgPool::connect_lazy("postgres://nobody@127.0.0.1:1/void").unwrap();
    let seeded = Seeded {
        request_id: Uuid::now_v7(),
        claimed_digest: format!("sha256:{}", "a".repeat(64)),
        evidence: Vec::new(),
    };
    let api = FakeApi::default();
    let policy = denying_policy();
    let error = run_publish(&seeded, &policy, &api, "/nonexistent/remote.git", pool)
        .await
        .unwrap_err();
    assert!(matches!(error, PublishError::Authorization(_)), "{error}");
    let state = api.state.lock().unwrap();
    assert_eq!(state.mint_calls, 0);
    assert_eq!(state.created_pulls.len(), 0);
}

// ---------------------------------------------------------------------
// SALSA-3-08: the local publication target.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn local_publication_pushes_branch_records_local_row_and_mints_nothing() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let policy = granting_policy();

    let facts = run_publish_local(&seeded, &policy, Path::new(&remote_url), db.writer.clone())
        .await
        .unwrap();
    assert!(!facts.reused);
    let branch = publication_branch(seeded.request_id);
    assert_eq!(facts.record.branch, branch);
    assert_eq!(facts.record.result_tree_digest, seeded.claimed_digest);

    // The durable record carries the local target shape: no PR, no URL,
    // no comment.
    assert_eq!(facts.record.target, PublicationTarget::Local);
    assert_eq!(facts.record.pr_number, None);
    assert_eq!(facts.record.pr_url, None);
    assert_eq!(facts.record.comment_id, None);

    // The branch exists on the target, parented on the pinned base, and
    // authored by the fixed local bot identity (no config exists on this
    // path to pin one).
    let head = remote_branch_head(root.path(), &remote_url, &branch).unwrap();
    assert_eq!(head, facts.record.head_sha);
    let parent = git(
        root.path(),
        &["--git-dir", &remote_url, "rev-parse", &format!("{head}^")],
    );
    assert_eq!(parent, base_sha);

    // The evidence envelope is handed back for local delivery and binds
    // this exact publication.
    let envelope = facts.envelope_markdown.as_deref().unwrap();
    assert!(envelope.contains(&publication_marker(seeded.request_id)));
    assert!(envelope.contains(&seeded.claimed_digest));

    // The golden path involves zero GitHub credentials: the credential
    // audit ledger stays empty end to end.
    let mints: i64 = sqlx::query_scalar("SELECT count(*) FROM credential_mints")
        .fetch_one(&db.writer)
        .await
        .unwrap();
    assert_eq!(mints, 0, "a local publication must not mint credentials");

    // Replay returns the durable facts without pushing or re-rendering.
    let replay = run_publish_local(&seeded, &policy, Path::new(&remote_url), db.writer.clone())
        .await
        .unwrap();
    assert!(replay.reused);
    assert_eq!(replay.record.head_sha, facts.record.head_sha);
    assert_eq!(replay.record.target, PublicationTarget::Local);
    assert_eq!(replay.envelope_markdown, None);

    db.drop_database().await;
}

// ---------------------------------------------------------------------
// SALSA-3-06: publish dry-run against the full durable-fact pipeline.
// ---------------------------------------------------------------------

/// Every ref of a bare target, as stable `sha name` lines: the strongest
/// available zero-mutation witness for the Git side.
fn refs_of(root: &Path, remote_url: &str) -> Vec<String> {
    git(
        root,
        &[
            "--git-dir",
            remote_url,
            "for-each-ref",
            "--format=%(objectname) %(refname)",
        ],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

async fn mint_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM credential_mints")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Drives a dry-run at the GitHub target. Zero credentials exist on this
/// path *by construction*: [`DryRunTarget::GitHub`] carries no
/// [`GitHubApi`] handle, so no test double is even wired in.
async fn run_dry_run_github(
    seeded: &Seeded,
    policy: &IdentityPolicy,
    remote_url: &str,
    pool: PgPool,
) -> Result<PublicationIntent, PublishError> {
    let config = test_config();
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scanners = gh::scan::ScannerConfig::resolve(&repo_root).expect("scanner configuration");
    plan_publish(DryRunContext {
        request_id: seeded.request_id,
        target: DryRunTarget::GitHub {
            config: &config,
            remote_url,
        },
        policy,
        pool,
        evidence: &seeded.evidence,
        scanners: &scanners,
    })
    .await
}

async fn run_dry_run_local(
    seeded: &Seeded,
    policy: &IdentityPolicy,
    repository: &Path,
    pool: PgPool,
) -> Result<PublicationIntent, PublishError> {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scanners = gh::scan::ScannerConfig::resolve(&repo_root).expect("scanner configuration");
    plan_publish(DryRunContext {
        request_id: seeded.request_id,
        target: DryRunTarget::Local { repository },
        policy,
        pool,
        evidence: &seeded.evidence,
        scanners: &scanners,
    })
    .await
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn dry_run_github_renders_full_intent_with_zero_side_effects() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let policy = granting_policy();
    let refs_before = refs_of(root.path(), &remote_url);
    let mints_before = mint_count(&db.writer).await;

    let intent = run_dry_run_github(&seeded, &policy, &remote_url, db.writer.clone())
        .await
        .unwrap();

    // The rendered intent carries every fact of the would-be publication.
    let fresh = match intent {
        PublicationIntent::Fresh(fresh) => fresh,
        PublicationIntent::Replay { .. } => panic!("an unpublished request must render Fresh"),
    };
    assert_eq!(fresh.request_id, seeded.request_id);
    assert_eq!(fresh.target, PublicationTarget::Github);
    assert_eq!(fresh.target_identity, "mario-guerra/mambo");
    assert_eq!(fresh.result_tree_digest, seeded.claimed_digest);
    assert_eq!(fresh.branch, publication_branch(seeded.request_id));
    assert_eq!(fresh.pinned_base, base_sha);
    assert!(matches!(fresh.action, BranchAction::Push));
    // Delta vs. the seeded base (README.md only): rendered exactly.
    assert_eq!(fresh.delta.adds, ["run.sh", "src/lib.rs"]);
    assert_eq!(fresh.delta.modifies, ["README.md"]);
    assert!(fresh.delta.deletes.is_empty());
    // The draft PR and evidence comment render byte-identically to the
    // real path: same title source, same body builder, same envelope.
    assert_eq!(
        fresh.pr_title.as_deref(),
        Some("SALSA-2-13: GitHub App identity, draft PR, evidence envelope as PR comment")
    );
    let pr_body = fresh.pr_body.as_deref().unwrap();
    assert!(pr_body.contains(&seeded.request_id.to_string()));
    assert!(pr_body.contains(&seeded.claimed_digest));
    assert!(
        fresh
            .evidence_comment
            .contains(&publication_marker(seeded.request_id))
    );
    assert!(fresh.evidence_comment.contains(&seeded.claimed_digest));
    assert!(fresh.evidence_comment.contains("operator/mario-guerra"));
    assert!(
        fresh
            .commit_message
            .contains(&seeded.request_id.to_string())
    );

    // Zero side effects, on every channel the real path writes to:
    // no ref moved, no branch exists, no publication record, no
    // credential mint, no credential audit row.
    assert_eq!(refs_of(root.path(), &remote_url), refs_before);
    assert!(
        remote_branch_head(root.path(), &remote_url, &fresh.branch).is_none(),
        "dry-run must not create the publication branch"
    );
    assert!(
        PublicationLedger::new(db.writer.clone())
            .get(seeded.request_id)
            .await
            .unwrap()
            .is_none(),
        "dry-run must not record a publication"
    );
    assert_eq!(mint_count(&db.writer).await, mints_before);
    assert!(
        CredentialLedger::new(db.writer.clone())
            .audit_rows()
            .await
            .unwrap()
            .is_empty()
    );

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn dry_run_local_renders_intent_then_replay_after_real_publication() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let policy = granting_policy();
    let refs_before = refs_of(root.path(), &remote_url);

    let intent = run_dry_run_local(&seeded, &policy, Path::new(&remote_url), db.writer.clone())
        .await
        .unwrap();
    let fresh = match intent {
        PublicationIntent::Fresh(fresh) => fresh,
        PublicationIntent::Replay { .. } => panic!("an unpublished request must render Fresh"),
    };
    assert_eq!(fresh.target, PublicationTarget::Local);
    assert_eq!(fresh.target_identity, remote_url);
    assert_eq!(fresh.pinned_base, base_sha);
    // Local targets have no PR; the envelope is still fully rendered.
    assert_eq!(fresh.pr_title, None);
    assert_eq!(fresh.pr_body, None);
    assert!(
        fresh
            .evidence_comment
            .contains(&publication_marker(seeded.request_id))
    );
    assert_eq!(refs_of(root.path(), &remote_url), refs_before);
    assert!(
        PublicationLedger::new(db.writer.clone())
            .get(seeded.request_id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(mint_count(&db.writer).await, 0);

    // After a real local publication, the dry-run reports replay of the
    // durable record — and still changes nothing.
    let facts = run_publish_local(&seeded, &policy, Path::new(&remote_url), db.writer.clone())
        .await
        .unwrap();
    let refs_after_publish = refs_of(root.path(), &remote_url);
    let replay = run_dry_run_local(&seeded, &policy, Path::new(&remote_url), db.writer.clone())
        .await
        .unwrap();
    match replay {
        PublicationIntent::Replay { record } => {
            assert_eq!(record.head_sha, facts.record.head_sha);
            assert_eq!(record.target, PublicationTarget::Local);
        }
        PublicationIntent::Fresh(_) => panic!("a published request must render Replay"),
    }
    assert_eq!(refs_of(root.path(), &remote_url), refs_after_publish);
    assert_eq!(mint_count(&db.writer).await, 0);

    db.drop_database().await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn dry_run_refuses_with_the_real_diagnostic_and_zero_side_effects() {
    let db = disposable_db().await;
    let root = tempfile::tempdir().unwrap();
    let (remote_url, base_sha) = seeded_remote(root.path());
    let seeded = seed_accepted_execution(&db.writer, &base_sha).await;
    let refs_before = refs_of(root.path(), &remote_url);

    // Step 1 of the shared admission prefix: the identity policy. The
    // dry-run surfaces the real refusal diagnostic because it *is* the
    // real admission code.
    let error = run_dry_run_github(&seeded, &denying_policy(), &remote_url, db.writer.clone())
        .await
        .unwrap_err();
    assert!(matches!(error, PublishError::Authorization(_)), "{error}");

    assert_eq!(refs_of(root.path(), &remote_url), refs_before);
    assert!(
        PublicationLedger::new(db.writer.clone())
            .get(seeded.request_id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(mint_count(&db.writer).await, 0);

    db.drop_database().await;
}
