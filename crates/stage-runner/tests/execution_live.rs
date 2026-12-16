//! Live Docker conformance for the execution-stage runner (SALSA-2-10-07).
//!
//! Exercises a minimal real `code` stage across every boundary at once:
//!
//! ```text
//! container → stage proxy → host.docker.internal → loopback facade → GatewaySession
//! ```
//!
//! with the real Plane A sandbox lifecycle, the real loopback facade over a
//! scripted mock provider (no external LLM traffic, no real credentials),
//! and the real content-addressed `ArtifactStore` on a disposable database.
//!
//! Prerequisites (same patterns as `sandbox/tests/plane_a_live.rs` and
//! `artifact-store/tests/postgres.rs` — NEVER the live factory database):
//!   - a local Docker daemon and the pinned Plane A images
//!     (`infra/plane-a/build.sh`);
//!   - `MAMBO_TEST_ADMIN_DATABASE_URL`, `MAMBO_TEST_MIGRATE_DATABASE_URL`,
//!     and `MAMBO_TEST_WRITER_DATABASE_URL` pointing at a disposable
//!     PostgreSQL instance (conformance test only).
//!
//! Run explicitly:
//!   cargo test -p stage-runner --test execution_live -- --ignored
//!
//! `cargo test --workspace` stays green without Docker because every test
//! here is `#[ignore]`. Output never prints bearer tokens, authorization
//! material, or environment values.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::str::FromStr;
use std::sync::{Arc, Mutex, atomic::AtomicUsize, atomic::Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use artifact_store::{ArtifactStore, Provenance};
use contracts::StageContract;
use model_gateway::{
    AttributionRow, AttributionStore, FacadeHandle, Gateway, InMemoryDailySpendLedger,
    NoopSpanSink, OpenAiCompatibleClient, RoutingTable, StoreFuture,
};
use sandbox::{SandboxError, StageCompletion, load_config};
use sqlx::{PgPool, postgres::PgConnectOptions};
use stage_runner::FailureTaxonomy;
use stage_runner::execution::{
    DockerExecSupervisor, EventSink, ExecutionCas, ExecutionDeps, ExecutionError, ExecutionEvent,
    ExecutionRequest, GatewayFacadeAccess, PlaneAStageSandbox, StageSandbox, WorkloadChild,
    WorkloadSupervisor, run_execution_stage,
};
use stage_runner::sha256_artifact_ref;
use stage_runner::transcript::{NoTranscripts, TranscriptTail};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const IGNORE_REASON: &str = "requires a local Docker daemon, the pinned Plane A images \
                             (infra/plane-a/build.sh), and disposable MAMBO_TEST_*_DATABASE_URL \
                             credentials; never targets the factory database";

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .to_path_buf()
}

fn run_host(program: &str, args: &[&str]) -> (bool, String, String) {
    let output = Command::new(program)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("{program} {args:?} could not start: {error}"));
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn git_in(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn commit_file(dir: &Path, name: &str, content: &str, message: &str) {
    fs::write(dir.join(name), content).unwrap();
    git_in(dir, &["add", "."]);
    git_in(
        dir,
        &[
            "-c",
            "user.name=mambo-live",
            "-c",
            "user.email=mambo-live@example.invalid",
            "commit",
            "--quiet",
            "-m",
            message,
        ],
    );
}

fn head_of(dir: &Path) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Unique, docker-safe identity suffix per test process.
fn unique_identity() -> (String, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    (
        format!("liver-{}", std::process::id()),
        format!("lives-{nanos}"),
    )
}

fn docker_resource_absent(kind: &str, name: &str) -> bool {
    let (success, _stdout, _stderr) = run_host("docker", &[kind, "inspect", name]);
    !success
}

// ---------------------------------------------------------------------------
// Facade + mock provider (loopback only; no external traffic)
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MemoryAttribution(Mutex<Vec<AttributionRow>>);

impl AttributionStore for MemoryAttribution {
    fn write<'a>(&'a self, row: &'a AttributionRow) -> StoreFuture<'a> {
        Box::pin(async move {
            self.0.lock().expect("attribution mutex").push(row.clone());
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
enum Behavior {
    Respond,
    DropConnection,
}

const PROVIDER_BODY: &str = "{\"choices\":[{\"message\":{\"content\":\"agent reply\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30,\"prompt_tokens_details\":{\"cached_tokens\":20}}}";

/// Loopback mock provider: one scripted behavior per accepted connection.
async fn mock_provider(behaviors: Vec<Behavior>) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock provider");
    let address = listener.local_addr().expect("mock address");
    let hits = Arc::new(AtomicUsize::new(0));
    let task_hits = Arc::clone(&hits);
    tokio::spawn(async move {
        for behavior in behaviors {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            task_hits.fetch_add(1, Ordering::SeqCst);
            if matches!(behavior, Behavior::DropConnection) {
                drop(stream);
                continue;
            }
            let mut request_bytes = Vec::new();
            let mut buffer = [0_u8; 4096];
            loop {
                let Ok(read) = stream.read(&mut buffer).await else {
                    return;
                };
                if read == 0 {
                    break;
                }
                request_bytes.extend_from_slice(&buffer[..read]);
                if let Some(headers_end) = request_bytes
                    .windows(4)
                    .position(|part| part == b"\r\n\r\n")
                {
                    let headers = String::from_utf8_lossy(&request_bytes[..headers_end]);
                    let content_length = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().expect("content length"))
                        })
                        .expect("content-length header");
                    if request_bytes.len() >= headers_end + 4 + content_length {
                        break;
                    }
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{PROVIDER_BODY}",
                PROVIDER_BODY.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    (format!("http://{address}"), hits)
}

struct LiveFacade {
    facade: FacadeHandle,
    attribution: Arc<MemoryAttribution>,
    provider_hits: Arc<AtomicUsize>,
}

async fn live_facade(behaviors: Vec<Behavior>) -> LiveFacade {
    let (provider_url, provider_hits) = mock_provider(behaviors).await;
    let attribution = Arc::new(MemoryAttribution::default());
    let routing = RoutingTable::load(repo_root().join("config/routing.v2.toml"))
        .expect("routing table loads");
    let gateway = Gateway::new(
        routing,
        OpenAiCompatibleClient::new(provider_url, "internal-key", Duration::from_secs(30))
            .expect("provider client"),
        attribution.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds loopback");
    LiveFacade {
        facade,
        attribution,
        provider_hits,
    }
}

// ---------------------------------------------------------------------------
// Real CAS over a disposable database
// ---------------------------------------------------------------------------

struct LiveCas {
    runtime: tokio::runtime::Handle,
    store: ArtifactStore,
    puts: Vec<String>,
}

impl ExecutionCas for LiveCas {
    fn get(&mut self, digest: &str) -> Result<Vec<u8>, String> {
        let artifact = self
            .runtime
            .block_on(self.store.get(digest))
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("unknown digest {digest}"))?;
        Ok(artifact.content)
    }

    fn put(&mut self, content: &[u8], media_type: &str) -> Result<String, String> {
        let digest = self
            .runtime
            .block_on(self.store.put(content, media_type, Provenance::Factory))
            .map_err(|error| error.to_string())?;
        self.puts.push(digest.clone());
        Ok(digest)
    }
}

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

/// Create a disposable database, run the artifact-store migration, and
/// return a writer-backed store (artifact-store/tests/postgres.rs pattern).
async fn disposable_store() -> ArtifactStore {
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let database = format!("mambo_exec_live_{}_{}", std::process::id(), suffix);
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
    sqlx::raw_sql(include_str!(
        "../../artifact-store/migrations/0001_artifact_store.sql"
    ))
    .execute(&migrator)
    .await
    .unwrap();
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    ArtifactStore::new(writer)
}

// ---------------------------------------------------------------------------
// Live collaborators: script staging and workload substitution
// ---------------------------------------------------------------------------

/// Decorates the real Plane A sandbox: after provisioning, stages the
/// controlled live workload script inside the workspace so the container can
/// execute it from `/workspace`.
struct StagedSandbox {
    inner: PlaneAStageSandbox,
    script: Option<String>,
    provisions: usize,
}

impl StageSandbox for StagedSandbox {
    fn provision(&mut self) -> Result<PathBuf, SandboxError> {
        let path = self.inner.provision()?;
        self.provisions += 1;
        if let Some(script) = self.script.as_ref() {
            let dir = path.join(".mambo-live");
            fs::create_dir_all(&dir).expect("stage live script dir");
            fs::write(dir.join("workload.sh"), script).expect("stage live script");
        }
        Ok(path)
    }

    fn launch_until(
        &mut self,
        environment: &BTreeMap<std::ffi::OsString, std::ffi::OsString>,
        deadline: Instant,
        gateway: Option<&sandbox::GatewayEndpoint>,
    ) -> Result<(), SandboxError> {
        self.inner.launch_until(environment, deadline, gateway)
    }

    fn wait_and_quiesce_until(
        &mut self,
        deadline: Instant,
    ) -> Result<StageCompletion, SandboxError> {
        self.inner.wait_and_quiesce_until(deadline)
    }

    fn destroy(&mut self) -> Result<(), SandboxError> {
        self.inner.destroy()
    }

    fn container_name(&self) -> String {
        self.inner.container_name()
    }
}

#[derive(Clone, Copy)]
enum LiveWorkload {
    /// Run the staged facade-and-commit script inside the container.
    StagedScript,
    /// Never finish: proves bounded deadline supervision end to end.
    Hang,
}

/// Validates the runner-built argv is the frozen Codex invocation shape,
/// then substitutes the controlled live workload (the pinned Codex binary
/// cannot converse with a scripted mock provider deterministically; the
/// network path, credentials, identity, and lifecycle are what this
/// conformance run must prove).
struct SubstitutingSupervisor {
    inner: DockerExecSupervisor,
    container: String,
    workload: LiveWorkload,
    observed: Rc<RefCell<Vec<Vec<String>>>>,
}

impl WorkloadSupervisor for SubstitutingSupervisor {
    fn start(
        &mut self,
        argv: &[String],
        transcript: Option<TranscriptTail>,
    ) -> Result<Box<dyn WorkloadChild>, String> {
        self.observed.borrow_mut().push(argv.to_vec());
        // The runner must have built the compatibility-approved invocation.
        assert_eq!(argv[0], "docker");
        assert_eq!(argv[1], "exec");
        assert_eq!(argv[2], self.container);
        assert_eq!(argv[3], "codex");
        assert_eq!(argv[4], "exec");
        assert!(argv.contains(&"--skip-git-repo-check".to_owned()));
        assert!(
            argv.iter()
                .any(|arg| arg.contains("wire_api=chat") || arg.contains("model_provider=mambo"))
        );
        let substituted: Vec<String> = match self.workload {
            LiveWorkload::StagedScript => vec![
                "docker".to_owned(),
                "exec".to_owned(),
                self.container.clone(),
                "sh".to_owned(),
                "/workspace/.mambo-live/workload.sh".to_owned(),
            ],
            LiveWorkload::Hang => vec![
                "docker".to_owned(),
                "exec".to_owned(),
                self.container.clone(),
                "sleep".to_owned(),
                "600".to_owned(),
            ],
        };
        self.inner.start(&substituted, transcript)
    }
}

#[derive(Default)]
struct Events(Vec<ExecutionEvent>);

impl EventSink for Events {
    fn record(&mut self, event: ExecutionEvent) {
        self.0.push(event);
    }
}

/// The in-container workload: reach the loopback facade THROUGH the stage
/// proxy (the container sits on an internal-only network; `curl` honors the
/// injected proxy environment), assert a conforming SSE reply, then commit
/// real work in `/workspace`. Credentials come only from the explicit
/// container environment and are never echoed.
fn workload_script(facade_port: u16) -> String {
    format!(
        "#!/bin/sh\nset -eu\n\
         BODY='{{\"model\":\"mambo\",\"stream\":true,\"messages\":[{{\"role\":\"system\",\"content\":\"You are the code stage.\"}},{{\"role\":\"user\",\"content\":\"implement the ticket\"}}],\"max_completion_tokens\":256}}'\n\
         RESPONSE=$(curl -sS --max-time 60 \\\n\
           -H \"Authorization: Bearer ${{MAMBO_STAGE_TOKEN}}\" \\\n\
           -H \"x-mambo-request-id: ${{MAMBO_REQUEST_ID}}\" \\\n\
           -H \"x-mambo-stage-id: ${{MAMBO_STAGE_ID}}\" \\\n\
           -H \"x-mambo-stage-name: ${{MAMBO_STAGE_NAME}}\" \\\n\
           -H \"content-type: application/json\" \\\n\
           -d \"$BODY\" \\\n\
           \"http://host.docker.internal:{facade_port}/v1/chat/completions\")\n\
         printf '%s' \"$RESPONSE\" | grep -q 'agent reply'\n\
         printf '%s' \"$RESPONSE\" | grep -q '\\[DONE\\]'\n\
         cd /workspace\n\
         printf 'agent work\\n' > agent.txt\n\
         git add agent.txt\n\
         git -c user.name=mambo-live -c user.email=mambo-live@example.invalid \\\n\
           commit --quiet -m 'live agent commit'\n"
    )
}

// ---------------------------------------------------------------------------
// Contract/fixture assembly
// ---------------------------------------------------------------------------

struct LiveFixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    base: String,
    contract: StageContract,
}

fn live_fixture(wall_time_seconds: u64) -> LiveFixture {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    let repo = root.join("source");
    fs::create_dir(&repo).unwrap();
    git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
    commit_file(&repo, "base.txt", "base\n", "base commit");
    let base = head_of(&repo);

    let text = fs::read_to_string(repo_root().join("contracts/stages/code.v0.json")).unwrap();
    let mut contract: StageContract = serde_json::from_str(&text).unwrap();
    contract.budgets.wall_time_seconds = wall_time_seconds;

    // Verified skill fixture rooted beside the repository.
    let skill_body = "# Live code skill\nImplement the ticket and commit.\n";
    let skill_dir = root.join(".agent/workflows");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::write(skill_dir.join("code.md"), skill_body).unwrap();
    let skill = contract.skill_ref.as_mut().expect("code carries a skill");
    skill.path = ".agent/workflows/code.md".to_owned();
    skill.content_hash = sha256_artifact_ref(skill_body.as_bytes());

    LiveFixture {
        _temp: temp,
        root,
        repo,
        base,
        contract,
    }
}

/// The container-visible gateway hostname from the committed config
/// (SALSA-2-21): probabilistic requests carry it so the rendered proxy
/// policy allows the facade's host:port.
fn gateway_sandbox_host() -> Option<String> {
    load_config(&repo_root().join("config/plane-a.toml"))
        .expect("committed config loads")
        .gateway_sandbox_host()
        .map(str::to_owned)
}

fn plane_a_sandbox(fixture: &LiveFixture, request_id: &str, stage_id: &str) -> PlaneAStageSandbox {
    let config =
        load_config(&repo_root().join("config/plane-a.toml")).expect("committed config loads");
    PlaneAStageSandbox::new(
        config,
        fixture.root.join("workspaces"),
        fixture.repo.clone(),
        fixture.base.clone(),
        request_id.to_owned(),
        stage_id.to_owned(),
        "code".to_owned(),
    )
}

// ---------------------------------------------------------------------------
// Conformance tests
// ---------------------------------------------------------------------------

#[test]
#[ignore = "requires a local Docker daemon, the pinned Plane A images (infra/plane-a/build.sh), and disposable MAMBO_TEST_*_DATABASE_URL credentials; never targets the factory database"]
fn live_code_stage_reaches_facade_and_exports_a_verified_bundle() {
    let _ = IGNORE_REASON;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();

    // Real CAS on a disposable database; real facade over a scripted mock
    // provider that drops the FIRST connection: the induced transport
    // failure must be retried inside the single admitted session.
    let store = runtime.block_on(disposable_store());
    let live = runtime.block_on(live_facade(vec![
        Behavior::DropConnection,
        Behavior::Respond,
    ]));
    let facade_port = live.facade.local_addr().port();

    let fixture = live_fixture(600);
    let (request_id, stage_id) = unique_identity();
    let container = format!("mambo-plane-a-{request_id}-{stage_id}");

    let mut cas = LiveCas {
        runtime: runtime.handle().clone(),
        store,
        puts: Vec::new(),
    };
    let mut facade_access = GatewayFacadeAccess::new(&live.facade, runtime.handle().clone());
    let mut sandbox = StagedSandbox {
        inner: plane_a_sandbox(&fixture, &request_id, &stage_id),
        script: Some(workload_script(facade_port)),
        provisions: 0,
    };
    let observed = Rc::new(RefCell::new(Vec::new()));
    let mut supervisor = SubstitutingSupervisor {
        inner: DockerExecSupervisor,
        container: container.clone(),
        workload: LiveWorkload::StagedScript,
        observed: Rc::clone(&observed),
    };
    let mut events = Events::default();
    let mut transcripts = NoTranscripts;

    let report = {
        let request = ExecutionRequest {
            contract: &fixture.contract,
            pinned_base: fixture.base.clone(),
            inputs: BTreeMap::from([(
                "ticket".to_owned(),
                cas.put(b"ticket: live conformance", "text/plain").unwrap(),
            )]),
            remaining_request_usd: 10.0,
            gateway_sandbox_host: gateway_sandbox_host(),
            harness: stage_runner::adapters::Harness::default(),
            resume_checkpoint: None,
            prior_take_findings: Vec::new(),
            bar: Default::default(),
        };
        let mut deps = ExecutionDeps {
            repository_root: &fixture.root,
            cas: &mut cas,
            facade: &mut facade_access,
            sandbox: &mut sandbox,
            supervisor: &mut supervisor,
            events: &mut events,
            transcripts: &mut transcripts,
        };
        run_execution_stage(&request, &mut deps).expect("live code stage succeeds")
    };

    // Output: a validated bundle in the CAS under its store-returned digest.
    assert_eq!(report.artifacts.len(), 1);
    assert_eq!(report.artifacts[0].name, "patch.v1");
    let bundle = cas.get(&report.artifacts[0].digest).unwrap();
    assert!(bundle.starts_with(b"# v2 git bundle\n"));
    assert!(String::from_utf8_lossy(&bundle).contains(&fixture.base));
    let head = report.head.clone().expect("head advanced");
    assert_ne!(head, fixture.base);

    // The induced transport failure was retried within the one session: two
    // provider connections, one served request, one workspace attempt.
    assert_eq!(live.provider_hits.load(Ordering::SeqCst), 2);
    assert_eq!(report.requests_served, 1);
    assert_eq!(sandbox.provisions, 1, "workspace attempt not restarted");
    assert_eq!(observed.borrow().len(), 1, "one workload start");

    // Attribution carries the exact stage identity from the registration.
    let rows = live.attribution.0.lock().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].request_id, fixture.contract.request_id.to_string());
    assert_eq!(rows[0].stage_id, fixture.contract.stage_id.to_string());
    drop(rows);

    // No artifact was persisted before quiescence.
    let names: Vec<&'static str> = events.0.iter().map(ExecutionEvent::name).collect();
    let quiesced = names.iter().position(|name| *name == "sandbox_quiesced");
    let persisted = names
        .iter()
        .position(|name| *name == "cas_persisted")
        .unwrap();
    assert!(quiesced.unwrap() < persisted);
    assert!(names.contains(&"facade_revoked"));
    assert!(names.contains(&"sandbox_destroyed"));

    // Stage resources are gone; the registration is dead.
    assert!(docker_resource_absent("container", &container));
    assert!(docker_resource_absent(
        "network",
        &format!("mambo-plane-a-net-{request_id}-{stage_id}")
    ));
    runtime.block_on(live.facade.shutdown());
}

#[test]
#[ignore = "requires a local Docker daemon and the pinned Plane A images (infra/plane-a/build.sh); no database needed"]
fn live_timeout_is_bounded_by_one_deadline_and_cleans_up() {
    /// Docker-free in-memory CAS: the timeout path must persist nothing.
    #[derive(Default)]
    struct NoWriteCas(usize);
    impl ExecutionCas for NoWriteCas {
        fn get(&mut self, _digest: &str) -> Result<Vec<u8>, String> {
            Ok(b"ticket: live timeout".to_vec())
        }
        fn put(&mut self, _content: &[u8], _media_type: &str) -> Result<String, String> {
            self.0 += 1;
            Ok(sha256_artifact_ref(b"never"))
        }
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let live = runtime.block_on(live_facade(Vec::new()));

    // Small contract deadline: launch + hung workload + quiescence must all
    // charge the SAME deadline, so the whole run stays near wall_time.
    let fixture = live_fixture(45);
    let (request_id, stage_id) = unique_identity();
    let container = format!("mambo-plane-a-{request_id}-{stage_id}");

    let mut cas = NoWriteCas::default();
    let mut facade_access = GatewayFacadeAccess::new(&live.facade, runtime.handle().clone());
    let mut sandbox = StagedSandbox {
        inner: plane_a_sandbox(&fixture, &request_id, &stage_id),
        script: None,
        provisions: 0,
    };
    let observed = Rc::new(RefCell::new(Vec::new()));
    let mut supervisor = SubstitutingSupervisor {
        inner: DockerExecSupervisor,
        container: container.clone(),
        workload: LiveWorkload::Hang,
        observed: Rc::clone(&observed),
    };
    let mut events = Events::default();
    let mut transcripts = NoTranscripts;

    let ticket_digest = sha256_artifact_ref(b"ticket: live timeout");
    let started = Instant::now();
    let error = {
        let request = ExecutionRequest {
            contract: &fixture.contract,
            pinned_base: fixture.base.clone(),
            inputs: BTreeMap::from([("ticket".to_owned(), ticket_digest)]),
            remaining_request_usd: 10.0,
            gateway_sandbox_host: gateway_sandbox_host(),
            harness: stage_runner::adapters::Harness::default(),
            resume_checkpoint: None,
            prior_take_findings: Vec::new(),
            bar: Default::default(),
        };
        let mut deps = ExecutionDeps {
            repository_root: &fixture.root,
            cas: &mut cas,
            facade: &mut facade_access,
            sandbox: &mut sandbox,
            supervisor: &mut supervisor,
            events: &mut events,
            transcripts: &mut transcripts,
        };
        run_execution_stage(&request, &mut deps).expect_err("hung workload must time out")
    };
    let elapsed = started.elapsed();

    // One deadline, not restarted per phase: the whole lifecycle (launch,
    // 45s shared budget, termination, quiescence, destroy) stays bounded.
    assert!(
        elapsed < Duration::from_secs(180),
        "timeout was not bounded: {elapsed:?}"
    );
    let ExecutionError::Failure(failure) = error else {
        panic!("expected a primary timeout failure, got {error:?}");
    };
    assert_eq!(failure.taxonomy, FailureTaxonomy::BudgetWallTimeCap);
    assert!(failure.exported.is_empty(), "no commit, nothing exported");
    assert_eq!(cas.0, 0, "no artifact persisted before/after quiescence");

    let names: Vec<&'static str> = events.0.iter().map(ExecutionEvent::name).collect();
    assert!(
        names.contains(&"workload_exec_timeout") || names.contains(&"sandbox_launch_timeout"),
        "timeout observed: {names:?}"
    );
    assert!(names.contains(&"facade_revoked"), "registration revoked");

    // Active/partial stage resources are absent after cleanup.
    assert!(docker_resource_absent("container", &container));
    assert!(docker_resource_absent(
        "container",
        &format!("mambo-plane-a-proxy-{request_id}-{stage_id}")
    ));
    assert!(docker_resource_absent(
        "network",
        &format!("mambo-plane-a-net-{request_id}-{stage_id}")
    ));
    runtime.block_on(live.facade.shutdown());
}
