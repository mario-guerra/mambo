//! SALSA-3-39: test-stage resume for HumanVerdict accepts of pre-test
//! execution escalations, against a disposable scratch database (the
//! `MAMBO_TEST_*_DATABASE_URL` convention — no test here ever touches a
//! database named `factory`).
//!
//! Each test drives the real seams end to end:
//! - the real `mambo escalation resolve` binary records the disposition and
//!   submits the resume to a local stub ingress (the Restate runtime itself
//!   is out of scope here; `drive_test_resume` recovers the identical facts
//!   from the same durable rows);
//! - the resumed test dispatch runs through the production
//!   [`run_test_resume`] protocol against the production
//!   [`ExecutionStateRepo`] and [`EvidenceStore`], with only the stage
//!   runner scripted;
//! - `mambo verify-chain` and `mambo publish --dry-run` then adjudicate the
//!   resulting chain exactly as an operator would. The publish fixture's
//!   result tree matches the seeded local target's base commit, so the
//!   changed set is empty and the secret/dependency guards short-circuit
//!   without spawning scanner binaries (after `gh/tests/dry_run.rs`).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use artifact_store::{ArtifactStore, Provenance};
use chrono::TimeZone as _;
use contracts::{
    EvidenceConsumptionV2, EvidenceEnvelopeV2, ModelInvocation, OutcomeStatus, RiskTier,
    StageVerdict,
};
use evidence::EvidenceStore;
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
use orchestration::execution::resume::{
    ResumeFacts, next_test_attempt, resume_basis_measure, run_test_resume,
};
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

const APPROVER: &str = "operator/mario-guerra";
/// An unreachable ingress for flows that must not submit a resume.
const DEAD_INGRESS: &str = "http://127.0.0.1:9";

// ---------------------------------------------------------------------
// Scratch-database harness (after crates/mambo-cli/tests/closure_flow.rs).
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

fn scratch_database_name() -> String {
    format!(
        "mambo_resume_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

/// Every migration the resume flow touches, in dependency order. Unlike the
/// closure harness, the resume dispatch writes real operation and claim
/// rows, so the execution-state schema is included.
const MIGRATIONS: &[&str] = &[
    include_str!("../../evidence/migrations/0001_evidence_store.sql"),
    include_str!("../../orchestration/migrations/0001_execution_state.sql"),
    include_str!("../../orchestration/migrations/0002_execution_dispatches.sql"),
    include_str!("../../approvals/migrations/0001_approvals.sql"),
    include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
    include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
    include_str!("../../gh/migrations/0001_credential_audit.sql"),
    include_str!("../../gh/migrations/0002_publication_target.sql"),
];

struct Scratch {
    database: String,
    writer_url: String,
}

async fn provision() -> Scratch {
    let database = scratch_database_name();
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    admin.close().await.expect("close admin connection");
    let migrate = PgPool::connect(&guarded_url("MAMBO_TEST_MIGRATE_DATABASE_URL", &database))
        .await
        .expect("migrate pool");
    for sql in MIGRATIONS {
        sqlx::raw_sql(sql)
            .execute(&migrate)
            .await
            .expect("migrate: apply migration");
    }
    migrate.close().await;
    let writer_url = guarded_url("MAMBO_TEST_WRITER_DATABASE_URL", &database);
    Scratch {
        database,
        writer_url,
    }
}

async fn drop_scratch(scratch: &Scratch) {
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", scratch.database))
        .execute(&mut admin)
        .await
        .expect("cleanup: drop scratch database");
    admin.close().await.expect("close admin connection");
}

async fn fresh_pool(scratch: &Scratch) -> PgPool {
    PgPool::connect(&scratch.writer_url)
        .await
        .expect("fresh writer pool")
}

/// The repository root this crate lives in: identity policy and scanner
/// configuration resolve from here, exactly as `mambo publish` requires.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

/// Spawns the real `mambo` binary — a fresh process, i.e. a restart.
/// `extra` sets additional environment variables (e.g. the ingress URL or
/// the local publish repository).
fn mambo(scratch: &Scratch, args: &[&str], extra: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mambo"));
    command
        .args(args)
        .current_dir(repo_root())
        .env("FACTORY_WRITER_DATABASE_URL", &scratch.writer_url)
        .env("MAMBO_RESTATE_INGRESS_URL", DEAD_INGRESS);
    for (key, value) in extra {
        command.env(key, value);
    }
    command.output().expect("spawn mambo")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// ---------------------------------------------------------------------
// Stub ingress: accepts HTTP POSTs and records their request lines.
// ---------------------------------------------------------------------

struct StubIngress {
    url: String,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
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
        let shutdown = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread_requests = std::sync::Arc::clone(&requests);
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
                        // Read until the headers complete; the body may
                        // follow in the same segment.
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
                            // MAMBO-5-05 skew-guard traffic: answer with a
                            // revision equal to this test binary's so the
                            // guard passes; identity reads are not resume
                            // submissions and are not recorded.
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
            shutdown,
            handle: Some(handle),
        }
    }

    fn request_lines(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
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
// Local publish target and the matching result-tree archive.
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
/// publish dry run's changed set is empty and no scanner binary spawns.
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

// Strict ustar archive, the shape `git archive` emits (after
// `gh/tests/publication.rs`).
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
// Fixture: an execution escalated at a pre-test gate, with its recorded
// patch operation and consumed dispatch approval.
// ---------------------------------------------------------------------

struct EscalatedFixture {
    request_id: Uuid,
    escalated: EvidenceEnvelopeV2,
    patch_digest: String,
    ticket_digest: String,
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

/// Seeds the full durable context of an execution escalated at `gate`
/// before its test stage ran: CAS ticket + patch, the consumed dispatch
/// approval row, the completed `code` operation recording the patch, and
/// the escalated v2 terminal appended to the evidence chain.
async fn seed_escalated_execution(pool: &PgPool, base_sha: &str, gate: &str) -> EscalatedFixture {
    seed_escalated(pool, base_sha, gate, true).await
}

/// As [`seed_escalated_execution`], but `record_patch: false` leaves the
/// operation ledger empty: the escalation narrates a patch artifact, yet no
/// completed operation ever recorded one (the fail-closed resume refusal).
async fn seed_escalated(
    pool: &PgPool,
    base_sha: &str,
    gate: &str,
    record_patch: bool,
) -> EscalatedFixture {
    let request_id = Uuid::now_v7();
    let store = ArtifactStore::new(pool.clone());
    let ticket_digest = store
        .put(
            b"# SALSA-3-39-FIX: resumed execution fixture ticket\n\nBody.\n",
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

    // The completed code operation whose patch the resume recovers.
    let repo = ExecutionStateRepo::new(pool.clone());
    if record_patch {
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
    }

    // The consumed dispatch approval the terminal narrates (and publish
    // admission re-verifies against the approvals ledger).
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
            gate: gate.to_owned(),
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
        ticket_digest,
    }
}

/// A unique scratch directory under Cargo's integration-test tmp root;
/// removed by [`drop_workdir`].
fn workdir(label: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "resume_{label}_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn drop_workdir(dir: &Path) {
    std::fs::remove_dir_all(dir).ok();
}

fn disposition_file(dir: &Path, text: &str) -> (PathBuf, String) {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("disposition.md");
    std::fs::write(&path, text).unwrap();
    (path, artifact_store::digest(text.as_bytes()))
}

// ---------------------------------------------------------------------
// Scripted stage driver for the resumed test dispatch.
// ---------------------------------------------------------------------

struct ScriptedDriver {
    outcome: Option<DriverStageOutcome>,
    dispatched: Vec<(ExecStage, u32, Vec<NamedDigest>)>,
}

impl StageDriver for ScriptedDriver {
    async fn run_stage(
        &mut self,
        dispatch: &StageDispatch,
        _stage_id: Uuid,
    ) -> Result<DriverStageOutcome, DriverFailure> {
        self.dispatched
            .push((dispatch.stage, dispatch.attempt, dispatch.inputs.clone()));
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

/// Runs the resumed test through the production protocol with the given
/// scripted verdict, exactly as `drive_test_resume` would after recovering
/// the same durable facts.
async fn run_resume(
    pool: &PgPool,
    fixture: &EscalatedFixture,
    disposition_digest: &str,
    outcome: DriverStageOutcome,
) -> orchestration::execution::engine::ExecutionTerminal {
    let store = ArtifactStore::new(pool.clone());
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
        outcome: Some(outcome),
        dispatched: Vec::new(),
    };
    let terminal = run_test_resume(&facts, &mut driver, &state, &evidence)
        .await
        .expect("resume protocol completes");
    assert_eq!(driver.dispatched.len(), 1);
    let (stage, attempt, inputs) = &driver.dispatched[0];
    assert_eq!(*stage, ExecStage::Test);
    assert_eq!(*attempt, 1);
    assert_eq!(inputs[0].name, "patch");
    assert_eq!(inputs[0].digest, fixture.patch_digest);
    terminal
}

// ---------------------------------------------------------------------
// AC1 + AC4: accept of a pre-test escalation resumes the test stage;
// a pass mints the claim and publish admits through the standard path.
// ---------------------------------------------------------------------

#[test]
#[ignore = "requires MAMBO_TEST_*_DATABASE_URL (disposable scratch PostgreSQL)"]
fn accepted_review_escalation_resumes_test_and_publish_admits() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    runtime.block_on(accepted_review_escalation_resumes_test_and_publish_admits_inner());
}

async fn accepted_review_escalation_resumes_test_and_publish_admits_inner() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let work = workdir("accept");
    let (bare, base_sha) = seeded_local_target(&work);
    let fixture = seed_escalated_execution(&pool, &base_sha, "review").await;
    let request_id = fixture.request_id.to_string();

    // Operator accepts via the real binary; the stub ingress receives the
    // resume submission.
    let ingress = StubIngress::start();
    let (disposition_path, disposition_digest) = disposition_file(
        &work,
        "# Disposition\n\nAccepted: the review finding is a false positive.\n",
    );
    let resolve = mambo(
        &scratch,
        &[
            "escalation",
            "resolve",
            &request_id,
            "--decision",
            "accept",
            "--approver",
            APPROVER,
            "--disposition-file",
            disposition_path.to_str().unwrap(),
            "--summary",
            "the review finding is a false positive on inspection",
        ],
        &[("MAMBO_RESTATE_INGRESS_URL", &ingress.url)],
    );
    assert!(
        resolve.status.success(),
        "resolve failed: {}",
        stderr_of(&resolve)
    );
    let resolve_stdout = stdout_of(&resolve);
    assert!(
        resolve_stdout.contains("submitted test-stage resume"),
        "resolve must report the resume submission: {resolve_stdout}"
    );
    let lines = ingress.request_lines();
    assert_eq!(lines.len(), 1, "exactly one resume submission: {lines:?}");
    assert!(
        lines[0].contains(&format!(
            "/ExecutionResumeWorkflow/{request_id}/resume/send"
        )),
        "the submission targets the resume workflow: {lines:?}"
    );
    drop(ingress);

    // The resumed test passes with the valid result tree in CAS.
    let claimed_digest = ArtifactStore::new(pool.clone())
        .put(
            &result_tree_archive(),
            "application/x-tar",
            Provenance::Factory,
        )
        .await
        .unwrap();
    let terminal = run_resume(
        &pool,
        &fixture,
        &disposition_digest,
        DriverStageOutcome {
            verdict: StageVerdict::Pass,
            artifacts: vec![
                NamedDigest::new("test-report.v2", &format!("sha256:{}", "3".repeat(64))),
                NamedDigest::new("result-tree.v1", &claimed_digest),
            ],
            cleanup_failed: false,
        },
    )
    .await;
    assert_eq!(
        terminal.outcome,
        TerminalOutcome::Converged {
            result_tree_digest: claimed_digest.clone()
        }
    );

    // The standard completion rule minted the publish-admission claim.
    let state = ExecutionStateRepo::new(pool.clone());
    assert_eq!(
        state
            .claimed_digest(fixture.request_id, RESULT_TREE_CLAIM_KEY)
            .await
            .unwrap(),
        Some(claimed_digest.clone())
    );

    // AC4: the full chain verifies, and the records sit in resume order —
    // escalation, disposition, resume-basis narration, resumed terminal.
    let verify = mambo(&scratch, &["verify-chain"], &[]);
    assert!(
        verify.status.success(),
        "verify-chain failed: {}",
        stderr_of(&verify)
    );
    let records = EvidenceStore::new(pool.clone())
        .get_by_request_id(&request_id)
        .await
        .unwrap();
    assert_eq!(
        records.len(),
        4,
        "escalation, disposition, narration, terminal"
    );
    let parsed: Vec<EvidenceEnvelopeV2> = records
        .iter()
        .map(|record| serde_json::from_slice(&record.envelope).unwrap())
        .collect();
    assert_eq!(parsed[0].outcome.status, OutcomeStatus::Escalated);
    assert_eq!(parsed[1].outcome.status, OutcomeStatus::Accepted);
    let resolution = parsed[1].outcome.disposition.as_ref().unwrap();
    assert_eq!(resolution.artifact_digest, disposition_digest);
    // MAMBO-8-03: the resolution record declares v3 and carries the
    // operator's own one-line reason, verbatim beside the ruling.
    assert_eq!(parsed[1].schema_version, "evidence-envelope.v3");
    assert_eq!(
        resolution.summary.as_deref(),
        Some("the review finding is a false positive on inspection")
    );
    assert_eq!(
        resolution.resolves_evidence_seq,
        u64::try_from(records[0].seq).unwrap()
    );
    assert_eq!(parsed[2].outcome.status, OutcomeStatus::Pending);
    assert_eq!(
        parsed[2].outcome.measures,
        Some(vec![format!(
            "resume-basis: HumanVerdict {disposition_digest}"
        )]),
        "the narration carries exactly the frozen resume-basis measure"
    );
    assert_eq!(
        parsed[2].outcome.measures,
        Some(vec![resume_basis_measure(&disposition_digest)])
    );
    assert_eq!(parsed[3].outcome.status, OutcomeStatus::Accepted);
    assert!(records[0].seq < records[1].seq);
    assert!(records[1].seq < records[2].seq);
    assert!(records[2].seq < records[3].seq);

    // AC1: the standard publish path admits the resumed result.
    let publish = mambo(
        &scratch,
        &["publish", &request_id, "--dry-run"],
        &[("MAMBO_LOCAL_PUBLISH_REPO", bare.to_str().unwrap())],
    );
    assert!(
        publish.status.success(),
        "publish --dry-run refused the resumed result: stdout={} stderr={}",
        stdout_of(&publish),
        stderr_of(&publish)
    );
    let publish_stdout = stdout_of(&publish);
    assert!(
        publish_stdout.contains(&claimed_digest),
        "the intent names the claimed result tree: {publish_stdout}"
    );

    // Keep the ticket digest honest: admission resolved it from CAS.
    assert!(fixture.ticket_digest.starts_with("sha256:"));

    pool.close().await;
    drop_workdir(&work);
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// AC2: a failing resumed test escalates fresh at the test gate; no claim
// is minted and publish still refuses.
// ---------------------------------------------------------------------

#[test]
#[ignore = "requires MAMBO_TEST_*_DATABASE_URL (disposable scratch PostgreSQL)"]
fn failing_resumed_test_escalates_at_test_gate_and_publish_refuses() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    runtime.block_on(failing_resumed_test_escalates_at_test_gate_and_publish_refuses_inner());
}

async fn failing_resumed_test_escalates_at_test_gate_and_publish_refuses_inner() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let work = workdir("fail");
    let (bare, base_sha) = seeded_local_target(&work);
    let fixture = seed_escalated_execution(&pool, &base_sha, "code").await;
    let request_id = fixture.request_id.to_string();

    let ingress = StubIngress::start();
    let (disposition_path, disposition_digest) = disposition_file(
        &work,
        "# Disposition\n\nAccepted: ship the recorded patch as-is.\n",
    );
    let resolve = mambo(
        &scratch,
        &[
            "escalation",
            "resolve",
            &request_id,
            "--decision",
            "accept",
            "--approver",
            APPROVER,
            "--disposition-file",
            disposition_path.to_str().unwrap(),
            "--summary",
            "the failing test asserts obsolete behavior",
        ],
        &[("MAMBO_RESTATE_INGRESS_URL", &ingress.url)],
    );
    assert!(
        resolve.status.success(),
        "resolve failed: {}",
        stderr_of(&resolve)
    );
    drop(ingress);

    // The resumed test fails.
    let report_digest = format!("sha256:{}", "4".repeat(64));
    let terminal = run_resume(
        &pool,
        &fixture,
        &disposition_digest,
        DriverStageOutcome {
            verdict: StageVerdict::Fail,
            artifacts: vec![NamedDigest::new("test-report.v2", &report_digest)],
            cleanup_failed: false,
        },
    )
    .await;
    let TerminalOutcome::Escalated { gate, defects, .. } = &terminal.outcome else {
        panic!("expected escalation, got {:?}", terminal.outcome);
    };
    assert_eq!(gate, "test", "the fresh escalation sits at the test gate");
    assert!(
        defects[0].starts_with("resumed-test-failure:"),
        "{defects:?}"
    );

    // No claim was minted, and the standard publish path refuses.
    let state = ExecutionStateRepo::new(pool.clone());
    assert_eq!(
        state
            .claimed_digest(fixture.request_id, RESULT_TREE_CLAIM_KEY)
            .await
            .unwrap(),
        None
    );
    let publish = mambo(
        &scratch,
        &["publish", &request_id, "--dry-run"],
        &[("MAMBO_LOCAL_PUBLISH_REPO", bare.to_str().unwrap())],
    );
    assert!(!publish.status.success(), "publish must refuse");
    let publish_stderr = stderr_of(&publish);
    assert!(
        publish_stderr.contains("request:result-tree:v1"),
        "the refusal names the missing claim: {publish_stderr}"
    );

    // The chain still verifies: the resumed failure is ordinary evidence.
    let verify = mambo(&scratch, &["verify-chain"], &[]);
    assert!(verify.status.success(), "{}", stderr_of(&verify));

    // The fresh test-gate escalation is itself not resumable: a second
    // accept records a disposition and submits nothing (dead ingress).
    let (second_path, _) = disposition_file(
        &work.join("seed"),
        "# Disposition\n\nAccepted: the test failure is environmental.\n",
    );
    let second = mambo(
        &scratch,
        &[
            "escalation",
            "resolve",
            &request_id,
            "--decision",
            "accept",
            "--approver",
            APPROVER,
            "--disposition-file",
            second_path.to_str().unwrap(),
            "--summary",
            "the test failure is environmental, not a defect",
        ],
        &[],
    );
    assert!(
        second.status.success(),
        "accept of the test-gate escalation needs no ingress: {}",
        stderr_of(&second)
    );
    assert!(
        !stdout_of(&second).contains("submitted test-stage resume"),
        "a test-gate accept must not resume"
    );

    pool.close().await;
    drop_workdir(&work);
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// MAMBO-8-03 AC4: `escalation resolve` REQUIRES `--summary`. A missing
// flag is a usage error, an unusable line is refused with the reason
// stated, and a real line is recorded verbatim in the v3 envelope.
// ---------------------------------------------------------------------

#[test]
#[ignore = "requires MAMBO_TEST_*_DATABASE_URL (disposable scratch PostgreSQL)"]
fn escalation_resolve_requires_a_stated_reason() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    runtime.block_on(escalation_resolve_requires_a_stated_reason_inner());
}

async fn escalation_resolve_requires_a_stated_reason_inner() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let work = workdir("summary");
    let base_sha = "b".repeat(40);
    let fixture = seed_escalated_execution(&pool, &base_sha, "test").await;
    let request_id = fixture.request_id.to_string();
    let (disposition_path, _) = disposition_file(
        &work,
        "# Disposition\n\nRejected: the probe writes on a read path.\n",
    );
    let disposition_path = disposition_path.to_str().unwrap().to_owned();
    let resolve_with = |summary: Option<&str>| {
        let mut args = vec![
            "escalation",
            "resolve",
            &request_id,
            "--decision",
            "reject",
            "--approver",
            APPROVER,
            "--disposition-file",
            &disposition_path,
        ];
        if let Some(summary) = summary {
            args.push("--summary");
            args.push(summary);
        }
        mambo(&scratch, &args, &[])
    };

    // Missing flag: clap refuses the invocation and names what is owed.
    let missing = resolve_with(None);
    assert!(
        !missing.status.success(),
        "a resolve without a reason must fail"
    );
    let usage = stderr_of(&missing);
    assert!(usage.contains("--summary"), "{usage}");

    // Unusable lines: refused with the reason stated, nothing appended.
    let oversized = "x".repeat(201);
    for (summary, expected) in [
        ("   ", "must not be empty"),
        ("the probe writes\non a read path", "single line"),
        (oversized.as_str(), "200"),
        ("reject", "reason"),
        ("Decision: reject", "reason"),
    ] {
        let refused = resolve_with(Some(summary));
        assert!(
            !refused.status.success(),
            "`{summary}` must be refused, not recorded"
        );
        let message = format!("{}{}", stderr_of(&refused), stdout_of(&refused));
        assert!(
            message.contains(expected),
            "the refusal must say why: {message}"
        );
    }
    assert_eq!(
        EvidenceStore::new(pool.clone())
            .get_by_request_id(&request_id)
            .await
            .unwrap()
            .len(),
        1,
        "every refused resolve appended nothing"
    );

    // A stated reason resolves, is echoed back to the operator, and is
    // recorded verbatim (trimmed) inside the v3 envelope.
    let stated = "  the probe writes on a read path and the batch is unbounded  ";
    let resolved = resolve_with(Some(stated));
    assert!(
        resolved.status.success(),
        "a stated reason resolves: {}",
        stderr_of(&resolved)
    );
    assert!(
        stdout_of(&resolved).contains(stated.trim()),
        "the CLI echoes the recorded reason: {}",
        stdout_of(&resolved)
    );
    let records = EvidenceStore::new(pool.clone())
        .get_by_request_id(&request_id)
        .await
        .unwrap();
    let envelope: EvidenceEnvelopeV2 =
        serde_json::from_slice(&records.last().unwrap().envelope).unwrap();
    assert_eq!(envelope.schema_version, "evidence-envelope.v3");
    assert_eq!(
        envelope
            .outcome
            .disposition
            .expect("the disposition is recorded")
            .summary
            .as_deref(),
        Some(stated.trim())
    );

    // The chain still verifies with the new record kind in it.
    let verify = mambo(&scratch, &["verify-chain"], &[]);
    assert!(verify.status.success(), "{}", stderr_of(&verify));

    pool.close().await;
    drop_workdir(&work);
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// AC3: accepts that must not resume, and accepts that must fail closed.
// ---------------------------------------------------------------------

#[test]
#[ignore = "requires MAMBO_TEST_*_DATABASE_URL (disposable scratch PostgreSQL)"]
fn post_test_accept_does_not_rerun_test_and_killed_accept_fails_closed() {
    let runtime = tokio::runtime::Runtime::new().expect("test runtime");
    runtime.block_on(post_test_accept_does_not_rerun_test_and_killed_accept_fails_closed_inner());
}

async fn post_test_accept_does_not_rerun_test_and_killed_accept_fails_closed_inner() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let work = workdir("post");
    let base_sha = "a".repeat(40);

    // A post-test escalation (gate `test`): accept records the disposition
    // only — no resume submission is required (the ingress is dead), no
    // narration or terminal is appended, and no test operation appears.
    let fixture = seed_escalated_execution(&pool, &base_sha, "test").await;
    let request_id = fixture.request_id.to_string();
    let (disposition_path, _) = disposition_file(
        &work,
        "# Disposition\n\nAccepted: the failing test asserts obsolete behavior.\n",
    );
    let resolve = mambo(
        &scratch,
        &[
            "escalation",
            "resolve",
            &request_id,
            "--decision",
            "accept",
            "--approver",
            APPROVER,
            "--disposition-file",
            disposition_path.to_str().unwrap(),
            "--summary",
            "the review finding is a false positive on inspection",
        ],
        &[],
    );
    assert!(
        resolve.status.success(),
        "post-test accept failed: {}",
        stderr_of(&resolve)
    );
    assert!(
        !stdout_of(&resolve).contains("submitted test-stage resume"),
        "a post-test accept must not resume"
    );
    let records = EvidenceStore::new(pool.clone())
        .get_by_request_id(&request_id)
        .await
        .unwrap();
    assert_eq!(
        records.len(),
        2,
        "escalation + disposition only; no narration, no resumed terminal"
    );
    let state = ExecutionStateRepo::new(pool.clone());
    assert!(
        state
            .completed_operation(fixture.request_id, "test", 1)
            .await
            .unwrap()
            .is_none(),
        "no resumed test operation may exist"
    );

    // A pre-test accept with no recorded patch fails closed before any
    // write: the disposition must not strand an acceptance it cannot honor.
    let patchless = seed_escalated(&pool, &base_sha, "review", false).await;
    let ingress = StubIngress::start();
    let (patchless_path, _) = disposition_file(
        &work.join("patchless-dir-create"),
        "# Disposition\n\nAccepted: resume without a patch.\n",
    );
    let refused = mambo(
        &scratch,
        &[
            "escalation",
            "resolve",
            &patchless.request_id.to_string(),
            "--decision",
            "accept",
            "--approver",
            APPROVER,
            "--disposition-file",
            patchless_path.to_str().unwrap(),
            "--summary",
            "the execution produced no patch to resume from",
        ],
        &[("MAMBO_RESTATE_INGRESS_URL", &ingress.url)],
    );
    assert!(!refused.status.success(), "patchless accept must refuse");
    let refused_stderr = stderr_of(&refused);
    assert!(
        refused_stderr.contains("no completed operation records a patch"),
        "{refused_stderr}"
    );
    assert!(
        ingress.request_lines().is_empty(),
        "a refused accept submits nothing"
    );
    let patchless_records = EvidenceStore::new(pool.clone())
        .get_by_request_id(&patchless.request_id.to_string())
        .await
        .unwrap();
    assert_eq!(
        patchless_records.len(),
        1,
        "the refusal precedes the CAS write and the evidence append"
    );
    drop(ingress);

    // A killed request fails closed: the latest record is the abandonment,
    // not an escalation, so there is nothing to resolve (SALSA-3-21
    // semantics are untouched by the resume path).
    let killed = seed_escalated_execution(&pool, &base_sha, "review").await;
    let mut abandonment = killed.escalated.clone();
    abandonment.outcome = contracts::EvidenceOutcomeV2 {
        status: OutcomeStatus::Abandoned,
        acceptance_basis: None,
        measures: Some(vec![
            "kill.reason=operator-kill fixture".to_owned(),
            format!("kill.approver={APPROVER}"),
        ]),
        escalation: None,
        disposition: None,
    };
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&abandonment).unwrap())
        .await
        .expect("abandonment record appends");
    let (killed_path, _) = disposition_file(
        &work.join("killed-dir-create"),
        "# Disposition\n\nAccepted: resume a killed request.\n",
    );
    let killed_refusal = mambo(
        &scratch,
        &[
            "escalation",
            "resolve",
            &killed.request_id.to_string(),
            "--decision",
            "accept",
            "--approver",
            APPROVER,
            "--disposition-file",
            killed_path.to_str().unwrap(),
            "--summary",
            "the run was killed before the gate could be rerun",
        ],
        &[],
    );
    assert!(
        !killed_refusal.status.success(),
        "accept of a killed request must fail closed"
    );
    let killed_stderr = stderr_of(&killed_refusal);
    assert!(
        killed_stderr.contains("abandoned") && killed_stderr.contains("expected escalated"),
        "{killed_stderr}"
    );

    pool.close().await;
    drop_workdir(&work);
    drop_scratch(&scratch).await;
}
