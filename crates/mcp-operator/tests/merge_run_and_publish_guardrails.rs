//! MAMBO-4757-01-MCPMERGERUN — governed Foreman `merge_run` and the
//! server-side agent publish guardrails.
//!
//! The offline tests exercise the public seams that need no database:
//! catalog registration, dispatch routing (including the absence of any
//! agent-reachable `merge approve`), and the shared evaluation helper's
//! fail-closed prerequisite handling.
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06, the
//! `tests/mcp_writes_postgres.rs` precedent) every database-backed test
//! provisions its own scratch database from
//! `MAMBO_TEST_ADMIN_DATABASE_URL`, applies the full production migration
//! set via `MAMBO_TEST_MIGRATE_DATABASE_URL`, exercises the server through
//! its production pools over `MAMBO_TEST_WRITER_DATABASE_URL`, then drops
//! the database and asserts zero residue. No test ever touches a database
//! named `factory`.

use std::future::Future;
use std::panic;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;

use artifact_store::{ArtifactStore, Provenance};
use chrono::TimeZone as _;
use contracts::{ModelInvocation, RiskTier, StageVerdict};
use dashboard::read_only_pool;
use evidence::EvidenceStore;
use mcp_operator::{Operator, ToolFailure, WriteConfig};
use orchestration::execution::machine::{
    CompletedStageRecord, EnvelopeIdentity, ExecStage, NamedDigest, RESULT_TREE_CLAIM_KEY,
    TerminalOutcome, build_terminal_envelope,
};
use orchestration::execution::persistence::{
    CompletionDisposition, ExecutionStateRepo, OperationOutput, PendingClaim,
};
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

/// The typed agent principal the server runs as in the agent assertions.
const AGENT: &str = "operator-agent/antigravity";
/// The typed human principal for the human-tier assertions.
const HUMAN: &str = "operator/mario-guerra";

// ---------------------------------------------------------------------
// Disposable scratch-database harness (MAMBO_TEST_*_DATABASE_URL
// convention, copied from tests/mcp_writes_postgres.rs).
// ---------------------------------------------------------------------

fn ensure_not_factory(database: &str, source: &str) -> Result<(), String> {
    if database.eq_ignore_ascii_case("factory") {
        Err(format!(
            "refusing to touch the `factory` database (named by {source}): \
             DB-backed tests must target a disposable scratch database"
        ))
    } else {
        Ok(())
    }
}

fn scratch_database_name() -> String {
    format!(
        "mambo_merge_run_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

fn retarget(url: &str, source: &str, database: &str) -> Result<String, String> {
    ensure_not_factory(database, "the harness retarget name")?;
    let (prefix, tail) = url
        .rsplit_once('/')
        .ok_or_else(|| format!("{source} must hold a PostgreSQL URL with a database path"))?;
    let (dbname, query) = match tail.split_once('?') {
        Some((dbname, query)) => (dbname, Some(query)),
        None => (tail, None),
    };
    ensure_not_factory(dbname, source)?;
    Ok(match query {
        Some(query) => format!("{prefix}/{database}?{query}"),
        None => format!("{prefix}/{database}"),
    })
}

fn guarded_url(environment: &str, database: &str) -> String {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    match retarget(&url, environment, database) {
        Ok(url) => url,
        Err(message) => panic!("{message}"),
    }
}

struct ScratchDb {
    migrate: PgPool,
    writer: PgPool,
    writer_url: String,
}

type TestBody = Pin<Box<dyn Future<Output = ()> + Send>>;

async fn try_in_scratch_database(
    test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static,
) -> Result<(), tokio::task::JoinError> {
    let database = scratch_database_name();
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    let migrate_url = guarded_url("MAMBO_TEST_MIGRATE_DATABASE_URL", &database);
    let writer_url = guarded_url("MAMBO_TEST_WRITER_DATABASE_URL", &database);

    let outcome = tokio::spawn(async move {
        let migrate = PgPool::connect(&migrate_url).await.expect("migrate pool");
        for sql in [
            include_str!("../../evidence/migrations/0001_evidence_store.sql"),
            include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
            include_str!("../../model-gateway/migrations/0002_daily_spend_ledger.sql"),
            include_str!("../../model-gateway/migrations/0003_reservation_rows.sql"),
            include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
            include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
            include_str!("../../approvals/migrations/0001_approvals.sql"),
            include_str!("../../orchestration/migrations/0001_execution_state.sql"),
            include_str!("../../orchestration/migrations/0002_execution_dispatches.sql"),
            include_str!("../../orchestration/migrations/0003_stage_transcripts.sql"),
            include_str!("../../gh/migrations/0001_credential_audit.sql"),
            include_str!("../../gh/migrations/0002_publication_target.sql"),
            include_str!("../../intake/migrations/0001_intake_records.sql"),
            include_str!("../../intake/migrations/0002_declared_ticket_path.sql"),
            include_str!("../../run-state/migrations/0001_run_state.sql"),
            include_str!("../../mambo-cli/migrations/0001_operator_actions.sql"),
            include_str!("../../mambo-cli/migrations/0002_request_measures.sql"),
        ] {
            sqlx::raw_sql(sql)
                .execute(&migrate)
                .await
                .expect("migrate: apply migration to the scratch database");
        }
        let writer = PgPool::connect(&writer_url).await.expect("writer pool");
        test(ScratchDb {
            migrate,
            writer,
            writer_url,
        })
        .await;
    })
    .await;

    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&mut admin)
        .await
        .unwrap_or_else(|error| panic!("cleanup: drop scratch database {database}: {error}"));
    let residue: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
            .bind(&database)
            .fetch_one(&mut admin)
            .await
            .expect("residue-check: query pg_database");
    assert_eq!(
        residue, 0,
        "residue-check: scratch database {database} still exists after teardown"
    );
    outcome
}

async fn in_scratch_database(test: impl FnOnce(ScratchDb) -> TestBody + Send + 'static) {
    if let Err(error) = try_in_scratch_database(test).await {
        match error.try_into_panic() {
            Ok(payload) => panic::resume_unwind(payload),
            Err(error) => panic!("test: mcp-operator merge_run test task failed: {error}"),
        }
    }
}

// ---------------------------------------------------------------------
// Server construction (mirrors the production `Operator::from_env`
// wiring with every input injected).
// ---------------------------------------------------------------------

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

fn workdir(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "mcp_merge_run_{label}_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn drop_workdir(dir: &Path) {
    std::fs::remove_dir_all(dir).ok();
}

fn test_identity_policy(dir: &Path) -> PathBuf {
    let path = dir.join("identity.v1.toml");
    std::fs::write(
        &path,
        r#"version = 1

[[principals]]
id = "operator/mario-guerra"
kind = "operator"
description = "test human operator principal"
roles = ["operator"]

[[principals]]
id = "operator-agent/antigravity"
kind = "operator-agent"
description = "test operator-agent principal"
roles = ["operator"]

[[roles]]
name = "operator"
actions = ["approve", "revoke", "resolve-escalation"]
"#,
    )
    .unwrap();
    path
}

fn write_config(
    db: &ScratchDb,
    dir: &Path,
    principal: &str,
    local_repository: Option<&Path>,
) -> WriteConfig {
    WriteConfig {
        principal: principal.to_owned(),
        verb_policy_path: repo_root().join("config/operator-verbs.v1.toml"),
        identity_policy_path: test_identity_policy(dir),
        checkout_root: None,
        writer_url: db.writer_url.clone(),
        intake_url: "http://127.0.0.1:9".to_owned(),
        intake_token: None,
        repository_slug: "example/repo".to_owned(),
        local_publish_repository: local_repository
            .map(|path| path.to_str().expect("utf-8 local target").to_owned()),
        stage_contract_root: None,
    }
}

fn write_operator(db: &ScratchDb, config: WriteConfig) -> Operator {
    let pool = read_only_pool(&db.writer_url).expect("parseable scratch writer URL");
    Operator::new(pool, None, vec![db.writer_url.clone()])
        .with_writes(config, db.writer.clone())
        .expect("write surface arms")
}

async fn call(operator: &Operator, name: &str, args: Value) -> Result<Value, ToolFailure> {
    let arguments = args.as_object().cloned().unwrap_or_default();
    operator
        .dispatch(name, &arguments)
        .await
        .unwrap_or_else(|| panic!("{name} must be a routable tool"))
}

async fn call_ok(operator: &Operator, name: &str, args: Value) -> Value {
    call(operator, name, args)
        .await
        .unwrap_or_else(|failure| panic!("{name} must succeed, got {failure:?}"))
}

fn refusal_of(outcome: Result<Value, ToolFailure>, context: &str) -> String {
    match outcome {
        Err(ToolFailure::Refused { detail }) => detail,
        other => panic!("{context}: expected a governed refusal, got {other:?}"),
    }
}

/// Every operator-action audit row for one verb, oldest first:
/// `(principal, verb, arguments_digest, outcome, reason, request_id)`.
async fn audit_rows_for(
    db: &ScratchDb,
    verb: &str,
) -> Vec<(String, String, String, String, String, Option<String>)> {
    sqlx::query_as::<_, (String, String, String, String, String, Option<String>)>(
        "SELECT principal, verb, arguments_digest, outcome, reason, request_id \
         FROM operator_action_records WHERE verb = $1 ORDER BY recorded_at, action_id",
    )
    .bind(verb)
    .fetch_all(&db.migrate)
    .await
    .expect("audit rows")
}

async fn evidence_count_for(db: &ScratchDb, request_id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*)::bigint FROM evidence_records WHERE request_id = $1::uuid",
    )
    .bind(request_id.to_string())
    .fetch_one(&db.migrate)
    .await
    .expect("evidence count")
}

async fn run_state_count(db: &ScratchDb) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*)::bigint FROM run_state")
        .fetch_one(&db.migrate)
        .await
        .expect("run-state count")
}

async fn publication_count_for(db: &ScratchDb, request_id: Uuid) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*)::bigint FROM publication_records WHERE request_id = $1::uuid",
    )
    .bind(request_id.to_string())
    .fetch_one(&db.migrate)
    .await
    .expect("publication count")
}

// ---------------------------------------------------------------------
// Local bare publication target + result-tree archive.
// ---------------------------------------------------------------------

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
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

/// The published files: identical to the seeded base commit, so the
/// publication's changed set is empty and no scanner binary spawns.
fn published_files() -> Vec<(&'static str, &'static [u8])> {
    vec![
        ("README.md", b"# governed merge fixture\n".as_slice()),
        ("src/lib.rs", b"pub fn answer() -> u8 { 42 }\n".as_slice()),
    ]
}

/// Creates a bare target whose `main` holds exactly [`published_files`];
/// returns `(bare_path, base_sha)`.
fn seeded_local_target(root: &Path) -> (PathBuf, String) {
    let bare = root.join("target.git");
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    git(root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    for key in [
        "uploadpack.allowAnySHA1InWant",
        "uploadpack.allowTipSHA1InWant",
    ] {
        git(
            root,
            &["--git-dir", bare.to_str().unwrap(), "config", key, "true"],
        );
    }
    for (path, content) in published_files() {
        let file = seed.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, content).unwrap();
    }
    git(&seed, &["init", "-q"]);
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "seed"]);
    git(
        &seed,
        &["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"],
    );
    let base_sha = git(&seed, &["rev-parse", "HEAD"]);
    (bare, base_sha)
}

fn bare_refs(bare: &Path) -> String {
    git(
        bare.parent().expect("bare parent"),
        &["--git-dir", bare.to_str().unwrap(), "for-each-ref"],
    )
}

fn bare_head(bare: &Path, branch: &str) -> String {
    git(
        bare.parent().expect("bare parent"),
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "rev-parse",
            &format!("refs/heads/{branch}"),
        ],
    )
}

const BLOCK: usize = 512;

fn tar_entry(name: &str, mode: u32, data: &[u8]) -> Vec<u8> {
    let mut header = vec![0u8; BLOCK];
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[100..108].copy_from_slice(format!("{mode:07o}\0").as_bytes());
    header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
    header[156] = b'0';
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

fn result_tree_archive() -> Vec<u8> {
    let mut out = Vec::new();
    for (path, content) in published_files() {
        out.extend_from_slice(&tar_entry(path, 0o644, content));
    }
    out.extend_from_slice(&vec![0u8; 2 * BLOCK]);
    out
}

// ---------------------------------------------------------------------
// Green execution fixture: converged terminal with distinct code and
// review models, a passing test stage, and the result-tree claim the
// publication admission requires.
// ---------------------------------------------------------------------

fn invocation(provider: &str, model: &str) -> ModelInvocation {
    ModelInvocation {
        provider: provider.to_owned(),
        model: model.to_owned(),
        input_tokens: 10,
        cached_input_tokens: None,
        output_tokens: 5,
        cost_usd: Some(0.01),
        accounting: contracts::Accounting::GatewayMetered,
        imputation_method: None,
    }
}

fn completed_stage(
    stage: ExecStage,
    verdict: StageVerdict,
    artifacts: Vec<NamedDigest>,
    performer: Option<(&str, &str)>,
) -> CompletedStageRecord {
    CompletedStageRecord {
        stage,
        stage_id: Uuid::now_v7(),
        attempt: 1,
        verdict,
        started_at: chrono::Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
        ended_at: chrono::Utc.timestamp_opt(1_700_000_060, 0).unwrap(),
        inputs: vec![],
        artifacts,
        invocations: performer
            .map(|(provider, model)| vec![invocation(provider, model)])
            .unwrap_or_default(),
        performer: performer.map(|(_, model)| model.to_owned()),
        measures: vec![],
    }
}

/// Seeds one converged execution at the given declared risk tier and
/// review verdict, with a result-tree claim ready for local publication.
async fn seed_green_execution(
    pool: &PgPool,
    base_sha: &str,
    risk_tier: RiskTier,
    review_verdict: StageVerdict,
) -> Uuid {
    let request_id = Uuid::now_v7();
    let store = ArtifactStore::new(pool.clone());
    let ticket_digest = store
        .put(
            b"# MAMBO-4757-FIX: governed merge fixture ticket\n\nBody.\n",
            "text/markdown",
            Provenance::Factory,
        )
        .await
        .unwrap();
    let patch_digest = store
        .put(
            b"diff --git a/src/lib.rs b/src/lib.rs\n",
            "text/x-patch",
            Provenance::Factory,
        )
        .await
        .unwrap();
    let findings_digest = store
        .put(b"# review findings\n", "text/markdown", Provenance::Factory)
        .await
        .unwrap();
    let test_report_digest = store
        .put(
            b"{\"result\":\"pass\"}\n",
            "application/json",
            Provenance::Factory,
        )
        .await
        .unwrap();
    let result_tree_digest = store
        .put(
            &result_tree_archive(),
            "application/x-tar",
            Provenance::Factory,
        )
        .await
        .unwrap();

    let repo = ExecutionStateRepo::new(pool.clone());
    repo.insert_dispatched(
        request_id,
        "code",
        1,
        Uuid::now_v7(),
        std::slice::from_ref(&ticket_digest),
    )
    .await
    .unwrap();
    repo.complete_operation(
        request_id,
        "code",
        1,
        "report",
        CompletionDisposition::Completed,
        &[OperationOutput {
            name: "patch.v1".to_owned(),
            digest: patch_digest.clone(),
        }],
        &[PendingClaim {
            key: "request:code:patch.v1:attempt:1".to_owned(),
            digest: patch_digest.clone(),
        }],
    )
    .await
    .unwrap();
    repo.insert_dispatched(
        request_id,
        "review",
        1,
        Uuid::now_v7(),
        std::slice::from_ref(&patch_digest),
    )
    .await
    .unwrap();
    repo.complete_operation(
        request_id,
        "review",
        1,
        review_verdict.as_str(),
        CompletionDisposition::Completed,
        &[OperationOutput {
            name: "review.v1".to_owned(),
            digest: findings_digest.clone(),
        }],
        &[PendingClaim {
            key: "request:review:review.v1:attempt:1".to_owned(),
            digest: findings_digest.clone(),
        }],
    )
    .await
    .unwrap();
    repo.insert_dispatched(
        request_id,
        "test",
        1,
        Uuid::now_v7(),
        std::slice::from_ref(&patch_digest),
    )
    .await
    .unwrap();
    repo.complete_operation(
        request_id,
        "test",
        1,
        "pass",
        CompletionDisposition::Completed,
        &[
            OperationOutput {
                name: "test-report.v2".to_owned(),
                digest: test_report_digest.clone(),
            },
            OperationOutput {
                name: "result-tree.v1".to_owned(),
                digest: result_tree_digest.clone(),
            },
        ],
        &[
            PendingClaim {
                key: "request:test:test-report.v2:attempt:1".to_owned(),
                digest: test_report_digest.clone(),
            },
            PendingClaim {
                key: "request:test:result-tree.v1:attempt:1".to_owned(),
                digest: result_tree_digest.clone(),
            },
            PendingClaim {
                key: RESULT_TREE_CLAIM_KEY.to_owned(),
                digest: result_tree_digest.clone(),
            },
        ],
    )
    .await
    .unwrap();

    let stages = vec![
        completed_stage(
            ExecStage::Code,
            StageVerdict::Report,
            vec![NamedDigest::new("patch.v1", &patch_digest)],
            Some(("provider-code", "model-code")),
        ),
        completed_stage(
            ExecStage::Review,
            review_verdict,
            vec![NamedDigest::new("review.v1", &findings_digest)],
            Some(("provider-review", "model-review")),
        ),
        completed_stage(
            ExecStage::Test,
            StageVerdict::Pass,
            vec![
                NamedDigest::new("test-report.v2", &test_report_digest),
                NamedDigest::new("result-tree.v1", &result_tree_digest),
            ],
            None,
        ),
    ];
    let identity = EnvelopeIdentity {
        request_id,
        planning_request_id: Uuid::now_v7(),
        workflow_version: "execution-workflow.v1".to_owned(),
        policy_version: "policy.v1".to_owned(),
        target_refs: vec![format!("mario-guerra/mambo@{base_sha}")],
        risk_tier,
        budget_usd: 15.0,
        binding_measures: vec![
            format!("admission.decomposition_digest=sha256:{}", "8".repeat(64)),
            "admission.ticket_index=0".to_owned(),
            format!("admission.ticket_digest={ticket_digest}"),
        ],
        consumption: None,
    };
    let envelope = build_terminal_envelope(
        &identity,
        &stages,
        &TerminalOutcome::Converged {
            result_tree_digest: result_tree_digest.clone(),
        },
    );
    let bytes = serde_json::to_vec(&envelope).expect("serializable terminal");
    EvidenceStore::new(pool.clone())
        .append(&bytes)
        .await
        .expect("green terminal appends");
    request_id
}

/// Seeds one published execution directly for merge-policy tests: a
/// publication branch off `main` with a production-source change (actual
/// tier T2), the terminal evidence the merge engine reads, and the
/// durable publication record. Bypasses publication admission's scanner
/// binaries, exactly as `crates/merge/tests/merge_postgres.rs` does, so
/// the merge verdict is the only variable under test.
async fn seed_published_execution(
    work_root: &Path,
    bare: &Path,
    base_sha: &str,
    pool: &PgPool,
    risk_tier: RiskTier,
    review_verdict: StageVerdict,
) -> Uuid {
    let request_id = Uuid::now_v7();
    let branch = format!("mambo/{request_id}");
    let seed = work_root.join("seed");
    git(&seed, &["checkout", "-q", "-B", &branch, base_sha]);
    std::fs::write(
        seed.join("src/lib.rs"),
        format!("pub fn answer() -> u8 {{ 42 }} // {request_id}\n"),
    )
    .unwrap();
    git(&seed, &["add", "src/lib.rs"]);
    git(
        &seed,
        &["commit", "-q", "-m", &format!("publication {request_id}")],
    );
    git(
        &seed,
        &[
            "push",
            "-q",
            bare.to_str().unwrap(),
            &format!("HEAD:refs/heads/{branch}"),
        ],
    );
    let head_sha = git(&seed, &["rev-parse", "HEAD"]);

    let result_tree_digest = format!("sha256:{:064x}", request_id.as_u128());
    let patch_digest = format!("sha256:{}", "1".repeat(64));
    let findings_digest = format!("sha256:{}", "2".repeat(64));
    let test_report_digest = format!("sha256:{}", "3".repeat(64));
    let stages = vec![
        completed_stage(
            ExecStage::Code,
            StageVerdict::Report,
            vec![NamedDigest::new("patch.v1", &patch_digest)],
            Some(("provider-code", "model-code")),
        ),
        completed_stage(
            ExecStage::Review,
            review_verdict,
            vec![NamedDigest::new("review.v1", &findings_digest)],
            Some(("provider-review", "model-review")),
        ),
        completed_stage(
            ExecStage::Test,
            StageVerdict::Pass,
            vec![
                NamedDigest::new("test-report.v2", &test_report_digest),
                NamedDigest::new("result-tree.v1", &result_tree_digest),
            ],
            None,
        ),
    ];
    let identity = EnvelopeIdentity {
        request_id,
        planning_request_id: Uuid::now_v7(),
        workflow_version: "execution-workflow.v1".to_owned(),
        policy_version: "policy.v1".to_owned(),
        target_refs: vec![format!("mario-guerra/mambo@{base_sha}")],
        risk_tier,
        budget_usd: 15.0,
        binding_measures: vec![
            format!("admission.decomposition_digest=sha256:{}", "8".repeat(64)),
            "admission.ticket_index=0".to_owned(),
            format!("admission.ticket_digest=sha256:{}", "4".repeat(64)),
        ],
        consumption: None,
    };
    let envelope = build_terminal_envelope(
        &identity,
        &stages,
        &TerminalOutcome::Converged {
            result_tree_digest: result_tree_digest.clone(),
        },
    );
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&envelope).expect("serializable terminal"))
        .await
        .expect("terminal evidence appends");
    sqlx::query(
        "INSERT INTO publication_records \
         (request_id, result_tree_digest, branch, head_sha, target) \
         VALUES ($1::uuid, $2, $3, $4, 'local')",
    )
    .bind(request_id.to_string())
    .bind(&result_tree_digest)
    .bind(&branch)
    .bind(&head_sha)
    .execute(pool)
    .await
    .expect("publication record inserts");
    request_id
}

// ---------------------------------------------------------------------
// Offline seams: catalog registration, dispatch routing, no merge
// approve, and the shared evaluation helper's refusals.
// ---------------------------------------------------------------------

#[test]
fn catalog_registers_merge_run_as_an_additive_governed_write_tool() {
    use mcp_operator::catalog;
    let tools = catalog();
    let merge = tools
        .iter()
        .find(|tool| tool.name == "merge_run")
        .expect("merge_run is catalogued");
    let annotations = merge.annotations.as_ref().expect("annotations");
    assert_eq!(annotations.read_only_hint, Some(false));
    assert_eq!(annotations.destructive_hint, Some(true));
    let schema = merge.input_schema.as_ref();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .expect("properties");
    assert_eq!(properties["request_id"]["type"], "string");
    assert_eq!(properties["dry_run"]["type"], "boolean");
    assert!(
        schema
            .get("required")
            .and_then(Value::as_array)
            .expect("required list")
            .iter()
            .any(|value| value == "request_id"),
        "request_id is required: {schema:?}"
    );
    let description = merge.description.as_deref().unwrap_or_default();
    assert!(description.contains("dry_run"), "{description}");
    assert!(
        description.contains("never exposes or invokes `merge approve`"),
        "{description}"
    );
    assert!(
        tools.iter().all(|tool| tool.name != "merge_approve"),
        "no merge approve tool is exposed"
    );
    // The documented agent local-publish relaxation is in the publish
    // tool's contract.
    let publish = tools
        .iter()
        .find(|tool| tool.name == "publish_run")
        .expect("publish_run is catalogued");
    let publish_description = publish.description.as_deref().unwrap_or_default();
    assert!(
        publish_description.contains("local") && publish_description.contains("T0"),
        "publish_run must document the agent local T0-T2 bound: {publish_description}"
    );
}

#[tokio::test]
async fn merge_run_dispatch_routes_and_writes_need_an_armed_surface() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused@127.0.0.1:1/unused")
        .expect("lazy pool");
    let operator = Operator::new(pool, None, vec![]);
    let args = json!({ "request_id": "019b0000-0000-7000-8000-0000000a4757" });
    let arguments = args.as_object().cloned().expect("object args");
    match operator.dispatch("merge_run", &arguments).await {
        Some(Err(ToolFailure::Unavailable { detail })) => {
            assert!(detail.contains("no write surface"), "{detail}");
        }
        other => panic!("merge_run without a write surface must refuse Unavailable, got {other:?}"),
    }
    assert!(
        operator
            .dispatch("merge_approve", &arguments)
            .await
            .is_none(),
        "merge approve is not routable"
    );
    assert!(
        operator
            .dispatch("merge_revert", &arguments)
            .await
            .is_none(),
        "merge revert is not routable"
    );
}

#[test]
fn dry_run_evaluate_helper_refuses_missing_prerequisites_offline() {
    let invalid =
        mambo_cli::merge::merge_evaluate_blocking("not-a-uuid", Some("postgres://unused"), None)
            .expect_err("an invalid request id refuses before any database read");
    let mambo_cli::merge::MergeRunRefusal::Engine { message, not_found } = invalid else {
        panic!("the evaluation helper only produces Engine refusals");
    };
    assert!(
        message.contains("invalid request id not-a-uuid"),
        "{message}"
    );
    assert!(!not_found);

    let missing_db = mambo_cli::merge::merge_evaluate_blocking(
        "019b0000-0000-7000-8000-0000000a4757",
        None,
        None,
    )
    .expect_err("a missing writer URL refuses");
    let mambo_cli::merge::MergeRunRefusal::Engine { message, .. } = missing_db else {
        panic!("the evaluation helper only produces Engine refusals");
    };
    assert_eq!(
        message,
        "merge refused: FACTORY_WRITER_DATABASE_URL is not set"
    );
}

// ---------------------------------------------------------------------
// DB-backed: merge_run governance, audit recording, merged/held/refused
// facts, dry-run purity, and audit-failure surfacing.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn merge_run_merges_permitted_publication_and_audits_one_row() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("merge_ok");
            let (bare, base_sha) = seeded_local_target(&work);
            let request_id = seed_published_execution(
                &work,
                &bare,
                &base_sha,
                &db.writer,
                RiskTier::T2,
                StageVerdict::Go,
            )
            .await;
            let operator = write_operator(&db, write_config(&db, &work, AGENT, Some(&bare)));
            let base_head = bare_head(&bare, "main");

            let merged = call_ok(
                &operator,
                "merge_run",
                json!({ "request_id": request_id.to_string() }),
            )
            .await;
            assert_eq!(merged["outcome"], "merged", "{merged}");
            assert_eq!(merged["dry_run"], false, "{merged}");
            assert_eq!(merged["merged"]["target_branch"], "main", "{merged}");
            assert_eq!(merged["verb"], "merge_run", "{merged}");
            assert_eq!(merged["principal"], AGENT, "{merged}");
            assert_eq!(merged["audit_recorded"], true, "{merged}");
            let merge_commit = merged["merged"]["merge_commit"]
                .as_str()
                .expect("merge commit");
            assert_ne!(
                bare_head(&bare, "main"),
                base_head,
                "the permitted merge landed on main"
            );
            assert_eq!(
                bare_head(&bare, "main"),
                merge_commit,
                "the reported merge commit is the landed main head"
            );

            // Exactly one audit row for this merge_run call, carrying the
            // principal, request identity, dry_run and outcome category.
            let rows = audit_rows_for(&db, "merge_run").await;
            assert_eq!(rows.len(), 1, "exactly one merge_run audit row: {rows:?}");
            let (principal, verb, digest, outcome, reason, audit_request) = &rows[0];
            assert_eq!(principal, AGENT);
            assert_eq!(verb, "merge_run");
            assert_eq!(
                audit_request.as_deref(),
                Some(request_id.to_string().as_str())
            );
            assert_eq!(
                digest,
                &mambo_cli::operator_actions::arguments_digest(
                    &json!({ "request_id": request_id.to_string() })
                )
            );
            assert_eq!(outcome, "accepted");
            assert!(reason.contains("outcome=merged"), "{reason}");
            assert!(reason.contains("dry_run=false"), "{reason}");
            drop_workdir(&work);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn merge_run_held_verdicts_and_t3_never_merge() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("merge_held");
            let (bare, base_sha) = seeded_local_target(&work);

            // T3 run: the agent's merge_run must return held without
            // touching main, whatever the bar file grants.
            let t3_request = seed_published_execution(
                &work,
                &bare,
                &base_sha,
                &db.writer,
                RiskTier::T3,
                StageVerdict::Go,
            )
            .await;
            let agent = write_operator(&db, write_config(&db, &work, AGENT, Some(&bare)));
            let main_before = bare_head(&bare, "main");
            let held_t3 = call_ok(
                &agent,
                "merge_run",
                json!({ "request_id": t3_request.to_string() }),
            )
            .await;
            assert_eq!(held_t3["outcome"], "held-for-human", "{held_t3}");
            assert_eq!(held_t3["effective_tier"], "T3", "{held_t3}");
            assert!(
                held_t3.get("merged").is_none(),
                "a T3 hold exposes no merge facts: {held_t3}"
            );
            assert_eq!(bare_head(&bare, "main"), main_before, "T3 never merges");

            // T2 run with a held review: the bar's unmet predicate parks it.
            let held_review = seed_published_execution(
                &work,
                &bare,
                &base_sha,
                &db.writer,
                RiskTier::T2,
                StageVerdict::Hold,
            )
            .await;
            let held = call_ok(
                &agent,
                "merge_run",
                json!({ "request_id": held_review.to_string() }),
            )
            .await;
            assert_eq!(held["outcome"], "held-for-human", "{held}");
            assert!(
                held["unmet"]
                    .as_array()
                    .expect("unmet list")
                    .iter()
                    .any(|predicate| predicate == "review-stage-go"),
                "the held facts name the unmet predicate: {held}"
            );
            assert!(
                held.get("merged").is_none(),
                "a held verdict exposes no merge facts: {held}"
            );
            assert_eq!(
                bare_head(&bare, "main"),
                main_before,
                "held verdict never merges"
            );

            // One audit row per merge_run call: two held outcomes.
            let rows = audit_rows_for(&db, "merge_run").await;
            assert_eq!(rows.len(), 2, "{rows:?}");
            for (principal, _, _, outcome, reason, _) in &rows {
                assert_eq!(principal, AGENT);
                assert_eq!(outcome, "refused");
                assert!(reason.contains("outcome=held-for-human"), "{reason}");
                assert!(reason.contains("dry_run=false"), "{reason}");
            }
            drop_workdir(&work);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn merge_run_dry_run_evaluates_without_merging_or_mutating_state() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("merge_dry_run");
            let (bare, base_sha) = seeded_local_target(&work);
            let request_id = seed_published_execution(
                &work,
                &bare,
                &base_sha,
                &db.writer,
                RiskTier::T2,
                StageVerdict::Go,
            )
            .await;
            let operator = write_operator(&db, write_config(&db, &work, AGENT, Some(&bare)));

            let main_before = bare_head(&bare, "main");
            let evidence_before = evidence_count_for(&db, request_id).await;
            let run_state_before = run_state_count(&db).await;

            let dry = call_ok(
                &operator,
                "merge_run",
                json!({ "request_id": request_id.to_string(), "dry_run": true }),
            )
            .await;
            assert_eq!(dry["dry_run"], true, "{dry}");
            assert_eq!(dry["outcome"], "dry-run", "{dry}");
            assert_eq!(
                dry["verdict"]["request_id"],
                request_id.to_string(),
                "{dry}"
            );
            let decision = dry["verdict"]["decision"].as_str().expect("decision");
            assert!(
                decision == "sample-merge" || decision == "merge",
                "the dry run renders the bar's verdict: {dry}"
            );
            assert!(
                dry.get("merged").is_none(),
                "a dry run reports no merge facts: {dry}"
            );
            assert_eq!(
                bare_head(&bare, "main"),
                main_before,
                "dry run never merges"
            );
            assert_eq!(
                evidence_count_for(&db, request_id).await,
                evidence_before,
                "dry run records no verdict or merge evidence"
            );
            assert_eq!(
                run_state_count(&db).await,
                run_state_before,
                "dry run enqueues nothing"
            );

            let rows = audit_rows_for(&db, "merge_run").await;
            assert_eq!(rows.len(), 1, "{rows:?}");
            let (principal, _, digest, outcome, reason, audit_request) = &rows[0];
            assert_eq!(principal, AGENT);
            assert_eq!(
                audit_request.as_deref(),
                Some(request_id.to_string().as_str())
            );
            assert_eq!(
                digest,
                &mambo_cli::operator_actions::arguments_digest(
                    &json!({ "request_id": request_id.to_string(), "dry_run": true })
                )
            );
            assert_eq!(outcome, "accepted");
            assert!(reason.contains("outcome=dry-run"), "{reason}");
            assert!(reason.contains("dry_run=true"), "{reason}");
            drop_workdir(&work);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn merge_run_governance_denial_and_refused_outcome_audit_without_merging() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("merge_governance");
            let (bare, base_sha) = seeded_local_target(&work);
            let request_id = seed_published_execution(
                &work,
                &bare,
                &base_sha,
                &db.writer,
                RiskTier::T2,
                StageVerdict::Go,
            )
            .await;
            let agent = write_operator(&db, write_config(&db, &work, AGENT, Some(&bare)));
            let main_before = bare_head(&bare, "main");
            let evidence_before = evidence_count_for(&db, request_id).await;

            // A policy that marks merge_run human-only denies the agent
            // before any merge evaluation: structured refusal, no merge,
            // one refused audit row carrying the identity.
            let human_only = work.join("merge-human-only.toml");
            std::fs::write(
                &human_only,
                r#"schema_version = "operator-verbs.v1"

[verbs.merge_run]
min_tier = "human"
confirm = false

[agent_ceilings]
max_review_loop_grants = 2
max_accepted_escalations_per_utc_day = 5
allow_real_publish = true
"#,
            )
            .unwrap();
            let mut denied_config = write_config(&db, &work, AGENT, Some(&bare));
            denied_config.verb_policy_path = human_only;
            let denied = write_operator(&db, denied_config);
            let detail = refusal_of(
                call(
                    &denied,
                    "merge_run",
                    json!({ "request_id": request_id.to_string() }),
                )
                .await,
                "governance denial of merge_run",
            );
            assert!(detail.contains("requires tier human"), "{detail}");
            assert_eq!(bare_head(&bare, "main"), main_before, "denial never merges");
            assert_eq!(
                evidence_count_for(&db, request_id).await,
                evidence_before,
                "denial appends no evidence"
            );
            let rows = audit_rows_for(&db, "merge_run").await;
            assert_eq!(rows.len(), 1, "{rows:?}");
            let (principal, _, _, outcome, reason, audit_request) = &rows[0];
            assert_eq!(principal, AGENT);
            assert_eq!(outcome, "refused");
            assert!(reason.contains("requires tier human"), "{reason}");
            assert_eq!(
                audit_request.as_deref(),
                Some(request_id.to_string().as_str())
            );

            // An unknown request has no evidence/publication: merge_run
            // returns structured refused facts (not a merge) and records
            // the refused outcome.
            let unknown = Uuid::now_v7();
            let refused = call_ok(
                &agent,
                "merge_run",
                json!({ "request_id": unknown.to_string() }),
            )
            .await;
            assert_eq!(refused["outcome"], "refused", "{refused}");
            assert_eq!(refused["kind"], "engine", "{refused}");
            assert!(refused.get("merged").is_none(), "{refused}");
            assert_eq!(
                bare_head(&bare, "main"),
                main_before,
                "refusal never merges"
            );

            let rows = audit_rows_for(&db, "merge_run").await;
            assert_eq!(rows.len(), 2, "{rows:?}");
            let (principal, _, _, outcome, reason, audit_request) = &rows[1];
            assert_eq!(principal, AGENT);
            assert_eq!(outcome, "refused");
            assert!(reason.contains("outcome=refused"), "{reason}");
            assert!(reason.contains("dry_run=false"), "{reason}");
            assert_eq!(audit_request.as_deref(), Some(unknown.to_string().as_str()));
            drop_workdir(&work);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn merge_run_audit_write_failure_is_surfaced_never_reported_as_success() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("merge_audit_failure");
            let (bare, base_sha) = seeded_local_target(&work);
            let request_id = seed_published_execution(
                &work,
                &bare,
                &base_sha,
                &db.writer,
                RiskTier::T2,
                StageVerdict::Go,
            )
            .await;

            // A write surface whose audit pool cannot reach any database:
            // evaluation still runs over `config.writer_url`, but the
            // audit insert fails, so the call must not report success.
            let pool = read_only_pool(&db.writer_url).expect("read pool");
            let dead_writer = sqlx::postgres::PgPoolOptions::new()
                .max_connections(1)
                .connect_lazy("postgres://nobody@127.0.0.1:1/unreachable")
                .expect("lazy dead audit pool");
            let config = write_config(&db, &work, AGENT, Some(&bare));
            let unauditable = Operator::new(pool, None, vec![db.writer_url.clone()])
                .with_writes(config, dead_writer)
                .expect("write surface arms");
            let detail = refusal_of(
                call(
                    &unauditable,
                    "merge_run",
                    json!({ "request_id": request_id.to_string(), "dry_run": true }),
                )
                .await,
                "merge_run with an unwritable audit table",
            );
            assert!(
                detail.contains("audit record could not be written"),
                "the audit failure is surfaced: {detail}"
            );
            assert!(
                detail.contains("outcome=dry-run"),
                "the unrecorded outcome is named: {detail}"
            );
            assert!(
                audit_rows_for(&db, "merge_run").await.is_empty(),
                "no audit row exists when the writer was unreachable"
            );
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// DB-backed: Tier::Agent publish guardrails.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn agent_real_publish_is_permitted_for_local_t0_t2_without_a_token() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("agent_publish_t0_t2");
            let (bare, base_sha) = seeded_local_target(&work);
            let agent = write_operator(&db, write_config(&db, &work, AGENT, Some(&bare)));
            for risk_tier in [RiskTier::T0, RiskTier::T1, RiskTier::T2] {
                let request_id =
                    seed_green_execution(&db.writer, &base_sha, risk_tier, StageVerdict::Go).await;
                let published = call_ok(
                    &agent,
                    "publish_run",
                    json!({
                        "request_id": request_id.to_string(),
                        "target": "local",
                        "dry_run": false,
                    }),
                )
                .await;
                assert_eq!(published["dry_run"], false, "{risk_tier:?}: {published}");
                assert_eq!(
                    published["publication"]["status"], "published",
                    "{risk_tier:?}: {published}"
                );
                assert_eq!(
                    published["publication"]["target"], "local",
                    "{risk_tier:?}: {published}"
                );
                assert_eq!(
                    publication_count_for(&db, request_id).await,
                    1,
                    "{risk_tier:?} publication recorded"
                );
                let branch = format!("mambo/{request_id}");
                assert!(
                    bare_refs(&bare).contains(&branch),
                    "{risk_tier:?} publication branch pushed: {}",
                    bare_refs(&bare)
                );
            }
            let rows = audit_rows_for(&db, "publish_run").await;
            assert_eq!(rows.len(), 3, "{rows:?}");
            for (principal, _, _, outcome, _, _) in &rows {
                assert_eq!(principal, AGENT);
                assert_eq!(outcome, "accepted");
            }
            drop_workdir(&work);
        })
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn agent_real_publish_refuses_github_and_t3_while_human_tier_may_publish_t3() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("agent_publish_guard");
            let (bare, base_sha) = seeded_local_target(&work);
            let agent = write_operator(&db, write_config(&db, &work, AGENT, Some(&bare)));

            // github target: refused server-side for an agent even though
            // operator-verbs.v1 permits agent tier; no publication record
            // or branch exists afterwards.
            let github_request =
                seed_green_execution(&db.writer, &base_sha, RiskTier::T2, StageVerdict::Go).await;
            let github_detail = refusal_of(
                call(
                    &agent,
                    "publish_run",
                    json!({
                        "request_id": github_request.to_string(),
                        "target": "github",
                        "dry_run": false,
                    }),
                )
                .await,
                "agent github real publish",
            );
            assert!(
                github_detail.contains("github"),
                "the refusal names the target: {github_detail}"
            );
            assert!(
                github_detail.contains("human tier"),
                "the refusal requires human tier: {github_detail}"
            );
            assert_eq!(publication_count_for(&db, github_request).await, 0);
            assert!(!bare_refs(&bare).contains(&format!("mambo/{github_request}")));

            // T3 local target: refused for an agent, nothing pushed or
            // recorded, one refused audit row.
            let t3_request =
                seed_green_execution(&db.writer, &base_sha, RiskTier::T3, StageVerdict::Go).await;
            let t3_detail = refusal_of(
                call(
                    &agent,
                    "publish_run",
                    json!({
                        "request_id": t3_request.to_string(),
                        "target": "local",
                        "dry_run": false,
                    }),
                )
                .await,
                "agent T3 real publish",
            );
            assert!(t3_detail.contains("T3"), "{t3_detail}");
            assert_eq!(publication_count_for(&db, t3_request).await, 0);
            let t3_branch = format!("mambo/{t3_request}");
            assert!(
                !bare_refs(&bare).contains(&t3_branch),
                "a refused T3 publish never pushes: {}",
                bare_refs(&bare)
            );

            let rows = audit_rows_for(&db, "publish_run").await;
            assert_eq!(rows.len(), 2, "{rows:?}");
            for (principal, _, _, outcome, reason, _) in &rows {
                assert_eq!(principal, AGENT);
                assert_eq!(outcome, "refused");
                assert!(
                    reason.contains("github") || reason.contains("T3"),
                    "{reason}"
                );
            }

            // The same T3 run published by a human principal succeeds:
            // the guard bounds agents only.
            let human = write_operator(&db, write_config(&db, &work, HUMAN, Some(&bare)));
            let published = call_ok(
                &human,
                "publish_run",
                json!({
                    "request_id": t3_request.to_string(),
                    "target": "local",
                    "dry_run": false,
                }),
            )
            .await;
            assert_eq!(published["dry_run"], false, "{published}");
            assert_eq!(publication_count_for(&db, t3_request).await, 1);
            assert!(bare_refs(&bare).contains(&t3_branch));
            let human_rows = audit_rows_for(&db, "publish_run").await;
            assert_eq!(human_rows.len(), 3, "{human_rows:?}");
            assert_eq!(human_rows[2].0, HUMAN);
            assert_eq!(human_rows[2].3, "accepted");
            drop_workdir(&work);
        })
    })
    .await;
}
