//! Disposable-PostgreSQL conformance for the MAMBO-5-09 governed write
//! verbs: CLI/MCP disposition parity through the shared library (AC1),
//! server-enforced re-arm eligibility (AC2), mandatory non-trivial
//! rationale with CAS persistence (AC3), tier enforcement with an
//! audit-recorded refusal (AC4), the single-use confirm token around a
//! real local publication (AC5), and the fail-closed verb policy that
//! refuses every write while reads keep working (AC6).
//!
//! `#[ignore]`d: per the disposable-database convention (E3-06, the
//! `tests/mcp_postgres.rs` precedent) every test provisions its own
//! scratch database from `MAMBO_TEST_ADMIN_DATABASE_URL`, applies the
//! full production migration set via `MAMBO_TEST_MIGRATE_DATABASE_URL`,
//! exercises the server through its production pools over
//! `MAMBO_TEST_WRITER_DATABASE_URL`, then drops the database and asserts
//! zero residue. No test here ever touches a database named `factory`.
//!
//! Fixtures come from the established seams: the closure lineage
//! builders mirror `crates/mambo-cli/tests/closure_flow.rs` and the
//! escalated-execution/publication fixtures mirror
//! `crates/mambo-cli/tests/resume_flow.rs`.

use std::future::Future;
use std::io::{Read, Write};
use std::panic;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Command;

use approvals::Approvals;
use artifact_store::{ArtifactStore, Provenance};
use chrono::TimeZone as _;
use contracts::{
    EvidenceConsumptionV2, EvidenceEnvelopeV2, ModelInvocation, OutcomeStatus, RiskTier,
    StageVerdict,
};
use dashboard::read_only_pool;
use evidence::EvidenceStore;
use mcp_operator::{Operator, ToolFailure, WriteConfig};
use orchestration::consumption::consume_verified;
use orchestration::execution::engine::{
    DriverFailure, DriverStageOutcome, StageAccounting, StageDriver,
};
use orchestration::execution::machine::{
    CompletedStageRecord, EnvelopeIdentity, ExecStage, NamedDigest, RESULT_TREE_CLAIM_KEY,
    StageDispatch, TerminalOutcome, build_terminal_envelope,
};
use orchestration::execution::persistence::{
    CompletionDisposition, ExecutionStateRepo, OperationOutput, PendingClaim,
};
use orchestration::execution::resume::{ResumeFacts, next_test_attempt, run_test_resume};
use orchestration::execution::tickets;
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

/// The typed agent principal the server runs as in most tests.
const AGENT: &str = "operator-agent/triage";
/// The typed human principal for the human-tier assertions.
const HUMAN: &str = "operator/overseer";
/// The fixture approver carried by seeded approvals/consumptions (must
/// also exist in the repository identity policy, which the publication
/// admission loads from the real checkout).
const APPROVER: &str = "operator/mario-guerra";
/// The dispatch/plan approval gate (`orchestration::autonomy`).
const DISPATCH_GATE: &str = "happy-gate";
const PARENT_ID: &str = "MAMBO-W9";

// ---------------------------------------------------------------------
// Disposable scratch-database harness (MAMBO_TEST_*_DATABASE_URL
// convention, copied from tests/mcp_postgres.rs).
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
        "mambo_mcp_writes_{}_{}",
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
        // The full production registry (crates/mambo-cli/src/migrate.rs),
        // in dependency order: the write verbs touch the execution,
        // approval, publication, intake, and operator-action schemas.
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
            Err(error) => panic!("test: mcp-operator write test task failed: {error}"),
        }
    }
}

// ---------------------------------------------------------------------
// Server construction: the production read pool plus the armed write
// surface, exactly as `Operator::from_env` wires it, with every input
// injected (no process environment mutation under `forbid(unsafe_code)`).
// ---------------------------------------------------------------------

/// The repository root of this worktree: the shipped verb policy and the
/// publication-side identity/scanner configuration resolve from here.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

/// A unique scratch directory under Cargo's integration-test tmp root.
fn workdir(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "mcp_writes_{label}_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn drop_workdir(dir: &Path) {
    std::fs::remove_dir_all(dir).ok();
}

/// Writes the test identity policy: both MCP principals and the fixture
/// approver hold the operator role; the risk-tiers policy engine holds
/// `approve` so T0-T2 re-arms auto-mint exactly as in production.
fn test_identity_policy(dir: &Path) -> PathBuf {
    let path = dir.join("identity.v1.toml");
    std::fs::write(
        &path,
        r#"version = 1

[[principals]]
id = "operator/overseer"
kind = "operator"
description = "test human operator principal"
roles = ["operator"]

[[principals]]
id = "operator-agent/triage"
kind = "operator-agent"
description = "test operator-agent principal"
roles = ["operator"]

[[principals]]
id = "operator/mario-guerra"
kind = "operator"
description = "fixture approver"
roles = ["operator"]

[[principals]]
id = "policy/risk-tiers-v0"
kind = "policy"
description = "risk-tiers policy engine"
roles = ["policy-engine"]

[[roles]]
name = "operator"
actions = ["approve", "revoke", "resolve-escalation"]

[[roles]]
name = "policy-engine"
actions = ["approve"]
"#,
    )
    .unwrap();
    path
}

/// A [`WriteConfig`] over the scratch database with the shipped default
/// verb policy and the test identity policy; tests override fields.
fn write_config(db: &ScratchDb, dir: &Path, principal: &str) -> WriteConfig {
    WriteConfig {
        principal: principal.to_owned(),
        verb_policy_path: repo_root().join("config/operator-verbs.v1.toml"),
        identity_policy_path: test_identity_policy(dir),
        checkout_root: None,
        writer_url: db.writer_url.clone(),
        ingress_url: None,
        intake_url: "http://127.0.0.1:9".to_owned(),
        intake_token: None,
        repository_slug: "example/repo".to_owned(),
        local_publish_repository: None,
        stage_contract_root: None,
    }
}

/// The system under test: production read-only pool plus the armed write
/// surface (the exact construction `Operator::from_env` performs).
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

/// Every operator-action audit row, oldest first.
async fn audit_rows(db: &ScratchDb) -> Vec<(String, String, String, String, String)> {
    sqlx::query_as::<_, (String, String, String, String, String)>(
        "SELECT principal, verb, arguments_digest, outcome, reason \
         FROM operator_action_records ORDER BY recorded_at, action_id",
    )
    .fetch_all(&db.migrate)
    .await
    .expect("audit rows")
}

// ---------------------------------------------------------------------
// Evidence-only escalated run (the resolve fixtures).
// ---------------------------------------------------------------------

/// Appends an escalated v2 execution terminal with the given gate and
/// defects; returns the request id.
async fn seed_escalated_evidence(pool: &PgPool, gate: &str, defects: Value) -> Uuid {
    let request_id = Uuid::now_v7();
    append_escalated_terminal(pool, request_id, gate, defects).await;
    request_id
}

async fn append_escalated_terminal(pool: &PgPool, execution_id: Uuid, gate: &str, defects: Value) {
    append_escalated_terminal_with_economics(pool, execution_id, gate, defects, 0.0, 0.0).await;
}

/// The same escalated v2 terminal with explicit economics facts — the
/// budget-class re-arm (gap #93) reads the spend at death and the
/// recorded utilization from here.
async fn append_escalated_terminal_with_economics(
    pool: &PgPool,
    execution_id: Uuid,
    gate: &str,
    defects: Value,
    model_cost_usd: f64,
    budget_utilization: f64,
) {
    let envelope = json!({
        "schema_version": "evidence-envelope.v2",
        "request_id": execution_id,
        "request_type": "execute",
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": model_cost_usd,
                       "budget_utilization": budget_utilization },
        "outcome": { "status": "escalated", "escalation": {
            "gate": gate, "iterations": 1, "defects": defects,
        }},
    });
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&envelope).expect("serializable terminal"))
        .await
        .expect("append escalated execution terminal");
}

// ---------------------------------------------------------------------
// Converged-plan lineage (closure_flow.rs precedent) for retry_execution.
// ---------------------------------------------------------------------

struct PlanFixture {
    planning_id: Uuid,
    plan_digest: String,
}

fn decomposition_text() -> String {
    format!(
        "# {PARENT_ID}: write-verb harness fixture plan\n\npreamble shared context\n\n\
         # {PARENT_ID}-A: first member\n\nbody of member A\n\n\
         # {PARENT_ID}-B: last member\n\nbody of member B\n"
    )
}

fn v0_stage(name: &str, artifacts: &[&str]) -> Value {
    json!({
        "stage_id": Uuid::now_v7(),
        "name": name,
        "kind": "deterministic",
        "verdict_kind": "report-only",
        "verdict": "report",
        "started_at": "2026-01-01T00:00:00Z",
        "ended_at": "2026-01-01T00:00:01Z",
        "attempts": 1,
        "artifacts": artifacts,
    })
}

/// Seeds the converged planning run: plan + decomposition + member
/// tickets in CAS, the v0 planning terminal, and the intake row the
/// execute path reads its pinned targets from.
async fn seed_plan(pool: &PgPool) -> PlanFixture {
    let planning_id = Uuid::now_v7();
    let artifacts = ArtifactStore::new(pool.clone());
    let plan_digest = artifacts
        .put(
            format!("the converged source plan for {planning_id}").as_bytes(),
            "text/markdown",
            Provenance::Factory,
        )
        .await
        .expect("seed: plan artifact");
    let decomposition = decomposition_text();
    let decomposition_digest = artifacts
        .put(
            decomposition.as_bytes(),
            "text/markdown",
            Provenance::Factory,
        )
        .await
        .expect("seed: decomposition artifact");
    let members = tickets::members(PARENT_ID, decomposition.as_bytes()).expect("fixture members");
    assert_eq!(members.len(), 2, "fixture declares two members");
    for member in &members {
        let digest = artifacts
            .put(&member.bytes, "text/markdown", Provenance::Factory)
            .await
            .expect("seed: member ticket artifact");
        assert_eq!(digest, member.digest, "CAS digest matches member digest");
    }

    let terminal = json!({
        "schema_version": "evidence-envelope.v0",
        "request_id": planning_id,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [
            v0_stage("architect", &[&plan_digest]),
            v0_stage("tickets", &[&decomposition_digest]),
        ],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": { "status": "pending" },
    });
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&terminal).expect("serializable terminal"))
        .await
        .expect("seed: planning terminal");

    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, \
         submitted_at, risk_tier, target_refs, policy_rule, policy_decision, disposition, \
         admitted_at) VALUES ($1::uuid, $2, $3, now(), 'T2', $4::jsonb, 'risk-tiers.v0', \
         'auto-proceed', 'admitted', now())",
    )
    .bind(planning_id.to_string())
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind(APPROVER)
    .bind(json!([format!("example/repo@{}", "a".repeat(40))]).to_string())
    .execute(pool)
    .await
    .expect("seed: intake record");

    PlanFixture {
        planning_id,
        plan_digest,
    }
}

/// Reserves one dispatch approval and consumes it under the execution
/// consumer key, then appends the escalated execution terminal: the
/// closure now parks on this dead execution.
async fn seed_parked_execution(
    pool: &PgPool,
    identity_policy: &identity::IdentityPolicy,
    fixture: &PlanFixture,
    gate: &str,
    defects: Value,
) -> Uuid {
    seed_parked_execution_with_economics(pool, identity_policy, fixture, gate, defects, 0.0, 0.0)
        .await
}

/// [`seed_parked_execution`] with explicit terminal economics, for the
/// budget-class re-arm fixtures (gap #93).
#[allow(clippy::too_many_arguments)]
async fn seed_parked_execution_with_economics(
    pool: &PgPool,
    identity_policy: &identity::IdentityPolicy,
    fixture: &PlanFixture,
    gate: &str,
    defects: Value,
    model_cost_usd: f64,
    budget_utilization: f64,
) -> Uuid {
    let approval_id = Approvals::new(pool.clone())
        .reserve(
            identity_policy,
            identity::Action::Approve,
            &fixture.planning_id.to_string(),
            DISPATCH_GATE,
            &fixture.plan_digest,
            APPROVER,
        )
        .await
        .expect("reserve dispatch approval");
    let execution_id = Uuid::now_v7();
    let consumer_key = format!(
        "execution:{execution_id}:{}:0:{}",
        fixture.planning_id, fixture.plan_digest
    );
    consume_verified(
        &Approvals::new(pool.clone()),
        &ArtifactStore::new(pool.clone()),
        &EvidenceStore::new(pool.clone()),
        &approval_id,
        &consumer_key,
        &fixture.plan_digest,
    )
    .await
    .expect("admission consumption");
    append_escalated_terminal_with_economics(
        pool,
        execution_id,
        gate,
        defects,
        model_cost_usd,
        budget_utilization,
    )
    .await;
    execution_id
}

// ---------------------------------------------------------------------
// Stub ingress (resume_flow.rs precedent): accepts HTTP POSTs and
// records their request lines.
// ---------------------------------------------------------------------

struct StubIngress {
    url: String,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    bodies: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    shutdown: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl StubIngress {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stub ingress");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let url = format!("http://{}", listener.local_addr().unwrap());
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let bodies = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread_requests = std::sync::Arc::clone(&requests);
        let thread_bodies = std::sync::Arc::clone(&bodies);
        let thread_shutdown = std::sync::Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(std::sync::atomic::Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        // On macOS the accepted socket inherits the
                        // listener's non-blocking flag: restore blocking
                        // reads so an early read cannot see WouldBlock,
                        // answer an unread request, and reset the client.
                        stream.set_nonblocking(false).ok();
                        stream
                            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
                            .ok();
                        let mut buffer = [0u8; 8192];
                        let mut collected = Vec::new();
                        while !collected.windows(4).any(|window| window == b"\r\n\r\n") {
                            match stream.read(&mut buffer) {
                                Ok(0) => break,
                                Ok(read) => collected.extend_from_slice(&buffer[..read]),
                                Err(_) => break,
                            }
                        }
                        let text = String::from_utf8_lossy(&collected);
                        let line = text.lines().next().unwrap_or_default().to_owned();
                        if line.starts_with("POST /EndpointIdentity/identity") {
                            // MAMBO-5-05 skew-guard traffic (resume_flow.rs
                            // precedent): answer with a revision equal to
                            // this test binary's so the guard passes;
                            // identity reads are not submissions and are
                            // not recorded.
                            let body = format!(
                                r#"{{"build_sha":"stub","wire_compat_revision":{}}}"#,
                                orchestration::build_identity::WIRE_COMPAT_REVISION
                            );
                            let response = format!(
                                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                                 content-length: {}\r\n\r\n{body}",
                                body.len()
                            );
                            stream.write_all(response.as_bytes()).ok();
                        } else {
                            if !line.is_empty() {
                                thread_requests.lock().unwrap().push(line);
                                // The submission body (the serialized
                                // ExecutionRequest): read to the declared
                                // content-length so the gap #93 raise
                                // measures can be asserted at the wire.
                                let header_end = collected
                                    .windows(4)
                                    .position(|window| window == b"\r\n\r\n")
                                    .map_or(collected.len(), |at| at + 4);
                                let declared = text
                                    .lines()
                                    .find_map(|header| {
                                        header
                                            .to_ascii_lowercase()
                                            .strip_prefix("content-length:")
                                            .map(|value| value.trim().parse::<usize>())
                                    })
                                    .and_then(Result::ok)
                                    .unwrap_or(0);
                                let mut body = collected[header_end..].to_vec();
                                while body.len() < declared {
                                    match stream.read(&mut buffer) {
                                        Ok(0) => break,
                                        Ok(read) => body.extend_from_slice(&buffer[..read]),
                                        Err(_) => break,
                                    }
                                }
                                thread_bodies
                                    .lock()
                                    .unwrap()
                                    .push(String::from_utf8_lossy(&body).into_owned());
                            }
                            stream
                                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n")
                                .ok();
                        }
                    }
                    Err(ref error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            url,
            requests,
            bodies,
            shutdown,
            handle: Some(handle),
        }
    }

    fn request_lines(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn request_bodies(&self) -> Vec<String> {
        self.bodies.lock().unwrap().clone()
    }
}

impl Drop for StubIngress {
    fn drop(&mut self) {
        self.shutdown
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            handle.join().ok();
        }
    }
}

// ---------------------------------------------------------------------
// Local publish target + result-tree archive (resume_flow.rs precedent).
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
        ("README.md", b"# resumed result\n".as_slice()),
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

// Strict ustar archive, the shape `git archive` emits.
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
// Escalated execution with durable patch + consumed dispatch approval
// (resume_flow.rs precedent) — the publishable fixture's starting state.
// ---------------------------------------------------------------------

struct EscalatedFixture {
    request_id: Uuid,
    escalated: EvidenceEnvelopeV2,
    patch_digest: String,
}

fn invocation() -> ModelInvocation {
    ModelInvocation {
        provider: "fake-provider".to_owned(),
        model: "fake-model".to_owned(),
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
    attempt: u32,
    verdict: StageVerdict,
    artifacts: Vec<NamedDigest>,
) -> CompletedStageRecord {
    CompletedStageRecord {
        stage,
        stage_id: Uuid::now_v7(),
        attempt,
        verdict,
        started_at: chrono::Utc.timestamp_opt(1_700_000_000, 0).unwrap(),
        ended_at: chrono::Utc.timestamp_opt(1_700_000_060, 0).unwrap(),
        inputs: vec![],
        artifacts,
        invocations: if stage == ExecStage::Test {
            Vec::new()
        } else {
            vec![invocation()]
        },
        performer: (stage != ExecStage::Test).then(|| "fake-model".to_owned()),
    }
}

/// Seeds the full durable context of an execution escalated at a
/// pre-test gate: CAS ticket + patch, the completed `code` operation
/// recording the patch, the consumed dispatch approval the terminal
/// narrates, and the escalated v2 terminal.
async fn seed_escalated_execution(pool: &PgPool, base_sha: &str) -> EscalatedFixture {
    let request_id = Uuid::now_v7();
    let store = ArtifactStore::new(pool.clone());
    let ticket_digest = store
        .put(
            b"# MAMBO-W9-FIX: publishable execution fixture ticket\n\nBody.\n",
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
    .bind(APPROVER)
    .execute(pool)
    .await
    .unwrap();

    let stages = vec![
        completed_stage(
            ExecStage::Code,
            1,
            StageVerdict::Report,
            vec![NamedDigest::new("patch.v1", &patch_digest)],
        ),
        completed_stage(
            ExecStage::Review,
            1,
            StageVerdict::Hold,
            vec![NamedDigest::new(
                "review.v1",
                &format!("sha256:{}", "2".repeat(64)),
            )],
        ),
    ];
    let escalated = build_terminal_envelope(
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
                consumed_at: chrono::Utc.timestamp_opt(1_699_999_999, 0).unwrap(),
            }),
        },
        &stages,
        &TerminalOutcome::Escalated {
            gate: "review".to_owned(),
            iterations: 1,
            defects: vec!["review-hold: the reviewer found an unaddressed defect".to_owned()],
        },
    );
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&escalated).unwrap())
        .await
        .expect("escalated terminal appends");
    EscalatedFixture {
        request_id,
        escalated,
        patch_digest,
    }
}

// Scripted stage driver for the resumed test dispatch.
struct ScriptedDriver {
    outcome: Option<DriverStageOutcome>,
}

impl StageDriver for ScriptedDriver {
    async fn run_stage(
        &mut self,
        _dispatch: &StageDispatch,
        _stage_id: Uuid,
    ) -> Result<DriverStageOutcome, DriverFailure> {
        Ok(self.outcome.take().expect("driver scripted for one stage"))
    }

    async fn stage_accounting(
        &mut self,
        _stage: ExecStage,
        _stage_id: Uuid,
    ) -> Result<StageAccounting, DriverFailure> {
        Ok(StageAccounting::default())
    }
}

/// Runs the resumed test through the production protocol with a passing
/// verdict over the CAS-stored result tree, minting the
/// `request:result-tree:v1` claim and the accepted terminal.
async fn mint_publishable_terminal(
    pool: &PgPool,
    fixture: &EscalatedFixture,
    disposition_digest: &str,
) -> String {
    let store = ArtifactStore::new(pool.clone());
    let claimed_digest = store
        .put(
            &result_tree_archive(),
            "application/x-tar",
            Provenance::Factory,
        )
        .await
        .unwrap();
    let test_command_digest = store
        .put(
            br#"{"commands":[{"argv":["cargo","test","--workspace"],"cwd":"crates"}]}"#,
            "application/json",
            Provenance::Factory,
        )
        .await
        .unwrap();
    let state = ExecutionStateRepo::new(pool.clone());
    let patch_digest = state
        .latest_completed_patch(fixture.request_id)
        .await
        .unwrap()
        .expect("the fixture recorded a patch");
    assert_eq!(patch_digest, fixture.patch_digest);
    let facts = ResumeFacts {
        escalated: fixture.escalated.clone(),
        disposition_digest: disposition_digest.to_owned(),
        patch_digest,
        test_command_digest,
        attempt: next_test_attempt(&fixture.escalated),
    };
    let evidence = EvidenceStore::new(pool.clone());
    let mut driver = ScriptedDriver {
        outcome: Some(DriverStageOutcome {
            verdict: StageVerdict::Pass,
            artifacts: vec![
                NamedDigest::new("test-report.v2", &format!("sha256:{}", "3".repeat(64))),
                NamedDigest::new("result-tree.v1", &claimed_digest),
            ],
            cleanup_failed: false,
        }),
    };
    run_test_resume(&facts, &mut driver, &state, &evidence)
        .await
        .expect("resume protocol completes");
    assert_eq!(
        state
            .claimed_digest(fixture.request_id, RESULT_TREE_CLAIM_KEY)
            .await
            .unwrap(),
        Some(claimed_digest.clone()),
        "the passing resume minted the publish-admission claim"
    );
    claimed_digest
}

const GOOD_RATIONALE: &str = "The sandbox image was missing a pinned toolchain; the defect is \
                              environmental and a fresh take is warranted.";

// MAMBO-8-03: the one-line reason that rides inside the v3 evidence
// envelope beside the ruling.
const GOOD_SUMMARY: &str = "the sandbox image was missing a pinned toolchain";

// ---------------------------------------------------------------------
// AC6: absent or malformed verb policy refuses every write verb with a
// policy error while read verbs keep working; refusals are audited.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn absent_or_malformed_policy_refuses_all_writes_while_reads_work() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("policy_fail_closed");
            let some_id = Uuid::now_v7().to_string();
            let write_args: Vec<(&str, Value)> = vec![
                ("submit_work", json!({ "ticket_path": "docs/t.md" })),
                (
                    "dispatch_execution",
                    json!({ "planning_request_id": some_id }),
                ),
                ("retry_execution", json!({ "planning_request_id": some_id })),
                (
                    "resolve_escalation",
                    json!({ "request_id": some_id, "decision": "reject",
                            "rationale_markdown": GOOD_RATIONALE,
                            "summary": GOOD_SUMMARY }),
                ),
                ("publish_run", json!({ "request_id": some_id })),
                (
                    "kill_run",
                    json!({ "request_id": some_id, "rationale_markdown": GOOD_RATIONALE }),
                ),
            ];

            // Absent policy file.
            let mut absent = write_config(&db, &work, HUMAN);
            absent.verb_policy_path = work.join("no-such-policy.toml");
            let operator = write_operator(&db, absent);
            for (verb, args) in &write_args {
                let detail = refusal_of(call(&operator, verb, args.clone()).await, verb);
                assert!(
                    detail.contains("every write verb is refused"),
                    "{verb}: {detail}"
                );
            }
            // Reads keep working on the same server.
            let runs = call_ok(&operator, "list_runs", json!({})).await;
            assert!(runs.get("runs").is_some(), "reads must keep working");

            // Malformed policy file.
            let malformed_path = work.join("malformed.toml");
            std::fs::write(&malformed_path, "schema_version = 42\n").unwrap();
            let mut malformed = write_config(&db, &work, HUMAN);
            malformed.verb_policy_path = malformed_path;
            let operator = write_operator(&db, malformed);
            for (verb, args) in &write_args {
                let detail = refusal_of(call(&operator, verb, args.clone()).await, verb);
                assert!(
                    detail.contains("every write verb is refused"),
                    "{verb}: {detail}"
                );
            }
            let runs = call_ok(&operator, "list_runs", json!({})).await;
            assert!(runs.get("runs").is_some(), "reads must keep working");

            // Every refused attempt was audit-recorded with the principal,
            // the verb, and the fail-closed reason.
            let rows = audit_rows(&db).await;
            assert_eq!(rows.len(), 12, "all twelve refusals recorded: {rows:?}");
            for (principal, _verb, digest, outcome, reason) in &rows {
                assert_eq!(principal, HUMAN);
                assert_eq!(outcome, "refused");
                assert!(reason.contains("every write verb is refused"), "{reason}");
                assert!(digest.starts_with("sha256:"), "{digest}");
            }
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// AC4: tier enforcement — an agent principal on a human-only verb is
// refused with an audited principal + reason; a human succeeds on the
// same fixture.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn tier_enforcement_refuses_agents_and_admits_humans_with_audit() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("tier_enforcement");
            // A custom policy marking resolve_escalation human-only
            // without the confirm escape hatch.
            let policy_path = work.join("human-only.toml");
            std::fs::write(
                &policy_path,
                r#"schema_version = "operator-verbs.v1"

[verbs.resolve_escalation]
min_tier = "human"
confirm = false

[agent_ceilings]
max_review_loop_grants = 2
max_accepted_escalations_per_utc_day = 5
allow_real_publish = false
"#,
            )
            .unwrap();
            let escalated = seed_escalated_evidence(
                &db.writer,
                "review",
                json!(["review-hold: fixture defect"]),
            )
            .await
            .to_string();
            let args = json!({
                "request_id": escalated,
                "decision": "reject",
                "rationale_markdown": GOOD_RATIONALE,
                "summary": GOOD_SUMMARY,
            });

            let mut agent_config = write_config(&db, &work, AGENT);
            agent_config.verb_policy_path = policy_path.clone();
            let agent = write_operator(&db, agent_config);
            let detail = refusal_of(
                call(&agent, "resolve_escalation", args.clone()).await,
                "agent on a human-only verb",
            );
            assert!(detail.contains("requires tier human"), "{detail}");
            assert!(detail.contains(AGENT), "{detail}");

            let mut human_config = write_config(&db, &work, HUMAN);
            human_config.verb_policy_path = policy_path;
            let human = write_operator(&db, human_config);
            let resolved = call_ok(&human, "resolve_escalation", args.clone()).await;
            assert_eq!(resolved["decision"], "reject");
            assert_eq!(resolved["principal"], HUMAN);
            assert_eq!(resolved["audit_recorded"], true);

            // The audit trail covers what the agent TRIED, not only what
            // succeeded: principal, verb, arguments digest, and reason.
            let rows = audit_rows(&db).await;
            assert_eq!(rows.len(), 2, "{rows:?}");
            let expected_digest = mambo_cli::operator_actions::arguments_digest(&args);
            let (principal, verb, digest, outcome, reason) = &rows[0];
            assert_eq!(principal, AGENT);
            assert_eq!(verb, "resolve_escalation");
            assert_eq!(digest, &expected_digest);
            assert_eq!(outcome, "refused");
            assert!(reason.contains("requires tier human"), "{reason}");
            let (principal, verb, digest, outcome, _reason) = &rows[1];
            assert_eq!(principal, HUMAN);
            assert_eq!(verb, "resolve_escalation");
            assert_eq!(digest, &expected_digest);
            assert_eq!(outcome, "accepted");
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// AC1 + AC3: resolve_escalation refuses empty/placeholder rationale;
// accepts a real one and CAS-persists it with the agent principal as
// the recorded approver — byte-identical to the CLI path through the
// shared library on a twin fixture.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn resolve_escalation_rationale_governance_and_cli_parity() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("resolve_parity");
            let operator = write_operator(&db, write_config(&db, &work, AGENT));
            let defects = json!(["review-hold: fixture defect"]);
            let mcp_request = seed_escalated_evidence(&db.writer, "review", defects.clone())
                .await
                .to_string();

            // Empty rationale: malformed arguments, nothing recorded.
            let empty = call(
                &operator,
                "resolve_escalation",
                json!({ "request_id": mcp_request, "decision": "reject",
                        "rationale_markdown": "   ", "summary": GOOD_SUMMARY }),
            )
            .await;
            assert!(
                matches!(empty, Err(ToolFailure::InvalidParams { .. })),
                "{empty:?}"
            );

            // Placeholder rationale: governed refusal, audit-recorded.
            let placeholder = refusal_of(
                call(
                    &operator,
                    "resolve_escalation",
                    json!({ "request_id": mcp_request, "decision": "reject",
                            "rationale_markdown": "TODO", "summary": GOOD_SUMMARY }),
                )
                .await,
                "placeholder rationale",
            );
            assert!(placeholder.contains("rationale"), "{placeholder}");

            // A real rationale resolves and CAS-persists the disposition
            // with the agent principal as the recorded approver.
            let rationale = format!("{GOOD_RATIONALE} (case {mcp_request})");
            let resolved = call_ok(
                &operator,
                "resolve_escalation",
                json!({ "request_id": mcp_request, "decision": "reject",
                        "rationale_markdown": rationale, "summary": GOOD_SUMMARY }),
            )
            .await;
            let mcp_digest = resolved["disposition_digest"].as_str().expect("digest");
            assert_eq!(resolved["principal"], AGENT);
            let stored = ArtifactStore::new(db.writer.clone())
                .get(mcp_digest)
                .await
                .unwrap()
                .expect("disposition document persists in the CAS");
            assert_eq!(stored.content, rationale.as_bytes());

            // AC1 parity: the CLI path is the same shared function; on a
            // twin fixture with identical inputs it produces an identical
            // disposition artifact and resolution record.
            let cli_request = seed_escalated_evidence(&db.writer, "review", defects)
                .await
                .to_string();
            let identity_policy =
                identity::IdentityPolicy::load(&test_identity_policy(&work)).unwrap();
            let cli_rationale = rationale.replace(&mcp_request, &cli_request);
            let mcp_rationale_bytes = rationale.replace(&cli_request, &mcp_request);
            assert_eq!(mcp_rationale_bytes, rationale);
            let (cli_digest, _seq, resume) = mambo_cli::resolve_escalation_inner(
                &db.writer,
                &identity_policy,
                &cli_request,
                mambo_cli::EscalationDecision::Reject,
                AGENT,
                cli_rationale.as_bytes(),
                "the twin fixture is refused for the same recorded reason",
                None,
                false,
                false,
                None,
            )
            .await
            .expect("the CLI path resolves the twin fixture");
            assert!(resume.is_none());

            let disposition_of = |request: &str| {
                let pool = db.writer.clone();
                let request = request.to_owned();
                async move {
                    let records = EvidenceStore::new(pool)
                        .get_by_request_id(&request)
                        .await
                        .unwrap();
                    let envelope: EvidenceEnvelopeV2 =
                        serde_json::from_slice(&records.last().unwrap().envelope).unwrap();
                    assert_eq!(envelope.outcome.status, OutcomeStatus::Rejected);
                    envelope.outcome.disposition.expect("disposition recorded")
                }
            };
            let mcp_disposition = disposition_of(&mcp_request).await;
            let cli_disposition = disposition_of(&cli_request).await;
            // Identical evidence/disposition for the same verb and inputs:
            // same approver, same decision shape, and digests that differ
            // only by the request id embedded in the rationale text.
            assert_eq!(mcp_disposition.author, AGENT);
            assert_eq!(cli_disposition.author, AGENT);
            assert_eq!(mcp_disposition.artifact_digest, mcp_digest);
            assert_eq!(cli_disposition.artifact_digest, cli_digest);
            assert_eq!(
                mcp_digest,
                artifact_store::digest(rationale.as_bytes()),
                "the MCP disposition digest is the canonical CAS digest"
            );
            assert_eq!(
                cli_digest,
                artifact_store::digest(cli_rationale.as_bytes()),
                "the CLI disposition digest is the canonical CAS digest"
            );
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-8-03 AC5: resolve_escalation REQUIRES `summary` with exactly the
// CLI's validation — absent is malformed arguments, a shapeless or
// ruling-only line is a governed refusal that states why, and a real
// reason is recorded verbatim inside the v3 envelope.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn resolve_escalation_requires_a_one_line_summary() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("resolve_summary");
            let operator = write_operator(&db, write_config(&db, &work, AGENT));
            let defects = json!(["review-hold: fixture defect"]);
            let request = seed_escalated_evidence(&db.writer, "review", defects)
                .await
                .to_string();
            let args = |summary: Option<&str>| {
                let mut args = json!({
                    "request_id": request,
                    "decision": "reject",
                    "rationale_markdown": GOOD_RATIONALE,
                });
                if let Some(summary) = summary {
                    args["summary"] = json!(summary);
                }
                args
            };

            // Absent or blank: malformed arguments, nothing recorded.
            for malformed in [None, Some("   ")] {
                match call(&operator, "resolve_escalation", args(malformed)).await {
                    Err(ToolFailure::InvalidParams { detail }) => {
                        assert!(detail.contains("summary"), "{detail}");
                    }
                    other => panic!("expected malformed arguments, got {other:?}"),
                }
            }

            // Multi-line, oversized, and ruling-only lines are refused,
            // each with its own stated reason.
            for (summary, expected) in [
                ("the probe writes\non a read path", "single line"),
                ("x".repeat(201).as_str(), "200"),
                ("reject", "reason"),
                ("Decision: reject", "reason"),
            ] {
                let refusal = refusal_of(
                    call(&operator, "resolve_escalation", args(Some(summary))).await,
                    "an unusable summary",
                );
                assert!(
                    refusal.contains(expected),
                    "refusal must say why: {refusal}"
                );
            }

            // Nothing above resolved anything: the escalation is untouched.
            let before = EvidenceStore::new(db.writer.clone())
                .get_by_request_id(&request)
                .await
                .unwrap();
            let latest: EvidenceEnvelopeV2 =
                serde_json::from_slice(&before.last().unwrap().envelope).unwrap();
            assert_eq!(latest.outcome.status, OutcomeStatus::Escalated);

            // A real reason resolves, and the envelope carries the exact
            // line the operator stated — trimmed, never reshaped.
            let stated = "  the probe writes on a read path and the batch is unbounded  ";
            let resolved = call_ok(&operator, "resolve_escalation", args(Some(stated))).await;
            assert_eq!(resolved["decision"], "reject");
            let records = EvidenceStore::new(db.writer.clone())
                .get_by_request_id(&request)
                .await
                .unwrap();
            let envelope: EvidenceEnvelopeV2 =
                serde_json::from_slice(&records.last().unwrap().envelope).unwrap();
            assert_eq!(envelope.schema_version, "evidence-envelope.v3");
            assert_eq!(
                envelope
                    .outcome
                    .disposition
                    .expect("disposition recorded")
                    .summary
                    .as_deref(),
                Some(stated.trim())
            );
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// AC2: retry_execution refuses a mixed budget+non-budget fixture with
// the gap #85 reason and resubmit guidance (MAMBO-6-03 AC3: the existing
// message, byte-for-byte); accepts a literal Tooling fixture and
// dispatches the re-arm through the shared driver (MAMBO-6-03 AC4: the
// Tooling lane is untouched).
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn retry_execution_enforces_server_side_rearm_eligibility() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("retry_eligibility");
            let ingress = StubIngress::start();
            let mut config = write_config(&db, &work, AGENT);
            config.ingress_url = Some(ingress.url.clone());
            let identity_policy =
                identity::IdentityPolicy::load(&config.identity_policy_path).unwrap();
            let operator = write_operator(&db, config);

            // Mixed budget + non-budget defects: the closure parks on a
            // dead execution whose diagnosis carries a budget stop AND an
            // accountable non-budget defect — refuse with gap #85
            // guidance (an exclusively-budget set now takes the gap #93
            // lane instead; see budget_class_rearm_requires_a_verified_budget_raise).
            let budget_plan = seed_plan(&db.writer).await;
            seed_parked_execution(
                &db.writer,
                &identity_policy,
                &budget_plan,
                "review",
                json!([
                    "stage-failure (BudgetTurnCap): review exhausted its turn cap",
                    "stage-failure (ModelOutput): malformed verdict",
                ]),
            )
            .await;
            let refusal = refusal_of(
                call(
                    &operator,
                    "retry_execution",
                    json!({ "planning_request_id": budget_plan.planning_id.to_string() }),
                )
                .await,
                "mixed budget-refusal fixture",
            );
            assert!(refusal.contains("not eligible to re-arm"), "{refusal}");
            assert!(refusal.contains("gap #85"), "{refusal}");
            assert!(refusal.contains("resubmi"), "{refusal}");

            // Literal Tooling fixture: resolve the escalation REJECT (the
            // re-armable disposition), then the retry dispatches through
            // the shared driver to the stub ingress.
            let tooling_plan = seed_plan(&db.writer).await;
            let dead_execution = seed_parked_execution(
                &db.writer,
                &identity_policy,
                &tooling_plan,
                "code",
                json!(["stage-failure (Tooling): sandbox image missing"]),
            )
            .await;
            call_ok(
                &operator,
                "resolve_escalation",
                json!({
                    "request_id": dead_execution.to_string(),
                    "decision": "reject",
                    "rationale_markdown": GOOD_RATIONALE,
                    "summary": GOOD_SUMMARY,
                }),
            )
            .await;
            let retried = call_ok(
                &operator,
                "retry_execution",
                json!({ "planning_request_id": tooling_plan.planning_id.to_string() }),
            )
            .await;
            assert_eq!(retried["status"], "dispatched", "{retried}");
            assert_eq!(retried["rearm_eligibility"]["action"], "retry");
            let reason = retried["rearm_eligibility"]["reason"]
                .as_str()
                .expect("reason");
            assert!(reason.contains("Tooling"), "{reason}");
            let execution_request_id = retried["execution_request_id"]
                .as_str()
                .expect("dispatched execution id");
            let lines = ingress.request_lines();
            assert_eq!(lines.len(), 1, "exactly one dispatch submission: {lines:?}");
            assert!(
                lines[0].contains(execution_request_id),
                "the submission names the re-armed execution: {lines:?}"
            );

            // Both attempts are in the audit: the refused budget re-arm
            // and the accepted tooling re-arm.
            let rows = audit_rows(&db).await;
            let retry_rows: Vec<_> = rows
                .iter()
                .filter(|(_, verb, ..)| verb == "retry_execution")
                .collect();
            assert_eq!(retry_rows.len(), 2, "{retry_rows:?}");
            assert_eq!(retry_rows[0].3, "refused");
            assert!(retry_rows[0].4.contains("gap #85"), "{}", retry_rows[0].4);
            assert_eq!(retry_rows[1].3, "accepted");
            drop_workdir(&work);
        })
    })
    .await;
}

/// The given stage's shipped contract, copied into `dir` with its
/// `budgets.cost_usd` replaced — the budget-raise fixtures (gap #93)
/// edit this copy exactly as an operator edits
/// `contracts/stages/<stage>.v0.json`, never the repository's values.
fn write_stage_contract(dir: &Path, stage: &str, cost_usd: f64) {
    let source = repo_root().join(format!("contracts/stages/{stage}.v0.json"));
    let mut contract: Value =
        serde_json::from_slice(&std::fs::read(&source).expect("shipped stage contract"))
            .expect("parseable stage contract");
    contract["budgets"]["cost_usd"] = json!(cost_usd);
    std::fs::write(
        dir.join(format!("{stage}.v0.json")),
        serde_json::to_vec_pretty(&contract).expect("serializable contract"),
    )
    .expect("write fixture stage contract");
}

// ---------------------------------------------------------------------
// MAMBO-6-03 (gap #93): an exclusively budget-class REJECT re-arms via
// retry_execution ONLY once the exhausted stage's contract budget is
// verifiably raised — without the raise the refusal names the stage, the
// exhausted figure, and the contract file, byte-identical to the CLI
// (AC2/AC5); with the raise the dispatch goes out with the raise facts
// recorded beside execution.retry_of in the submitted request (AC1).
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn budget_class_rearm_requires_a_verified_budget_raise() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("budget_rearm");
            let contract_dir = work.join("stages");
            std::fs::create_dir_all(&contract_dir).unwrap();
            let ingress = StubIngress::start();
            let mut config = write_config(&db, &work, AGENT);
            config.ingress_url = Some(ingress.url.clone());
            config.stage_contract_root = Some(contract_dir.clone());
            let identity_policy =
                identity::IdentityPolicy::load(&config.identity_policy_path).unwrap();
            let operator = write_operator(&db, config);

            // The dead take: review died exclusively on a budget stop
            // after spending $20.00 of a $20.00 ceiling (utilization 1.0),
            // and the operator records the accountable REJECT.
            let plan = seed_plan(&db.writer).await;
            let dead_execution = seed_parked_execution_with_economics(
                &db.writer,
                &identity_policy,
                &plan,
                "review",
                json!(["stage-failure (BudgetTurnCap): review exhausted its turn cap"]),
                20.0,
                1.0,
            )
            .await;
            call_ok(
                &operator,
                "resolve_escalation",
                json!({
                    "request_id": dead_execution.to_string(),
                    "decision": "reject",
                    "rationale_markdown": GOOD_RATIONALE,
                    "summary": GOOD_SUMMARY,
                }),
            )
            .await;

            // AC2: WITHOUT a raise (ceiling still $20.00) the retry is
            // refused, naming the stage, the exhausted figure, and the
            // contract file to edit.
            write_stage_contract(&contract_dir, "review", 20.0);
            let refusal = refusal_of(
                call(
                    &operator,
                    "retry_execution",
                    json!({ "planning_request_id": plan.planning_id.to_string() }),
                )
                .await,
                "budget re-arm without a raise",
            );
            assert!(refusal.contains("stage review"), "{refusal}");
            assert!(refusal.contains("$20.00"), "{refusal}");
            assert!(
                refusal.contains("contracts/stages/review.v0.json"),
                "{refusal}"
            );

            // AC5: the MCP refusal is byte-identical to the CLI's — the
            // same shared execute_retry_inner produced both.
            let cli_refusal = mambo_cli::execute::execute_retry_inner(
                &db.writer,
                &identity_policy,
                &ingress.url,
                &plan.planning_id.to_string(),
                Some(&contract_dir),
                &mut |_| {},
            )
            .await
            .expect_err("the CLI refuses the un-raised budget identically");
            assert_eq!(refusal, cli_refusal.message());

            // AC1: raise the ceiling to $40.00 and the retry dispatches:
            // fresh approval, new take, narrated raise facts, and the
            // raise measures recorded beside execution.retry_of in the
            // submitted execution request.
            write_stage_contract(&contract_dir, "review", 40.0);
            let retried = call_ok(
                &operator,
                "retry_execution",
                json!({ "planning_request_id": plan.planning_id.to_string() }),
            )
            .await;
            assert_eq!(retried["status"], "dispatched", "{retried}");
            assert_eq!(retried["rearm_eligibility"]["action"], "retry");
            let reason = retried["rearm_eligibility"]["reason"]
                .as_str()
                .expect("reason");
            assert!(reason.contains("gap #93"), "{reason}");
            let narration: Vec<String> = retried["narration"]
                .as_array()
                .expect("narration array")
                .iter()
                .map(|line| line.as_str().unwrap_or_default().to_owned())
                .collect();
            assert!(
                narration.iter().any(|line| line.contains(
                    "budget raise:     stage review ceiling $20.00 -> $40.00 \
                     (spend at death $20.00)"
                )),
                "{narration:?}"
            );
            let execution_request_id = retried["execution_request_id"]
                .as_str()
                .expect("dispatched execution id");
            let lines = ingress.request_lines();
            assert_eq!(lines.len(), 1, "exactly one dispatch submission: {lines:?}");
            assert!(
                lines[0].contains(execution_request_id),
                "the submission names the re-armed execution: {lines:?}"
            );
            let bodies = ingress.request_bodies();
            assert_eq!(bodies.len(), 1, "{bodies:?}");
            let request: Value =
                serde_json::from_str(&bodies[0]).expect("submitted ExecutionRequest JSON");
            let measures: Vec<&str> = request["retry_measures"]
                .as_array()
                .expect("retry_measures recorded in the dispatched request")
                .iter()
                .map(|measure| measure.as_str().unwrap_or_default())
                .collect();
            assert_eq!(
                measures,
                vec![
                    "execution.budget_rearm.stage=review",
                    "execution.budget_rearm.old_ceiling_usd=20.00",
                    "execution.budget_rearm.spend_at_death_usd=20.00",
                    "execution.budget_rearm.new_ceiling_usd=40.00",
                ],
                "the raise facts ride the request into the terminal evidence"
            );
            assert_eq!(
                request["retry_of"].as_str(),
                Some(dead_execution.to_string().as_str()),
                "the raise facts sit beside the execution.retry_of lineage"
            );

            // Both attempts are in the audit: refused without the raise,
            // accepted with it.
            let rows = audit_rows(&db).await;
            let retry_rows: Vec<_> = rows
                .iter()
                .filter(|(_, verb, ..)| verb == "retry_execution")
                .collect();
            assert_eq!(retry_rows.len(), 2, "{retry_rows:?}");
            assert_eq!(retry_rows[0].3, "refused");
            assert!(
                retry_rows[0].4.contains("contracts/stages/review.v0.json"),
                "{}",
                retry_rows[0].4
            );
            assert_eq!(retry_rows[1].3, "accepted");
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-6-04 AC2+AC3 plumbing: when the dead take's budget-class defect
// carries the runner's checkpoint note, the verified budget re-arm
// dispatch carries the checkpoint in its retry measures (so the engine
// binds it into terminal evidence and the driver resumes the code stage
// over it), and the narration names the resume.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn budget_rearm_carries_the_dead_takes_checkpoint_into_the_dispatch() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("budget_rearm_checkpoint");
            let contract_dir = work.join("stages");
            std::fs::create_dir_all(&contract_dir).unwrap();
            let ingress = StubIngress::start();
            let mut config = write_config(&db, &work, AGENT);
            config.ingress_url = Some(ingress.url.clone());
            config.stage_contract_root = Some(contract_dir.clone());
            let identity_policy =
                identity::IdentityPolicy::load(&config.identity_policy_path).unwrap();
            let operator = write_operator(&db, config);

            // The dead take: code died on a budget stop with WIP preserved
            // as a checkpoint (the runner's note rides the defect detail).
            let checkpoint_sha = "0123456789abcdef0123456789abcdef01234567";
            let plan = seed_plan(&db.writer).await;
            let dead_execution = seed_parked_execution_with_economics(
                &db.writer,
                &identity_policy,
                &plan,
                "code",
                json!([format!(
                    "stage-failure (BudgetTurnCap): agent exited with 1: stopped; \
                     budget-stop checkpoint {checkpoint_sha} on branch checkpoint/dead-take"
                )]),
                10.0,
                1.0,
            )
            .await;
            call_ok(
                &operator,
                "resolve_escalation",
                json!({
                    "request_id": dead_execution.to_string(),
                    "decision": "reject",
                    "rationale_markdown": GOOD_RATIONALE,
                    "summary": GOOD_SUMMARY,
                }),
            )
            .await;

            // With a verified raise ($10.00 -> $20.00) the retry
            // dispatches, and the checkpoint rides the measures beside
            // the raise facts.
            write_stage_contract(&contract_dir, "code", 20.0);
            let retried = call_ok(
                &operator,
                "retry_execution",
                json!({ "planning_request_id": plan.planning_id.to_string() }),
            )
            .await;
            assert_eq!(retried["status"], "dispatched", "{retried}");
            let narration: Vec<String> = retried["narration"]
                .as_array()
                .expect("narration array")
                .iter()
                .map(|line| line.as_str().unwrap_or_default().to_owned())
                .collect();
            assert!(
                narration.iter().any(|line| line.contains(&format!(
                    "checkpoint:       resume over {checkpoint_sha} \
                     (branch checkpoint/dead-take)"
                ))),
                "{narration:?}"
            );
            let bodies = ingress.request_bodies();
            assert_eq!(bodies.len(), 1, "{bodies:?}");
            let request: Value =
                serde_json::from_str(&bodies[0]).expect("submitted ExecutionRequest JSON");
            let measures: Vec<&str> = request["retry_measures"]
                .as_array()
                .expect("retry_measures recorded in the dispatched request")
                .iter()
                .map(|measure| measure.as_str().unwrap_or_default())
                .collect();
            assert_eq!(
                measures,
                vec![
                    "execution.budget_rearm.stage=code",
                    "execution.budget_rearm.old_ceiling_usd=10.00",
                    "execution.budget_rearm.spend_at_death_usd=10.00",
                    "execution.budget_rearm.new_ceiling_usd=20.00",
                    &format!("execution.budget_rearm.checkpoint={checkpoint_sha}") as &str,
                    "execution.budget_rearm.checkpoint_branch=checkpoint/dead-take",
                ],
                "the checkpoint rides the request beside the raise facts"
            );
            // The wiring-side parse selects exactly this checkpoint for
            // the retried code stage's resume.
            let parsed: Vec<String> = measures.iter().map(|m| (*m).to_owned()).collect();
            assert_eq!(
                orchestration::execution::rearm_resume_checkpoint(&parsed),
                Some(checkpoint_sha.to_owned())
            );
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// AC5 (+AC1 for publish/resolve): non-dry-run publish without the
// confirm token refuses; with the token it succeeds exactly once against
// a real local target; the consumed token cannot be replayed; and the
// token never appears in any tool output.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn confirm_token_gates_real_publication_and_never_leaks() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("publish_token");
            let (bare, base_sha) = seeded_local_target(&work);
            let fixture = seed_escalated_execution(&db.writer, &base_sha).await;
            let request_id = fixture.request_id.to_string();

            let ingress = StubIngress::start();
            let mut config = write_config(&db, &work, AGENT);
            config.ingress_url = Some(ingress.url.clone());
            config.local_publish_repository =
                Some(bare.to_str().expect("utf-8 bare path").to_owned());
            let operator = write_operator(&db, config);
            let token = operator
                .confirm_token_for_host()
                .expect("armed write surface");
            let mut outputs: Vec<String> = Vec::new();

            // Accept the pre-test escalation through the MCP verb: the
            // shared library records the disposition and submits the
            // test-stage resume to the configured ingress (AC1: the exact
            // CLI behavior, one implementation).
            let resolved = call_ok(
                &operator,
                "resolve_escalation",
                json!({
                    "request_id": request_id,
                    "decision": "accept",
                    "rationale_markdown":
                        "Accepted: the review finding is a false positive on inspection.",
                    "summary": "the review finding is a false positive on inspection",
                }),
            )
            .await;
            assert_eq!(resolved["resume"]["kind"], "test", "{resolved}");
            let disposition_digest = resolved["disposition_digest"]
                .as_str()
                .expect("digest")
                .to_owned();
            outputs.push(resolved.to_string());
            let lines = ingress.request_lines();
            assert_eq!(lines.len(), 1, "exactly one resume submission: {lines:?}");
            assert!(
                lines[0].contains(&format!(
                    "/ExecutionResumeWorkflow/{request_id}/resume/send"
                )),
                "{lines:?}"
            );

            // The resumed test passes and mints the publishable claim.
            let claimed_digest =
                mint_publishable_terminal(&db.writer, &fixture, &disposition_digest).await;

            // dry_run defaults to TRUE: an agent may rehearse freely.
            let rehearsal = call_ok(
                &operator,
                "publish_run",
                json!({ "request_id": request_id, "target": "local" }),
            )
            .await;
            assert_eq!(rehearsal["dry_run"], true, "{rehearsal}");
            assert!(
                rehearsal.to_string().contains(&claimed_digest),
                "the intent names the claimed result tree: {rehearsal}"
            );
            outputs.push(rehearsal.to_string());
            let branch = format!("mambo/{request_id}");
            let refs = git(
                &work,
                &["--git-dir", bare.to_str().unwrap(), "for-each-ref"],
            );
            assert!(
                !refs.contains(&branch),
                "a dry run must not push the publication branch: {refs}"
            );

            // Non-dry-run without the token: refused, nothing pushed.
            let refusal = refusal_of(
                call(
                    &operator,
                    "publish_run",
                    json!({ "request_id": request_id, "target": "local", "dry_run": false }),
                )
                .await,
                "real publish without the confirm token",
            );
            assert!(refusal.contains("confirm token"), "{refusal}");
            outputs.push(refusal.clone());
            let refs = git(
                &work,
                &["--git-dir", bare.to_str().unwrap(), "for-each-ref"],
            );
            assert!(!refs.contains(&branch), "{refs}");

            // With the token: the publication succeeds exactly once.
            let published = call_ok(
                &operator,
                "publish_run",
                json!({
                    "request_id": request_id,
                    "target": "local",
                    "dry_run": false,
                    "confirm_token": token,
                }),
            )
            .await;
            assert_eq!(published["dry_run"], false, "{published}");
            outputs.push(published.to_string());
            let refs = git(
                &work,
                &["--git-dir", bare.to_str().unwrap(), "for-each-ref"],
            );
            assert!(
                refs.contains(&branch),
                "the publication branch was pushed: {refs}"
            );
            // The operator-contract envelope file lands in the process
            // working directory; remove the test residue.
            let envelope_file = PathBuf::from(format!("mambo-publication-{request_id}.md"));
            if envelope_file.exists() {
                std::fs::remove_file(&envelope_file).unwrap();
            }

            // The consumed token cannot be replayed.
            let replay = refusal_of(
                call(
                    &operator,
                    "publish_run",
                    json!({
                        "request_id": request_id,
                        "target": "local",
                        "dry_run": false,
                        "confirm_token": token,
                    }),
                )
                .await,
                "replaying the consumed confirm token",
            );
            assert!(replay.contains("single-use"), "{replay}");
            outputs.push(replay);

            // The token never appears in any tool output — neither the
            // consumed one nor the freshly rotated one.
            let rotated = operator
                .confirm_token_for_host()
                .expect("armed write surface");
            assert_ne!(token, rotated, "consumption rotates the token");
            for output in &outputs {
                assert!(!output.contains(&token), "token leaked: {output}");
                assert!(!output.contains(&rotated), "rotated token leaked: {output}");
            }

            // The audit covers the full attempt trail.
            let rows = audit_rows(&db).await;
            let publish_rows: Vec<_> = rows
                .iter()
                .filter(|(_, verb, ..)| verb == "publish_run")
                .map(|(_, _, _, outcome, _)| outcome.as_str())
                .collect();
            assert_eq!(
                publish_rows,
                vec!["accepted", "refused", "accepted", "refused"],
                "{rows:?}"
            );
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// kill_run governance: mandatory non-trivial rationale, typed not-found,
// and the agent-tier token requirement — all audit-recorded.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn kill_run_demands_rationale_and_tier_and_records_every_attempt() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("kill_governance");
            let human = write_operator(&db, write_config(&db, &work, HUMAN));
            let unknown = Uuid::now_v7().to_string();

            // Placeholder rationale: refused before any kill action.
            let placeholder = refusal_of(
                call(
                    &human,
                    "kill_run",
                    json!({ "request_id": unknown, "rationale_markdown": "wip" }),
                )
                .await,
                "placeholder kill rationale",
            );
            assert!(placeholder.contains("rationale"), "{placeholder}");

            // Unknown request: the typed not-found the read tools use,
            // still audit-recorded as a refusal.
            let not_found = call(
                &human,
                "kill_run",
                json!({ "request_id": unknown, "rationale_markdown": GOOD_RATIONALE }),
            )
            .await;
            match not_found {
                Err(ToolFailure::NotFound { kind, detail }) => {
                    assert_eq!(kind, "run");
                    assert!(detail.contains(&unknown), "{detail}");
                }
                other => panic!("expected a typed not-found, got {other:?}"),
            }

            // An agent without the confirm token is refused with the
            // two-key guidance (kill_run is human-tier + confirm).
            let agent = write_operator(&db, write_config(&db, &work, AGENT));
            let tier = refusal_of(
                call(
                    &agent,
                    "kill_run",
                    json!({ "request_id": unknown, "rationale_markdown": GOOD_RATIONALE }),
                )
                .await,
                "agent kill without the token",
            );
            assert!(tier.contains("confirm token"), "{tier}");
            assert!(tier.contains("requires tier human"), "{tier}");

            let rows = audit_rows(&db).await;
            let kill_rows: Vec<_> = rows
                .iter()
                .filter(|(_, verb, ..)| verb == "kill_run")
                .collect();
            assert_eq!(kill_rows.len(), 3, "{kill_rows:?}");
            assert!(
                kill_rows.iter().all(|row| row.3 == "refused"),
                "{kill_rows:?}"
            );
            assert_eq!(kill_rows[2].0, AGENT);
            drop_workdir(&work);
        })
    })
    .await;
}

// ---------------------------------------------------------------------
// MAMBO-6-07: after a successful admission, `submit_work` surfaces the
// advisory ticket-shape classification through the exact shared module
// CLI `mambo submit` prints from, and records it as request measures —
// without altering the admission facts.
// ---------------------------------------------------------------------

/// A minimal committed checkout for a real submission: the ticket plus
/// the routing table `prepare_submission` reads its default planning
/// budget from, committed at HEAD (the `ensure_committed` gate).
fn scratch_checkout(root: &Path, ticket_relative: &str, ticket_body: &str) -> PathBuf {
    let checkout = root.join("checkout");
    std::fs::create_dir_all(checkout.join("config")).unwrap();
    std::fs::copy(
        repo_root().join("config/routing.v2.toml"),
        checkout.join("config/routing.v2.toml"),
    )
    .unwrap();
    let ticket = checkout.join(ticket_relative);
    std::fs::create_dir_all(ticket.parent().unwrap()).unwrap();
    std::fs::write(&ticket, ticket_body).unwrap();
    git(&checkout, &["init", "-q"]);
    git(&checkout, &["add", "-A"]);
    git(&checkout, &["commit", "-q", "-m", "seed"]);
    checkout.canonicalize().unwrap()
}

/// One-shot mock intake (the alerter channel-listener precedent): reads
/// one full POST, then answers 202 with the given admission JSON.
fn one_shot_intake(admission_body: &'static str) -> (String, std::thread::JoinHandle<()>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let read = stream.read(&mut chunk).unwrap();
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            let Some(header_end) = buffer
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
                .map(|at| at + 4)
            else {
                continue;
            };
            let headers = String::from_utf8_lossy(&buffer[..header_end]).to_ascii_lowercase();
            let content_length: usize = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or(0);
            if buffer.len() >= header_end + content_length {
                break;
            }
        }
        let response = format!(
            "HTTP/1.1 202 Accepted\r\ncontent-type: application/json\r\n\
             content-length: {}\r\nconnection: close\r\n\r\n{admission_body}",
            admission_body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    (url, handle)
}

/// A ticket whose shape trips the greenfield-product signal alone: it
/// targets a `products/<name>` root the scratch checkout lacks, so the
/// shared classifier recommends `program-fleet`.
const FLEET_TICKET: &str = "# FLEET-1-01 — build the widget product\n\n\
                            Build everything under `products/widget/` from nothing.\n";

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn submit_work_surfaces_the_ticket_shape_advisory_and_records_measures() {
    in_scratch_database(|db| {
        Box::pin(async move {
            let work = workdir("submit_shape");
            let ticket_relative = "docs/tickets/fixture/FLEET-1-01-build-widget.md";
            let checkout = scratch_checkout(&work, ticket_relative, FLEET_TICKET);
            let (intake_url, intake) =
                one_shot_intake(r#"{"invocation_id":"inv-0607","risk_tier":"T0"}"#);
            let mut config = write_config(&db, &work, HUMAN);
            config.checkout_root = Some(checkout.clone());
            config.intake_token = Some("test-intake-token".to_owned());
            config.intake_url = intake_url;
            let operator = write_operator(&db, config);

            let response = call_ok(
                &operator,
                "submit_work",
                json!({ "ticket_path": ticket_relative }),
            )
            .await;
            intake.join().unwrap();

            // The admission facts are unchanged by the advisory.
            assert_eq!(response["ticket_path"], json!(ticket_relative));
            assert_eq!(response["admission"]["invocation_id"], json!("inv-0607"));
            assert_eq!(response["admission"]["risk_tier"], json!("T0"));
            let request_id = response["planning_request_id"]
                .as_str()
                .expect("a planning request id")
                .to_owned();

            // Parity: the MCP response carries byte-identical advisory
            // lines to what CLI `mambo submit` prints — both render the
            // one shared module's output for the same ticket and repo.
            let advisory =
                mambo_cli::shape::assess_ticket(&checkout, &checkout.join(ticket_relative))
                    .expect("the shared advisory computes");
            assert_eq!(advisory.recommendation(), "program-fleet");
            assert_eq!(
                response["ticket_shape"]["recommendation"],
                json!(advisory.recommendation())
            );
            assert_eq!(
                response["ticket_shape"]["advisory"],
                json!(advisory.lines())
            );
            assert_eq!(
                response["ticket_shape"]["measures"],
                json!(advisory.measures())
            );
            assert_eq!(response["ticket_shape"]["measures_recorded"], json!(true));

            // The measures landed on the request in `request_measures`.
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT measure, recorded_by FROM request_measures \
                 WHERE request_id = $1::uuid ORDER BY recorded_at, measure",
            )
            .bind(&request_id)
            .fetch_all(&db.writer)
            .await
            .expect("read back request measures");
            let measures: Vec<String> = rows.iter().map(|(measure, _)| measure.clone()).collect();
            assert_eq!(measures, advisory.measures());
            assert_eq!(
                measures,
                vec![
                    "intake.ticket_shape.recommendation=program-fleet".to_owned(),
                    "intake.ticket_shape.signals=greenfield-product:products/widget".to_owned(),
                ]
            );
            assert!(rows.iter().all(|(_, recorded_by)| recorded_by == HUMAN));

            drop_workdir(&work);
        })
    })
    .await;
}
