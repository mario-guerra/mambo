//! Docker-free lifecycle conformance for the execution-stage runner
//! (SALSA-2-10): exact event order, one shared deadline across launch,
//! workload supervision, and quiescence, explicit finalization on every
//! terminal path, and the per-stage output protocols.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use contracts::{StageContract, StageVerdict};
use model_gateway::{BudgetStop, FacadeEvent, StageBudget};
use sandbox::{GatewayEndpoint, SandboxError, StageCompletion};
use stage_runner::FailureTaxonomy;
use stage_runner::checkpoint::{self, parse_checkpoint_note};
use stage_runner::execution::{
    EventSink, ExecutionCas, ExecutionDeps, ExecutionError, ExecutionEvent, ExecutionRequest,
    FacadeAccess, FacadeLease, FacadeRegisterError, FacadeStop, StageSandbox, WorkloadChild,
    WorkloadSupervisor, WorkloadWait, run_execution_stage,
};
use stage_runner::harness_spec;
use stage_runner::sha256_artifact_ref;
use stage_runner::skeleton;
use stage_runner::transcript::{
    REDACTION_MASK, TRANSCRIPT_CAP_BYTES, TRUNCATION_MARKER, TranscriptSink, TranscriptStore,
    TranscriptTail, drain_with_tail,
};

// ---------------------------------------------------------------------------
// Git fixtures
// ---------------------------------------------------------------------------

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
            "user.name=mambo-test",
            "-c",
            "user.email=mambo-test@example.invalid",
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

/// Trimmed stdout of a git invocation that must succeed.
fn git_out(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Source repository with a single base commit.
struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
    base: String,
}

fn fixture() -> Fixture {
    fixture_with(&[])
}

fn write_files(dir: &Path, files: &[(&str, &str)]) {
    for (name, content) in files {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }
}

/// Source repository whose single base commit also carries `files`.
fn fixture_with(files: &[(&str, &str)]) -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().to_path_buf();
    let repo = root.join("source");
    fs::create_dir(&repo).unwrap();
    git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
    write_files(&repo, files);
    commit_file(&repo, "base.txt", "base\n", "base commit");
    let base = head_of(&repo);
    Fixture {
        _temp: temp,
        root,
        repo,
        base,
    }
}

/// Build a `patch.v1` bundle: one commit on top of the fixture base.
fn patch_bundle(fixture: &Fixture) -> Vec<u8> {
    patch_bundle_with(fixture, &[("patch.txt", "patched\n")])
}

/// Build a `patch.v1` bundle committing the given files on the fixture base.
fn patch_bundle_with(fixture: &Fixture, files: &[(&str, &str)]) -> Vec<u8> {
    let work = fixture.root.join("patch-author");
    let output = Command::new("git")
        .args([
            "clone",
            "--quiet",
            fixture.repo.to_str().unwrap(),
            work.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    write_files(&work, files);
    git_in(&work, &["add", "."]);
    git_in(
        &work,
        &[
            "-c",
            "user.name=mambo-test",
            "-c",
            "user.email=mambo-test@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "stage patch",
        ],
    );
    let bundle = fixture.root.join("patch.bundle");
    git_in(
        &work,
        &[
            "bundle",
            "create",
            bundle.to_str().unwrap(),
            &format!("{}..HEAD", fixture.base),
        ],
    );
    let bytes = fs::read(&bundle).unwrap();
    fs::remove_dir_all(&work).unwrap();
    bytes
}

// ---------------------------------------------------------------------------
// Fakes
// ---------------------------------------------------------------------------

#[derive(Default)]
struct MemoryCas {
    objects: HashMap<String, Vec<u8>>,
    media_types: Vec<String>,
}

impl MemoryCas {
    fn seed(&mut self, content: &[u8]) -> String {
        let digest = sha256_artifact_ref(content);
        self.objects.insert(digest.clone(), content.to_vec());
        digest
    }
}

impl ExecutionCas for MemoryCas {
    fn get(&mut self, digest: &str) -> Result<Vec<u8>, String> {
        self.objects
            .get(digest)
            .cloned()
            .ok_or_else(|| format!("unknown digest {digest}"))
    }

    fn put(&mut self, content: &[u8], media_type: &str) -> Result<String, String> {
        self.media_types.push(media_type.to_owned());
        Ok(self.seed(content))
    }
}

#[derive(Debug, Clone, PartialEq)]
enum FacadeCall {
    Register {
        stage_name: String,
        budget: StageBudget,
        remaining_request_usd: f64,
        transport_retry_max_attempts: u32,
    },
    Revoke(String),
}

struct FakeFacade {
    refuse: Option<BudgetStop>,
    stop: FacadeStop,
    fail_revoke: bool,
    calls: Vec<FacadeCall>,
    events: Vec<FacadeEvent>,
}

impl FakeFacade {
    fn new() -> Self {
        Self {
            refuse: None,
            stop: FacadeStop {
                requests_served: 3,
                budget_stop: None,
            },
            fail_revoke: false,
            calls: Vec::new(),
            events: Vec::new(),
        }
    }

    fn revoked(&self) -> usize {
        self.calls
            .iter()
            .filter(|call| matches!(call, FacadeCall::Revoke(_)))
            .count()
    }
}

impl FacadeAccess for FakeFacade {
    fn register(
        &mut self,
        identity: &stage_runner::adapters::StageIdentityValues,
        budget: StageBudget,
        remaining_request_usd: f64,
        transport_retry_max_attempts: u32,
    ) -> Result<FacadeLease, FacadeRegisterError> {
        self.calls.push(FacadeCall::Register {
            stage_name: identity.stage_name.clone(),
            budget,
            remaining_request_usd,
            transport_retry_max_attempts,
        });
        if let Some(stop) = self.refuse.clone() {
            return Err(FacadeRegisterError::Budget(stop));
        }
        Ok(FacadeLease {
            registration_id: "registration-1".to_owned(),
            token: "fake-bearer-token-value".to_owned(),
            // The host-local bind address a real registration advertises;
            // the runner must rewrite it to the container-visible URL
            // (SALSA-2-21 AC3).
            base_url: "http://127.0.0.1:43117/v1".to_owned(),
            // MAMBO-3-56: the pinned route model a real registration
            // resolves from the routing table (placeholder value; real
            // identifiers exist only under config/).
            pinned_model: "fake-pinned-model".to_owned(),
        })
    }

    fn revoke(&mut self, registration_id: &str) -> Result<FacadeStop, String> {
        self.calls
            .push(FacadeCall::Revoke(registration_id.to_owned()));
        if self.fail_revoke {
            return Err("revocation refused".to_owned());
        }
        Ok(self.stop.clone())
    }

    fn drain_events(&mut self) -> Vec<FacadeEvent> {
        std::mem::take(&mut self.events)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum LaunchBehavior {
    Succeed,
    Timeout,
}

#[derive(Clone, Copy, PartialEq)]
enum QuiesceBehavior {
    Complete,
    TimedOut,
    Fail,
}

struct FakeSandbox {
    repo: PathBuf,
    base: String,
    workspace_root: PathBuf,
    workspace: Rc<RefCell<Option<PathBuf>>>,
    launch_behavior: LaunchBehavior,
    quiesce_behavior: QuiesceBehavior,
    fail_destroy: bool,
    launch_deadline: Option<Instant>,
    quiesce_deadline: Option<Instant>,
    launch_environment: Option<BTreeMap<OsString, OsString>>,
    launch_gateway: Option<Option<(String, u16)>>,
    launched: bool,
    destroyed: bool,
}

impl FakeSandbox {
    fn new(fixture: &Fixture, workspace: Rc<RefCell<Option<PathBuf>>>) -> Self {
        Self {
            repo: fixture.repo.clone(),
            base: fixture.base.clone(),
            workspace_root: fixture.root.join("workspaces"),
            workspace,
            launch_behavior: LaunchBehavior::Succeed,
            quiesce_behavior: QuiesceBehavior::Complete,
            fail_destroy: false,
            launch_deadline: None,
            quiesce_deadline: None,
            launch_environment: None,
            launch_gateway: None,
            launched: false,
            destroyed: false,
        }
    }
}

impl StageSandbox for FakeSandbox {
    fn provision(&mut self) -> Result<PathBuf, SandboxError> {
        let path = self.workspace_root.join("ws");
        fs::create_dir_all(&self.workspace_root).unwrap();
        let output = Command::new("git")
            .args([
                "clone",
                "--quiet",
                self.repo.to_str().unwrap(),
                path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        git_in(&path, &["checkout", "--quiet", "--detach", &self.base]);
        *self.workspace.borrow_mut() = Some(path.clone());
        Ok(path)
    }

    fn launch_until(
        &mut self,
        environment: &BTreeMap<OsString, OsString>,
        deadline: Instant,
        gateway: Option<&GatewayEndpoint>,
    ) -> Result<(), SandboxError> {
        self.launch_deadline = Some(deadline);
        self.launch_environment = Some(environment.clone());
        self.launch_gateway =
            Some(gateway.map(|endpoint| (endpoint.host().to_owned(), endpoint.port())));
        match self.launch_behavior {
            LaunchBehavior::Succeed => {
                self.launched = true;
                Ok(())
            }
            LaunchBehavior::Timeout => Err(SandboxError::Timeout {
                container_name: "mambo-plane-a-fake".to_owned(),
            }),
        }
    }

    fn wait_and_quiesce_until(
        &mut self,
        deadline: Instant,
    ) -> Result<StageCompletion, SandboxError> {
        assert!(self.launched, "quiesce before launch");
        self.quiesce_deadline = Some(deadline);
        match self.quiesce_behavior {
            QuiesceBehavior::Complete => Ok(StageCompletion::Completed),
            QuiesceBehavior::TimedOut => Ok(StageCompletion::TimedOut),
            QuiesceBehavior::Fail => Err(SandboxError::QuiesceFailed {
                container_name: "mambo-plane-a-fake".to_owned(),
                detail: "proxy refused to die".to_owned(),
            }),
        }
    }

    fn destroy(&mut self) -> Result<(), SandboxError> {
        if self.fail_destroy {
            return Err(SandboxError::DestroyFailed {
                container_name: "mambo-plane-a-fake".to_owned(),
                workspace: self.workspace.borrow().clone().unwrap_or_default(),
                detail: "residual network".to_owned(),
            });
        }
        if let Some(path) = self.workspace.borrow_mut().take() {
            let _ = fs::remove_dir_all(path);
        }
        self.destroyed = true;
        Ok(())
    }

    fn container_name(&self) -> String {
        "mambo-plane-a-fake".to_owned()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum WorkloadScript {
    /// Make a real git commit in the workspace, then exit successfully.
    CommitAndSucceed,
    /// Write valid review outputs, then exit successfully.
    ReviewAndSucceed,
    /// Write valid review prose plus the given findings JSON, then exit
    /// successfully (citation-grounding tests).
    ReviewWithFindings(&'static str),
    /// Write malformed review findings, then exit successfully.
    BadReviewAndSucceed,
    /// Exit with the given status without touching the workspace.
    Exit(i32),
    /// Per-start exit codes, indexed by start order (SALSA-3-43): the
    /// N-th started workload exits with the N-th code. Lets tests script
    /// an ordered multi-command test stage where a specific command fails.
    ExitSequence(&'static [i32]),
    /// Per-start (exit code, stdout) pairs, indexed by start order
    /// (MAMBO-3-50): lets tests script the verify guard's inventory
    /// listings, whose parsed stdout IS the test inventory.
    ExitSequenceWithStdout(&'static [(i32, &'static str)]),
    /// `ExitSequenceWithStdout` plus workspace files seeded at every start
    /// (MAMBO-3-51): lets tests script cargo-mutants evidence
    /// (`mutants.out` listings) for the verify mutation plane. A start
    /// past the end of the step table observes `DeadlineExpired` — the
    /// shape of a scope run outliving its wall-time bound.
    ExitSequenceWithStdoutAndFiles {
        steps: &'static [(i32, &'static str)],
        files: &'static [(&'static str, &'static str)],
    },
    /// Write an untracked file outside the runner-owned directories, then
    /// exit 0: a passing test over a tree the commit cannot represent.
    TaintAndExitZero,
    /// Write an uncommitted work-in-progress file, then exit 1: the shape
    /// of an agent cut down mid-flight by a budget stop (MAMBO-6-04).
    TaintAndFail,
    /// Commit a group-writable (0664) file and an executable (0755) file,
    /// then exit 0: capture must canonicalize to a publishable tree
    /// (SALSA-3-14, the SALSA-3-06 mode-664 defect shape).
    CommitModeVariantsAndExitZero,
    /// Commit a symlink, then exit 0: the result tree is structurally
    /// unpublishable and capture must fail closed (SALSA-3-14).
    CommitSymlinkAndExitZero,
    /// Never finish: supervision observes the deadline.
    Hang,
    /// Commit real work, then hang (timeout with exportable work).
    CommitAndHang,
}

struct SharedWorkloadState {
    started_argv: Vec<Vec<String>>,
    wait_deadline: Option<Instant>,
    terminated: bool,
    /// The raw bytes the shipping tailed drain returned (the evidence
    /// path), recorded for byte-identity assertions (SALSA-3-42).
    drained_stdout: Option<Vec<u8>>,
    /// MAMBO-3-52: the forwarded prior-take findings materialized under
    /// `.mambo-stage-input/prior-take-findings/` at workload start,
    /// file name → exact bytes (the workspace is destroyed afterwards).
    observed_prior_findings: BTreeMap<String, Vec<u8>>,
    /// MAMBO-3-55: every workspace file (outside `.git`) present at
    /// workload start, repo-relative path → exact bytes — the agent's own
    /// view, captured before the sandbox is destroyed.
    observed_workspace: BTreeMap<String, Vec<u8>>,
}

/// Recursive workspace capture (MAMBO-3-55), `.git` excluded.
fn capture_tree(root: &Path, prefix: &str, into: &mut BTreeMap<String, Vec<u8>>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name == ".git" {
            continue;
        }
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        if entry.path().is_dir() {
            capture_tree(&entry.path(), &relative, into);
        } else {
            into.insert(relative, fs::read(entry.path()).unwrap());
        }
    }
}

struct FakeSupervisor {
    script: WorkloadScript,
    workspace: Rc<RefCell<Option<PathBuf>>>,
    state: Rc<RefCell<SharedWorkloadState>>,
    /// Scripted agent stdout, routed through the shipping
    /// `drain_with_tail` path exactly as the Docker supervisor routes the
    /// real pipe (SALSA-3-42): the live transcript tees from it and the
    /// joined raw bytes become the workload stdout.
    agent_stdout: Vec<u8>,
}

impl FakeSupervisor {
    fn new(script: WorkloadScript, workspace: Rc<RefCell<Option<PathBuf>>>) -> Self {
        let agent_stdout = match script {
            WorkloadScript::Exit(_) => b"workload stdout".to_vec(),
            _ => Vec::new(),
        };
        Self {
            script,
            workspace,
            state: Rc::new(RefCell::new(SharedWorkloadState {
                started_argv: Vec::new(),
                wait_deadline: None,
                terminated: false,
                drained_stdout: None,
                observed_prior_findings: BTreeMap::new(),
                observed_workspace: BTreeMap::new(),
            })),
            agent_stdout,
        }
    }
}

struct FakeChild {
    script: WorkloadScript,
    /// Zero-based start order of this child (SALSA-3-43), indexing
    /// `ExitSequence` scripts.
    index: usize,
    state: Rc<RefCell<SharedWorkloadState>>,
    stdout: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl FakeChild {
    fn join_stdout(&mut self) -> Vec<u8> {
        let bytes = self
            .stdout
            .take()
            .map(|handle| handle.join().expect("stdout drain"))
            .unwrap_or_default();
        self.state.borrow_mut().drained_stdout = Some(bytes.clone());
        bytes
    }
}

impl WorkloadChild for FakeChild {
    fn wait_until(&mut self, deadline: Instant) -> Result<WorkloadWait, String> {
        self.state.borrow_mut().wait_deadline = Some(deadline);
        match self.script {
            WorkloadScript::Hang | WorkloadScript::CommitAndHang => {
                Ok(WorkloadWait::DeadlineExpired)
            }
            WorkloadScript::Exit(code) => Ok(WorkloadWait::Exited {
                success: code == 0,
                exit_code: Some(code),
                // The raw bytes come back from the shipping tailed drain,
                // proving the evidence path is byte-identical (SALSA-3-42).
                stdout: self.join_stdout(),
                stderr: if code == 0 {
                    Vec::new()
                } else {
                    b"workload failed loudly".to_vec()
                },
            }),
            WorkloadScript::TaintAndFail => Ok(WorkloadWait::Exited {
                success: false,
                exit_code: Some(1),
                stdout: self.join_stdout(),
                stderr: b"stopped by budget mid-flight".to_vec(),
            }),
            WorkloadScript::ExitSequence(codes) => {
                let code = codes[self.index];
                Ok(WorkloadWait::Exited {
                    success: code == 0,
                    exit_code: Some(code),
                    stdout: self.join_stdout(),
                    stderr: format!("stderr of command {} (exit {code})", self.index + 1)
                        .into_bytes(),
                })
            }
            WorkloadScript::ExitSequenceWithStdout(steps) => {
                let (code, stdout) = steps[self.index];
                let _ = self.join_stdout();
                Ok(WorkloadWait::Exited {
                    success: code == 0,
                    exit_code: Some(code),
                    stdout: stdout.as_bytes().to_vec(),
                    stderr: Vec::new(),
                })
            }
            WorkloadScript::ExitSequenceWithStdoutAndFiles { steps, .. } => {
                let _ = self.join_stdout();
                match steps.get(self.index) {
                    Some(&(code, stdout)) => Ok(WorkloadWait::Exited {
                        success: code == 0,
                        exit_code: Some(code),
                        stdout: stdout.as_bytes().to_vec(),
                        stderr: Vec::new(),
                    }),
                    // Starts past the script hit the supervision deadline
                    // (MAMBO-3-51 AC4: a scope run exceeding its bound).
                    None => Ok(WorkloadWait::DeadlineExpired),
                }
            }
            _ => Ok(WorkloadWait::Exited {
                success: true,
                exit_code: Some(0),
                stdout: self.join_stdout(),
                stderr: Vec::new(),
            }),
        }
    }

    fn terminate(&mut self) -> Result<(), String> {
        self.state.borrow_mut().terminated = true;
        Ok(())
    }
}

impl WorkloadSupervisor for FakeSupervisor {
    fn start(
        &mut self,
        argv: &[String],
        transcript: Option<TranscriptTail>,
    ) -> Result<Box<dyn WorkloadChild>, String> {
        let index = {
            let mut state = self.state.borrow_mut();
            state.started_argv.push(argv.to_vec());
            state.started_argv.len() - 1
        };
        // The scripted stdout flows through the shipping tailed drain —
        // the same seam the Docker supervisor uses (SALSA-3-42).
        let stdout = Some(drain_with_tail(
            Cursor::new(self.agent_stdout.clone()),
            transcript,
        ));
        let workspace = self.workspace.borrow().clone().expect("workspace exists");
        // MAMBO-3-55: capture the workspace exactly as the agent sees it
        // at launch (the sandbox is destroyed before assertions run).
        {
            let mut state = self.state.borrow_mut();
            let mut observed = BTreeMap::new();
            capture_tree(&workspace, "", &mut observed);
            state.observed_workspace = observed;
        }
        // MAMBO-3-52: capture the forwarded findings exactly as the agent
        // would see them at launch (the sandbox destroys the workspace
        // before assertions can read it).
        let findings_dir = workspace.join(".mambo-stage-input/prior-take-findings");
        if findings_dir.is_dir() {
            let mut state = self.state.borrow_mut();
            for entry in fs::read_dir(&findings_dir).unwrap() {
                let entry = entry.unwrap();
                state.observed_prior_findings.insert(
                    entry.file_name().to_string_lossy().into_owned(),
                    fs::read(entry.path()).unwrap(),
                );
            }
        }
        match self.script {
            WorkloadScript::CommitAndSucceed | WorkloadScript::CommitAndHang => {
                commit_file(&workspace, "agent.txt", "agent work\n", "agent commit");
            }
            WorkloadScript::ReviewAndSucceed => {
                let out = workspace.join(".mambo-stage-output");
                fs::create_dir_all(&out).unwrap();
                fs::write(out.join("review.md"), "## Review\nSolid.\n").unwrap();
                fs::write(
                    out.join("review-findings.json"),
                    br#"{"verdict": "HOLD", "findings": [{"id": 1}]}"#,
                )
                .unwrap();
            }
            WorkloadScript::ReviewWithFindings(findings) => {
                let out = workspace.join(".mambo-stage-output");
                fs::create_dir_all(&out).unwrap();
                fs::write(out.join("review.md"), "## Review\nAudited.\n").unwrap();
                fs::write(out.join("review-findings.json"), findings).unwrap();
            }
            WorkloadScript::BadReviewAndSucceed => {
                let out = workspace.join(".mambo-stage-output");
                fs::create_dir_all(&out).unwrap();
                fs::write(out.join("review.md"), "## Review\n").unwrap();
                fs::write(
                    out.join("review-findings.json"),
                    b"{\"verdict\": \"MAYBE\"}",
                )
                .unwrap();
            }
            WorkloadScript::ExitSequenceWithStdoutAndFiles { files, .. } => {
                // Seed the scripted evidence files (idempotent): the
                // runner reads cargo-mutants' `mutants.out` listings from
                // the workspace after each scoped run (MAMBO-3-51).
                for (path, contents) in files {
                    let path = workspace.join(path);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, contents).unwrap();
                }
            }
            WorkloadScript::TaintAndExitZero => {
                fs::write(workspace.join("stray.txt"), "untracked\n").unwrap();
            }
            WorkloadScript::TaintAndFail => {
                fs::write(workspace.join("wip.txt"), "half-finished work\n").unwrap();
            }
            WorkloadScript::CommitModeVariantsAndExitZero => {
                fs::write(workspace.join("notes.md"), "group writable\n").unwrap();
                fs::write(workspace.join("run.sh"), "#!/bin/sh\n").unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    // The SALSA-3-06 defect shape: group-writable modes.
                    fs::set_permissions(
                        workspace.join("notes.md"),
                        fs::Permissions::from_mode(0o664),
                    )
                    .unwrap();
                    fs::set_permissions(
                        workspace.join("run.sh"),
                        fs::Permissions::from_mode(0o775),
                    )
                    .unwrap();
                }
                git_in(&workspace, &["add", "notes.md", "run.sh"]);
                git_in(
                    &workspace,
                    &[
                        "-c",
                        "user.name=mambo-test",
                        "-c",
                        "user.email=mambo-test@example.invalid",
                        "commit",
                        "--quiet",
                        "-m",
                        "mode variants",
                    ],
                );
            }
            WorkloadScript::CommitSymlinkAndExitZero => {
                #[cfg(unix)]
                std::os::unix::fs::symlink("agent.txt", workspace.join("loop-link")).unwrap();
                git_in(&workspace, &["add", "loop-link"]);
                git_in(
                    &workspace,
                    &[
                        "-c",
                        "user.name=mambo-test",
                        "-c",
                        "user.email=mambo-test@example.invalid",
                        "commit",
                        "--quiet",
                        "-m",
                        "symlink",
                    ],
                );
            }
            _ => {}
        }
        Ok(Box::new(FakeChild {
            script: self.script,
            index,
            state: Rc::clone(&self.state),
            stdout,
        }))
    }
}

/// SALSA-3-42: in-memory transcript store recording every appended chunk,
/// optionally failing each write to prove the fire-and-forget posture.
#[derive(Default)]
struct RecordingTranscripts {
    chunks: Arc<Mutex<Vec<(i64, String)>>>,
    fail_appends: bool,
    opened_stages: Vec<String>,
}

impl TranscriptStore for RecordingTranscripts {
    fn open(
        &mut self,
        identity: &stage_runner::adapters::StageIdentityValues,
    ) -> Option<Box<dyn TranscriptSink>> {
        self.opened_stages.push(identity.stage_name.clone());
        Some(Box::new(RecordingSink {
            chunks: Arc::clone(&self.chunks),
            fail_appends: self.fail_appends,
        }))
    }
}

struct RecordingSink {
    chunks: Arc<Mutex<Vec<(i64, String)>>>,
    fail_appends: bool,
}

impl TranscriptSink for RecordingSink {
    fn append(&mut self, seq: i64, content: &str) -> Result<(), String> {
        if self.fail_appends {
            return Err("injected transcript write failure".to_owned());
        }
        self.chunks.lock().unwrap().push((seq, content.to_owned()));
        Ok(())
    }
}

#[derive(Default)]
struct Events(Vec<ExecutionEvent>);

impl EventSink for Events {
    fn record(&mut self, event: ExecutionEvent) {
        self.0.push(event);
    }
}

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

fn load_contract(name: &str) -> StageContract {
    let text = fs::read_to_string(format!("../../contracts/stages/{name}.v0.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

struct Harness {
    fixture: Fixture,
    contract: StageContract,
    cas: MemoryCas,
    facade: FakeFacade,
    sandbox: FakeSandbox,
    supervisor: FakeSupervisor,
    events: Events,
    transcripts: RecordingTranscripts,
    inputs: BTreeMap<String, String>,
    skill_root: tempfile::TempDir,
    gateway_sandbox_host: Option<String>,
    harness: stage_runner::adapters::Harness,
    resume_checkpoint: Option<String>,
    prior_take_findings: Vec<String>,
    bar: stage_runner::bar::BarContext,
}

impl Harness {
    fn new(stage: &str, script: WorkloadScript) -> Self {
        Self::with_fixture(stage, script, fixture(), None)
    }

    /// Harness over a caller-built fixture, optionally with a caller-built
    /// `patch.v1` bundle (defaults to the standard unpoliced `patch.txt`).
    fn with_fixture(
        stage: &str,
        script: WorkloadScript,
        fixture: Fixture,
        patch: Option<Vec<u8>>,
    ) -> Self {
        let mut contract = load_contract(stage);
        let mut cas = MemoryCas::default();
        let mut inputs = BTreeMap::new();

        // Verified skill fixture for probabilistic stages.
        let skill_root = tempfile::tempdir().unwrap();
        if let Some(skill) = contract.skill_ref.as_mut() {
            let body = format!("# Skill for {stage}\nDo the stage work.\n");
            let path = skill_root.path().join(".agent/workflows");
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join(format!("{stage}.md")), &body).unwrap();
            skill.path = format!(".agent/workflows/{stage}.md");
            skill.content_hash = sha256_artifact_ref(body.as_bytes());
        }

        if stage != "test" {
            inputs.insert("ticket".to_owned(), cas.seed(b"ticket: do the work"));
        }
        if stage != "code" {
            let bundle = patch.unwrap_or_else(|| patch_bundle(&fixture));
            inputs.insert("patch".to_owned(), cas.seed(&bundle));
        }
        if stage == "test" {
            inputs.insert(
                "test-command".to_owned(),
                cas.seed(br#"{"commands": [{"argv": ["cargo", "test"], "cwd": "."}]}"#),
            );
        }

        let workspace = Rc::new(RefCell::new(None));
        let sandbox = FakeSandbox::new(&fixture, Rc::clone(&workspace));
        let supervisor = FakeSupervisor::new(script, workspace);
        Self {
            fixture,
            contract,
            cas,
            facade: FakeFacade::new(),
            sandbox,
            supervisor,
            events: Events::default(),
            transcripts: RecordingTranscripts::default(),
            inputs,
            skill_root,
            gateway_sandbox_host: Some("host.docker.internal".to_owned()),
            harness: stage_runner::adapters::Harness::default(),
            resume_checkpoint: None,
            prior_take_findings: Vec::new(),
            bar: stage_runner::bar::BarContext::default(),
        }
    }

    fn run(&mut self) -> Result<stage_runner::execution::ExecutionReport, ExecutionError> {
        let request = ExecutionRequest {
            contract: &self.contract,
            pinned_base: self.fixture.base.clone(),
            inputs: self.inputs.clone(),
            remaining_request_usd: 10.0,
            gateway_sandbox_host: self.gateway_sandbox_host.clone(),
            harness: self.harness,
            resume_checkpoint: self.resume_checkpoint.clone(),
            prior_take_findings: self.prior_take_findings.clone(),
            bar: self.bar.clone(),
        };
        let mut deps = ExecutionDeps {
            repository_root: self.skill_root.path(),
            cas: &mut self.cas,
            facade: &mut self.facade,
            sandbox: &mut self.sandbox,
            supervisor: &mut self.supervisor,
            events: &mut self.events,
            transcripts: &mut self.transcripts,
        };
        run_execution_stage(&request, &mut deps)
    }

    fn event_names(&self) -> Vec<&'static str> {
        self.events.0.iter().map(ExecutionEvent::name).collect()
    }
}

fn failure(error: ExecutionError) -> stage_runner::execution::ExecutionFailure {
    match error {
        ExecutionError::Failure(failure) => failure,
        ExecutionError::CleanupFailed { .. } => panic!("expected a primary failure"),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

/// SALSA-3-32: a stage configured for the Claude harness launches the
/// pinned Claude invocation with env-only transport — same lifecycle,
/// same facade lease, same instruction assembly; only the launch differs.
#[test]
fn claude_harness_swaps_the_launch_without_touching_the_lifecycle() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.harness = stage_runner::adapters::Harness::Claude;
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);
    assert_eq!(report.artifacts[0].name, "patch.v1");

    // The selected harness is observable, and the lifecycle is unchanged.
    let events = harness.event_names();
    assert!(events.contains(&"harness_selected"));
    assert!(harness.events.0.iter().any(
        |event| matches!(event, ExecutionEvent::HarnessSelected { harness } if harness == "claude")
    ));

    // Claude transport is env-only: the facade base URL (no /v1 suffix),
    // the token, identity headers, and the kill switches — never argv.
    let environment = harness.sandbox.launch_environment.clone().unwrap();
    assert_eq!(
        environment.get(&OsString::from("ANTHROPIC_BASE_URL")),
        Some(&OsString::from("http://host.docker.internal:43117"))
    );
    assert_eq!(
        environment.get(&OsString::from("ANTHROPIC_AUTH_TOKEN")),
        Some(&OsString::from("fake-bearer-token-value"))
    );
    assert!(environment.contains_key(&OsString::from("ANTHROPIC_CUSTOM_HEADERS")));
    assert_eq!(
        environment.get(&OsString::from("DISABLE_TELEMETRY")),
        Some(&OsString::from("1"))
    );
    let state = harness.supervisor.state.borrow();
    let argv = &state.started_argv[0];
    assert!(argv.contains(&"claude".to_owned()));
    assert!(argv.contains(&"--no-session-persistence".to_owned()));
    assert!(!argv.contains(&"codex".to_owned()));
    // Turn budget from the contract rides the permitted flag.
    assert!(argv.contains(&"--max-turns".to_owned()));
    assert!(
        argv.iter()
            .all(|arg| !arg.contains("fake-bearer-token-value") && !arg.contains("http"))
    );
    // Instruction parity: the prompt is the same verbatim assembly the
    // Codex adapter receives, behind the end-of-options separator.
    let instructions = argv.last().unwrap();
    assert!(instructions.contains("# Skill for code"));
    assert_eq!(&argv[argv.len() - 2], "--");
}

/// MAMBO-40175-03: the native `mambo-agent` harness plugs into the same
/// spawn/transcript lifecycle with the verified env contract and the
/// shell-free argv (no lease token in argv, model context window wired).
#[test]
fn mambo_agent_harness_swaps_the_launch_without_touching_the_lifecycle() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.harness = stage_runner::adapters::Harness::MamboAgent;
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);
    assert_eq!(report.artifacts[0].name, "patch.v1");

    let events = harness.event_names();
    assert!(events.contains(&"harness_selected"));
    assert!(harness.events.0.iter().any(
        |event| matches!(event, ExecutionEvent::HarnessSelected { harness } if harness == "mambo-agent")
    ));

    let environment = harness.sandbox.launch_environment.clone().unwrap();
    assert_eq!(
        environment.get(&OsString::from("MAMBO_GATEWAY_BASE_URL")),
        Some(&OsString::from("http://host.docker.internal:43117")),
        "the lease /v1 suffix is stripped for mambo-agent"
    );
    assert_eq!(
        environment.get(&OsString::from("MAMBO_STAGE_TOKEN")),
        Some(&OsString::from("fake-bearer-token-value"))
    );
    assert_eq!(
        environment.get(&OsString::from("MAMBO_MODEL")),
        Some(&OsString::from("fake-pinned-model"))
    );
    assert_eq!(
        environment.get(&OsString::from("MAMBO_REQUEST_ID")),
        Some(&OsString::from(harness.contract.request_id.to_string()))
    );
    assert_eq!(
        environment.get(&OsString::from("MAMBO_STAGE_ID")),
        Some(&OsString::from(harness.contract.stage_id.to_string()))
    );
    assert_eq!(
        environment.get(&OsString::from("MAMBO_STAGE_NAME")),
        Some(&OsString::from("code"))
    );
    assert_eq!(
        environment.len(),
        6,
        "the env contract is exactly the C1 keys"
    );

    let state = harness.supervisor.state.borrow();
    let argv = &state.started_argv[0];
    assert!(argv.contains(&"mambo-agent".to_owned()));
    assert!(!argv.contains(&"claude".to_owned()));
    assert!(!argv.contains(&"codex".to_owned()));
    let value_after = |flag: &str| {
        let index = argv
            .iter()
            .position(|arg| arg == flag)
            .unwrap_or_else(|| panic!("missing {flag}"));
        argv[index + 1].as_str()
    };
    assert_eq!(value_after("--workspace"), "/workspace");
    assert_eq!(
        value_after("--max-turns"),
        harness
            .contract
            .budgets
            .max_agent_turns
            .unwrap()
            .to_string()
    );
    assert_eq!(value_after("--max-context-tokens"), "100000");
    let instructions = argv.last().unwrap();
    assert!(instructions.starts_with("--instructions="));
    assert!(instructions.contains("# Skill for code"));
    assert!(
        argv.iter()
            .all(|arg| !arg.contains("fake-bearer-token-value") && !arg.contains("http")),
        "mambo-agent transport is env-only and carries no token in argv: {argv:?}"
    );
}

/// MAMBO-3-56 (gap #103): the pinned model the facade lease carries reaches
/// both harness launches — the Claude explicit environment and the Codex
/// `-c model=` override — so the harness never assumes a built-in default
/// model and the MAMBO-3-53 mismatch evidence stays a backstop.
#[test]
fn launches_carry_the_lease_pinned_model_for_both_harnesses() {
    // Claude harness: the model travels in the explicit environment.
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.harness = stage_runner::adapters::Harness::Claude;
    harness.run().unwrap();
    let environment = harness.sandbox.launch_environment.clone().unwrap();
    assert_eq!(
        environment.get(&OsString::from("ANTHROPIC_MODEL")),
        Some(&OsString::from("fake-pinned-model"))
    );
    {
        let state = harness.supervisor.state.borrow();
        assert!(
            state.started_argv[0]
                .iter()
                .all(|arg| !arg.contains("fake-pinned-model")),
            "Claude transport is environment-only"
        );
    }

    // Codex harness: the model travels as a `-c model=` override in argv.
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.run().unwrap();
    let state = harness.supervisor.state.borrow();
    assert!(
        state.started_argv[0].contains(&"model=fake-pinned-model".to_owned()),
        "the Codex launch carries the lease's pinned model override"
    );
}

#[test]
fn code_happy_path_shares_one_deadline_and_orders_the_lifecycle() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Report);
    assert_eq!(report.artifacts.len(), 1);
    assert_eq!(report.artifacts[0].name, "patch.v1");
    assert_eq!(report.requests_served, 3);
    let head = report.head.clone().unwrap();
    assert_ne!(head, harness.fixture.base);

    // The persisted bundle is exactly the CAS bytes under the returned digest.
    let bundle = harness.cas.objects[&report.artifacts[0].digest].clone();
    assert!(bundle.starts_with(b"# v2 git bundle\n"));
    assert!(String::from_utf8_lossy(&bundle).contains(&harness.fixture.base));
    assert_eq!(harness.cas.media_types, vec!["application/x-git-bundle"]);

    // Exact lifecycle order.
    assert_eq!(
        harness.event_names(),
        vec![
            "workspace_provisioned",
            "facade_registered",
            "sandbox_launch_started",
            "sandbox_launched",
            "harness_selected",
            "workload_exec_started",
            "agent_completed",
            "sandbox_quiesced",
            "facade_revoked",
            "artifact_exported",
            "cas_persisted",
            "sandbox_destroyed",
        ]
    );

    // One deadline, shared by launch, workload supervision, and quiescence.
    let launch = harness.sandbox.launch_deadline.unwrap();
    let quiesce = harness.sandbox.quiesce_deadline.unwrap();
    let wait = harness.supervisor.state.borrow().wait_deadline.unwrap();
    assert_eq!(launch, quiesce);
    assert_eq!(launch, wait);

    // The token travels only in the explicit environment, never in argv.
    let environment = harness.sandbox.launch_environment.clone().unwrap();
    assert_eq!(
        environment.get(&OsString::from("MAMBO_STAGE_TOKEN")),
        Some(&OsString::from("fake-bearer-token-value"))
    );
    {
        let state = harness.supervisor.state.borrow();
        assert_eq!(state.started_argv.len(), 1, "no runner-level retry");
        let argv = &state.started_argv[0];
        assert!(
            argv.iter()
                .all(|arg| !arg.contains("fake-bearer-token-value"))
        );
        assert_eq!(argv[0], "docker");
        assert_eq!(argv[1], "exec");
        assert!(argv.contains(&"codex".to_owned()));
        // AC3 (SALSA-2-21): the registration advertised the host-local
        // bind (127.0.0.1:43117); the agent must be configured with the
        // container-visible URL and never the host-local one.
        assert!(
            argv.iter()
                .any(|arg| arg.contains("http://host.docker.internal:43117/v1")),
            "codex argv must carry the container-visible facade URL"
        );
        assert!(argv.iter().all(|arg| !arg.contains("127.0.0.1")));
    }

    // AC2/AC3 (SALSA-2-21): the launch carried the gateway endpoint —
    // configured hostname paired with the facade's actually-bound port.
    assert_eq!(
        harness.sandbox.launch_gateway,
        Some(Some(("host.docker.internal".to_owned(), 43117)))
    );

    // Registration carried the contract budget and transport retry bound.
    assert!(matches!(
        &harness.facade.calls[0],
        FacadeCall::Register { stage_name, budget, remaining_request_usd, transport_retry_max_attempts }
            if stage_name == "code"
                && budget.max_agent_turns == 250
                && (budget.cost_usd - 3.0).abs() < f64::EPSILON
                && (*remaining_request_usd - 10.0).abs() < f64::EPSILON
                && *transport_retry_max_attempts == 2
    ));
    assert!(harness.sandbox.destroyed);
}

#[test]
fn fix_materializes_patch_first_and_exports_bundle_plus_diff() {
    let mut harness = Harness::new("fix", WorkloadScript::CommitAndSucceed);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Report);
    let names: Vec<&str> = report
        .artifacts
        .iter()
        .map(|artifact| artifact.name.as_str())
        .collect();
    assert_eq!(names, vec!["patch.v1", "patch-diff.v1"]);

    let events = harness.event_names();
    assert_eq!(events[1], "patch_materialized");
    let diff = harness.cas.objects[&report.artifacts[1].digest].clone();
    let diff_text = String::from_utf8(diff).unwrap();
    assert!(diff_text.contains("+agent work"));
    // The exported range spans pinned_base..HEAD: both the materialized
    // patch commit and the agent's fix commit are beyond the base.
    assert!(diff_text.contains("+patched"));
}

#[test]
fn review_persists_two_exact_artifacts_and_routes_the_verdict() {
    let mut harness = Harness::new("review", WorkloadScript::ReviewAndSucceed);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Hold);
    assert_eq!(report.artifacts.len(), 2);
    assert_eq!(report.artifacts[0].name, "review.v1");
    assert_eq!(report.artifacts[1].name, "review-findings.v1");
    assert_eq!(
        harness.cas.objects[&report.artifacts[0].digest],
        b"## Review\nSolid.\n".to_vec()
    );
    assert_eq!(
        harness.cas.objects[&report.artifacts[1].digest],
        br#"{"verdict": "HOLD", "findings": [{"id": 1}]}"#.to_vec()
    );
    assert_eq!(
        harness.cas.media_types,
        vec!["text/markdown", "application/json"]
    );
}

/// Citation grounding (the `.lockedfiles:19-48` incident shape): a HOLD
/// whose blocking findings cite a nonexistent file and a phantom line
/// range in a real one-line file is demoted to GO; the findings artifact
/// preserves both findings verbatim under explicit `ungrounded` markers
/// and the demotion is an observable lifecycle event.
#[test]
fn phantom_cited_hold_is_demoted_to_go_with_marked_findings() {
    // The reviewed tree (fixture base + patch commit) contains exactly
    // `base.txt` (1 line) and `patch.txt` (1 line).
    let findings = r#"{"verdict": "HOLD", "findings": [
        {"severity": "blocking", "file": "phantom/config.rs", "location": "19-48", "issue": "invented file"},
        {"severity": "blocking", "file": "patch.txt", "location": "19-48", "issue": "invented lines"}
    ]}"#;
    let mut harness = Harness::new("review", WorkloadScript::ReviewWithFindings(findings));
    let report = harness.run().unwrap();

    // All blocking findings are ungrounded: go-equivalent, no hold burned.
    assert_eq!(report.verdict, StageVerdict::Go);
    assert_eq!(report.artifacts[1].name, "review-findings.v1");
    let persisted = harness.cas.objects[&report.artifacts[1].digest].clone();
    let value: serde_json::Value = serde_json::from_slice(&persisted).unwrap();
    // The reviewer's literal verdict stays in evidence; both findings are
    // preserved (original fields intact) under the explicit marker.
    assert_eq!(value["verdict"], "HOLD");
    for (index, detail) in [(0, "invented file"), (1, "invented lines")] {
        let finding = &value["findings"][index];
        assert_eq!(finding["issue"], detail);
        assert!(
            finding["ungrounded"].as_str().unwrap().contains("demoted"),
            "finding {index} must carry the ungrounded marker: {finding}"
        );
    }
    // The pathology is observable as a lifecycle event (counts only).
    assert!(harness.events.0.iter().any(|event| matches!(
        event,
        ExecutionEvent::ReviewFindingsUngrounded {
            blocking: 2,
            ungrounded: 2,
            verdict_demoted: true,
        }
    )));
}

/// A grounded HOLD is untouched by citation grounding: same verdict, the
/// exact findings bytes, and no demotion event.
#[test]
fn grounded_hold_passes_citation_grounding_byte_identical() {
    let findings = r#"{"verdict": "HOLD", "findings": [{"severity": "blocking", "file": "patch.txt", "line": 1, "issue": "real defect"}]}"#;
    let mut harness = Harness::new("review", WorkloadScript::ReviewWithFindings(findings));
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Hold);
    assert_eq!(
        harness.cas.objects[&report.artifacts[1].digest],
        findings.as_bytes()
    );
    assert!(
        !harness
            .event_names()
            .contains(&"review_findings_ungrounded")
    );
}

#[test]
fn malformed_review_outputs_fail_closed_before_cas_persistence() {
    let mut harness = Harness::new("review", WorkloadScript::BadReviewAndSucceed);
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Format);
    assert!(harness.cas.media_types.is_empty(), "nothing persisted");
    assert_eq!(harness.facade.revoked(), 1);
    assert!(harness.sandbox.destroyed);
}

#[test]
fn test_stage_is_deterministic_with_exit_derived_verdicts() {
    for (code, verdict) in [(0, StageVerdict::Pass), (7, StageVerdict::Fail)] {
        let mut harness = Harness::new("test", WorkloadScript::Exit(code));
        let report = harness.run().unwrap();
        assert_eq!(report.verdict, verdict);
        assert_eq!(report.artifacts[0].name, "test-report.v2");
        if verdict == StageVerdict::Pass {
            // Digest-after-verify: a passing test additionally exports
            // the canonical result tree of the tested HEAD.
            assert_eq!(report.artifacts.len(), 2);
            assert_eq!(report.artifacts[1].name, "result-tree.v1");
            let head = report.head.clone().expect("tested HEAD is recorded");
            assert_eq!(head.len(), 40, "head is a full commit id");
            let archive = harness.cas.objects[&report.artifacts[1].digest].clone();
            assert!(!archive.is_empty(), "archive carries the tested tree");
            assert!(
                harness
                    .cas
                    .media_types
                    .contains(&"application/x-tar".to_owned())
            );
        } else {
            assert_eq!(report.artifacts.len(), 1);
            assert!(report.head.is_none(), "no result tree on failure");
        }

        // Zero facade/model interactions on the deterministic path.
        assert!(harness.facade.calls.is_empty());
        let environment = harness.sandbox.launch_environment.clone().unwrap();
        assert!(environment.is_empty(), "no token, no identity env");
        // SALSA-2-21: no lease, no gateway allow in the proxy policy.
        assert_eq!(harness.sandbox.launch_gateway, Some(None));

        {
            let state = harness.supervisor.state.borrow();
            let argv = &state.started_argv[0];
            assert_eq!(
                argv[..5],
                [
                    "docker".to_owned(),
                    "exec".to_owned(),
                    "-w".to_owned(),
                    "/workspace".to_owned(),
                    "mambo-plane-a-fake".to_owned()
                ]
            );
            assert!(argv.iter().all(|arg| !arg.contains("codex")));
        }

        let report_bytes = harness.cas.objects[&report.artifacts[0].digest].clone();
        let parsed: serde_json::Value = serde_json::from_slice(&report_bytes).unwrap();
        assert_eq!(parsed["schema_version"], "test-report.v2");
        assert_eq!(parsed["commands"][0]["exit_code"], code);
        assert_eq!(
            parsed["commands"][0]["verdict"],
            if code == 0 { "pass" } else { "fail" }
        );
        if code == 0 {
            assert_eq!(parsed["failure"], serde_json::Value::Null);
        } else {
            let detail = parsed["failure"].as_str().unwrap();
            assert!(detail.contains("command 1"), "{detail}");
            assert!(detail.contains("cargo"), "{detail}");
        }

        // The report lands only after quiescence.
        let events = harness.event_names();
        let quiesced = events.iter().position(|name| *name == "sandbox_quiesced");
        let persisted = events.iter().position(|name| *name == "cas_persisted");
        assert!(quiesced.unwrap() < persisted.unwrap());
    }
}

const ORDERED_TEST_COMMANDS: &[u8] = br#"{"commands": [
    {"argv": ["cargo", "test", "--workspace"], "cwd": "crates"},
    {"argv": ["npm", "test"], "cwd": "products/video-call-evaluation"},
    {"argv": ["npm", "run", "build"], "cwd": "products/video-call-evaluation"}
]}"#;

/// SALSA-3-43 AC2 (fail path): with an ordered command list where the
/// second command fails, the stage executes strictly in order, stops at
/// the first failure, and the persisted `test-report.v2` names the
/// failing command's identity and carries its output.
#[test]
fn multi_command_test_stage_stops_at_the_first_failure_with_identity() {
    let mut harness = Harness::new("test", WorkloadScript::ExitSequence(&[0, 3, 0]));
    let digest = harness.cas.seed(ORDERED_TEST_COMMANDS);
    harness.inputs.insert("test-command".to_owned(), digest);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    assert_eq!(report.artifacts.len(), 1, "no result tree on failure");
    assert_eq!(report.artifacts[0].name, "test-report.v2");

    // Strict order with per-command cwd; the third command never started.
    {
        let state = harness.supervisor.state.borrow();
        assert_eq!(state.started_argv.len(), 2, "first failure stops the run");
        assert!(state.started_argv[0].contains(&"cargo".to_owned()));
        assert!(state.started_argv[0].contains(&"/workspace/crates".to_owned()));
        assert!(state.started_argv[1].contains(&"npm".to_owned()));
        assert!(
            state.started_argv[1].contains(&"/workspace/products/video-call-evaluation".to_owned())
        );
    }

    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["schema_version"], "test-report.v2");
    assert_eq!(parsed["verdict"], "fail");
    let commands = parsed["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 2, "only executed commands are reported");
    assert_eq!(commands[0]["verdict"], "pass");
    assert_eq!(commands[0]["exit_code"], 0);
    assert_eq!(commands[1]["verdict"], "fail");
    assert_eq!(commands[1]["exit_code"], 3);
    assert_eq!(commands[1]["argv"][0], "npm");
    assert_eq!(commands[1]["cwd"], "products/video-call-evaluation");
    assert!(
        commands[1]["stderr_tail"]
            .as_str()
            .unwrap()
            .contains("stderr of command 2"),
        "failing command output is captured"
    );
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("command 2"), "{detail}");
    assert!(detail.contains("npm"), "{detail}");
    assert!(
        detail.contains("products/video-call-evaluation"),
        "{detail}"
    );
    assert!(detail.contains("exit code 3"), "{detail}");
    assert!(
        detail.contains("subsequent commands did not run"),
        "{detail}"
    );

    // The deterministic path still never touches the facade.
    assert!(harness.facade.calls.is_empty());
    assert!(harness.sandbox.destroyed, "cleanup still runs");
}

/// SALSA-3-43 AC2 (pass path): a pass verdict requires EVERY command in
/// the ordered list to succeed — all of them run, in order, and the
/// result tree is captured exactly as for the single-command stage.
#[test]
fn multi_command_test_stage_passes_only_when_every_command_succeeds() {
    let mut harness = Harness::new("test", WorkloadScript::ExitSequence(&[0, 0, 0]));
    let digest = harness.cas.seed(ORDERED_TEST_COMMANDS);
    harness.inputs.insert("test-command".to_owned(), digest);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    assert_eq!(report.artifacts[0].name, "test-report.v2");
    assert_eq!(report.artifacts[1].name, "result-tree.v1");
    assert!(report.head.is_some(), "tested HEAD recorded on pass");

    {
        let state = harness.supervisor.state.borrow();
        assert_eq!(state.started_argv.len(), 3, "every command ran");
        assert!(state.started_argv[0].contains(&"cargo".to_owned()));
        assert!(state.started_argv[2].contains(&"build".to_owned()));
    }

    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "pass");
    assert_eq!(parsed["failure"], serde_json::Value::Null);
    let commands = parsed["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 3);
    assert!(commands.iter().all(|command| command["verdict"] == "pass"));
    // MAMBO-V2-03: a legacy clause-less list is NOT a QA bar — no
    // measures, no clause annotations, no receipt requirement.
    assert!(report.measures.is_empty());
    assert!(
        commands
            .iter()
            .all(|command| command.get("clause").is_none())
    );
    assert!(parsed.get("bar").is_none());

    // One workload_exec_started per command, one test completion.
    let events = harness.event_names();
    assert_eq!(
        events
            .iter()
            .filter(|name| **name == "workload_exec_started")
            .count(),
        3
    );
    assert_eq!(
        events
            .iter()
            .filter(|name| **name == "test_completed")
            .count(),
        1
    );
}

// ---------------------------------------------------------------------------
// MAMBO-V2-03: the QA bar — clause execution, bar-met conjunct, measures,
// divergence, continuity ledger.
// ---------------------------------------------------------------------------

/// A two-clause QA bar: `suite` (functional, with a configurable retry
/// budget) then `inv.clean` (invariant, no retries).
fn bar_commands(suite_retries: u8) -> Vec<u8> {
    format!(
        r#"{{"commands": [
            {{"argv": ["cargo", "test"], "cwd": "crates",
              "clause": {{"id": "suite", "class": "functional", "retries": {suite_retries}}}}},
            {{"argv": ["sh", "invariants.sh"], "cwd": ".",
              "clause": {{"id": "inv.clean", "class": "invariant"}}}}
        ]}}"#
    )
    .into_bytes()
}

/// A test-stage harness over a v2 QA bar, with the envelope's verify
/// checks supplied through the bar context.
fn bar_harness(
    script: WorkloadScript,
    suite_retries: u8,
    checks: impl Fn(&str) -> Vec<stage_runner::bar::VerifyCheck>,
) -> Harness {
    let mut harness = Harness::new("test", script);
    let digest = harness.cas.seed(&bar_commands(suite_retries));
    harness.inputs.insert("test-command".to_owned(), digest);
    let patch = harness.inputs["patch"].clone();
    harness.bar.verify_checks = checks(&patch);
    harness
}

fn passing_receipt(name: &str, patch: &str) -> stage_runner::bar::VerifyCheck {
    stage_runner::bar::VerifyCheck {
        name: name.to_owned(),
        passed: true,
        detail: Some(format!(
            "verify-report.v1={},patch={patch}",
            stage_runner::sha256_artifact_ref(b"verify report")
        )),
    }
}

/// MAMBO-V2-03 (happy path): `bar-met` holds when ALL QA-class clauses
/// pass AND a passing verify receipt names the candidate tree. The
/// per-clause measures render the exact attempt-scoped grammar, and the
/// continuity ledger is CAS-persisted with its digest on a measure.
#[test]
fn bar_met_requires_every_clause_and_a_matching_verify_receipt() {
    let mut harness = bar_harness(WorkloadScript::ExitSequence(&[0, 0]), 1, |patch| {
        vec![passing_receipt("verify:attempt:1", patch)]
    });
    harness.bar.publication_branch = Some("mambo/publication/r1".to_owned());
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    assert_eq!(report.artifacts[0].name, "test-report.v2");
    assert_eq!(report.artifacts[1].name, "continuity-ledger.v1");
    assert_eq!(report.artifacts[2].name, "result-tree.v1");
    assert!(report.head.is_some(), "tested HEAD recorded on bar-met");

    // The exact measure grammar, attempt-scoped, in clause order, plus
    // the continuity-ledger digest measure. Flat strings only.
    assert_eq!(
        report.measures,
        vec![
            "bar.clause.suite:test-attempt-1=pass(retries=0)".to_owned(),
            "bar.clause.inv.clean:test-attempt-1=pass(retries=0)".to_owned(),
            format!(
                "continuity.ledger:test-attempt-1={}",
                report.artifacts[1].digest
            ),
        ]
    );

    // The report's bar section: provenance `test`, bar_met, receipt.
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["bar"]["provenance"], "test");
    assert_eq!(parsed["bar"]["bar_met"], true);
    assert_eq!(parsed["bar"]["verify_receipt"]["satisfied"], true);
    assert_eq!(parsed["commands"][0]["clause"]["id"], "suite");
    assert_eq!(parsed["commands"][0]["clause"]["class"], "functional");
    assert_eq!(parsed["commands"][1]["clause"]["id"], "inv.clean");

    // Continuity ledger (spec §8): per-clause state, publication branch,
    // probe inventory digests — resumable without evidence loss.
    let ledger: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[1].digest]).unwrap();
    assert_eq!(ledger["schema_version"], "continuity-ledger.v1");
    assert_eq!(ledger["bar_met"], true);
    assert_eq!(ledger["publication_branch"], "mambo/publication/r1");
    assert_eq!(
        ledger["probe_inventory"]["test-command"],
        harness.inputs["test-command"]
    );
    assert_eq!(ledger["probe_inventory"]["patch"], harness.inputs["patch"]);
    let clauses = ledger["clauses"].as_array().unwrap();
    assert_eq!(clauses.len(), 2);
    assert_eq!(clauses[0]["id"], "suite");
    assert_eq!(clauses[0]["outcome"], "pass(retries=0)");
    assert_eq!(clauses[0]["retried_pass"], false);
}

/// MAMBO-V2-03 (receipt direction): with every clause green, bar-met is
/// still NOT met when the verify receipt mismatches the candidate tree,
/// carries the pre-v2 single-field form, is from a failing round, or is
/// absent entirely — fail-closed in every direction.
#[test]
fn receipt_defects_fail_bar_met_even_when_every_clause_is_green() {
    type CheckBuilder = fn(&str) -> Vec<stage_runner::bar::VerifyCheck>;
    let mismatched: CheckBuilder = |_patch| {
        vec![stage_runner::bar::VerifyCheck {
            name: "verify:attempt:1".to_owned(),
            passed: true,
            detail: Some(format!(
                "verify-report.v1={},patch={}",
                stage_runner::sha256_artifact_ref(b"verify report"),
                stage_runner::sha256_artifact_ref(b"some other candidate"),
            )),
        }]
    };
    let single_field: CheckBuilder = |_patch| {
        vec![stage_runner::bar::VerifyCheck {
            name: "verify:attempt:1".to_owned(),
            passed: true,
            detail: Some(format!(
                "verify-report.v1={}",
                stage_runner::sha256_artifact_ref(b"verify report")
            )),
        }]
    };
    let latest_failed: CheckBuilder = |patch| {
        vec![
            passing_receipt("verify:attempt:1", patch),
            stage_runner::bar::VerifyCheck {
                name: "verify:attempt:2".to_owned(),
                passed: false,
                detail: None,
            },
        ]
    };
    let absent: CheckBuilder = |_patch| Vec::new();
    for (label, checks) in [
        ("mismatched patch digest", mismatched),
        ("pre-v2 single-field receipt", single_field),
        ("latest verify round failed", latest_failed),
        ("no verify record", absent),
    ] {
        let mut harness = bar_harness(WorkloadScript::ExitSequence(&[0, 0]), 0, checks);
        let report = harness.run().unwrap();
        assert_eq!(report.verdict, StageVerdict::Fail, "{label}");
        assert!(
            report.artifacts.iter().all(|a| a.name != "result-tree.v1"),
            "{label}: no result tree when bar is not met"
        );
        let parsed: serde_json::Value =
            serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
        assert_eq!(parsed["bar"]["bar_met"], false, "{label}");
        assert_eq!(
            parsed["bar"]["verify_receipt"]["satisfied"], false,
            "{label}"
        );
        let detail = parsed["failure"].as_str().unwrap();
        assert!(
            detail.contains("verify-receipt conjunct refused"),
            "{label}: {detail}"
        );
        // Clause evidence still rides the measures: the clauses DID pass.
        assert_eq!(
            report.measures[0], "bar.clause.suite:test-attempt-1=pass(retries=0)",
            "{label}"
        );
    }
}

/// MAMBO-V2-03 (clause direction): a failing clause fails bar-met even
/// with a perfectly matching receipt — and unlike the legacy list, EVERY
/// clause still executes so the evidence is complete.
#[test]
fn clause_failure_fails_the_bar_but_every_clause_still_runs() {
    let mut harness = bar_harness(WorkloadScript::ExitSequence(&[2, 0]), 0, |patch| {
        vec![passing_receipt("verify:attempt:1", patch)]
    });
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    {
        let state = harness.supervisor.state.borrow();
        assert_eq!(
            state.started_argv.len(),
            2,
            "the bar executes every clause; no first-failure stop"
        );
    }
    assert_eq!(
        report.measures[..2],
        [
            "bar.clause.suite:test-attempt-1=fail(retries=0)".to_owned(),
            "bar.clause.inv.clean:test-attempt-1=pass(retries=0)".to_owned(),
        ]
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["bar"]["bar_met"], false);
    assert_eq!(
        parsed["bar"]["verify_receipt"]["satisfied"], true,
        "the receipt alone cannot carry a failing clause"
    );
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("suite"), "{detail}");
    assert!(detail.contains("QA bar not met"), "{detail}");
    // The raw failing-clause output rides the report into the fix round,
    // attributable to its clause.
    assert_eq!(parsed["commands"][0]["clause"]["id"], "suite");
    assert!(
        parsed["commands"][0]["stderr_tail"]
            .as_str()
            .unwrap()
            .contains("stderr of command 1")
    );
}

/// MAMBO-V2-03: a clause pass that consumed a bounded retry is recorded
/// as `pass(retries=1)` — flagged, never laundered into a clean pass.
#[test]
fn retried_pass_consumes_a_bounded_retry_and_is_flagged() {
    let mut harness = bar_harness(WorkloadScript::ExitSequence(&[5, 0, 0]), 1, |patch| {
        vec![passing_receipt("verify:attempt:1", patch)]
    });
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass, "retried pass still met");
    assert_eq!(
        report.measures[..2],
        [
            "bar.clause.suite:test-attempt-1=pass(retries=1)".to_owned(),
            "bar.clause.inv.clean:test-attempt-1=pass(retries=0)".to_owned(),
        ]
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    // Both physical runs of the retried clause are reported, with their
    // retry indices.
    let commands = parsed["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 3);
    assert_eq!(commands[0]["clause"]["id"], "suite");
    assert_eq!(commands[0]["clause"]["retry"], 0);
    assert_eq!(commands[0]["verdict"], "fail");
    assert_eq!(commands[1]["clause"]["id"], "suite");
    assert_eq!(commands[1]["clause"]["retry"], 1);
    assert_eq!(commands[1]["verdict"], "pass");
    let ledger: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[1].digest]).unwrap();
    assert_eq!(ledger["clauses"][0]["retried_pass"], true);
    assert_eq!(ledger["clauses"][0]["retries_used"], 1);
}

/// MAMBO-V2-03 (determinism duty): identical inputs re-run must
/// reproduce per-clause outcomes — a changed outcome is itself recorded
/// as a `bar.divergence` measure (bar defect lane), attempt-scoped.
#[test]
fn clause_outcome_divergence_from_prior_round_is_recorded() {
    let mut harness = bar_harness(WorkloadScript::ExitSequence(&[0, 0]), 0, |patch| {
        vec![passing_receipt("verify:attempt:2", patch)]
    });
    harness.bar.test_attempt = 2;
    harness.bar.prior_clause_outcomes = BTreeMap::from([
        ("suite".to_owned(), "fail(retries=0)".to_owned()),
        ("inv.clean".to_owned(), "pass(retries=0)".to_owned()),
    ]);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    assert_eq!(
        report.measures[..3],
        [
            "bar.clause.suite:test-attempt-2=pass(retries=0)".to_owned(),
            "bar.clause.inv.clean:test-attempt-2=pass(retries=0)".to_owned(),
            "bar.divergence:test-attempt-2=suite:prior=fail(retries=0),now=pass(retries=0)"
                .to_owned(),
        ]
    );
    let ledger: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[1].digest]).unwrap();
    assert_eq!(
        ledger["divergence"][0],
        "bar.divergence:test-attempt-2=suite:prior=fail(retries=0),now=pass(retries=0)"
    );
}

const VERIFY_COMMANDS: &[u8] = br#"{"profile": "rust", "commands": [
    {"argv": ["cargo", "fmt", "--check"], "cwd": "crates"},
    {"argv": ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"], "cwd": "crates"},
    {"argv": ["cargo", "test", "--workspace"], "cwd": "crates"}
]}"#;

/// Verify harness over a caller-built fixture and patch (MAMBO-3-50's
/// guard tests exercise real diffs). The default harness ticket carries no
/// `Authorized test removals:` or `Deliverable paths:` declarations.
fn verify_harness_with(
    script: WorkloadScript,
    fixture: Fixture,
    patch: Option<Vec<u8>>,
) -> Harness {
    let mut harness = Harness::with_fixture("verify", script, fixture, patch);
    let digest = harness.cas.seed(VERIFY_COMMANDS);
    harness.inputs.insert("verify-command".to_owned(), digest);
    harness
}

fn verify_harness(script: WorkloadScript) -> Harness {
    verify_harness_with(script, fixture(), None)
}

/// Replace the harness ticket with one carrying the given body (MAMBO-3-50:
/// the ticket's declarations are the guards' only escape hatches).
fn seed_ticket(harness: &mut Harness, body: &str) {
    let digest = harness.cas.seed(body.as_bytes());
    harness.inputs.insert("ticket".to_owned(), digest);
}

/// A seven-start verify script (MAMBO-3-50): three green commands, then
/// the four inventory listings — candidate full, candidate ignored-only,
/// base full, base ignored-only — with scripted listing stdout.
fn green_verify_script(
    candidate_all: &'static str,
    candidate_ignored: &'static str,
    base_all: &'static str,
    base_ignored: &'static str,
) -> WorkloadScript {
    // Leak the small per-test step tables: WorkloadScript is Copy over
    // 'static data by design.
    let steps: &'static [(i32, &'static str)] = Vec::leak(vec![
        (0, ""),
        (0, ""),
        (0, ""),
        (0, candidate_all),
        (0, candidate_ignored),
        (0, base_all),
        (0, base_ignored),
    ]);
    WorkloadScript::ExitSequenceWithStdout(steps)
}

/// A steady inventory: the same single active test at base and candidate.
fn steady_green_script() -> WorkloadScript {
    green_verify_script(
        "alpha::keeps_working: test\n",
        "",
        "alpha::keeps_working: test\n",
        "",
    )
}

/// The registered verify profile WITH a pinned mutation table
/// (MAMBO-3-51): the plane is profile-dispatched and version-pinned.
const VERIFY_COMMANDS_MUTATION: &[u8] = br#"{"profile": "rust", "commands": [
    {"argv": ["cargo", "fmt", "--check"], "cwd": "crates"},
    {"argv": ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"], "cwd": "crates"},
    {"argv": ["cargo", "test", "--workspace"], "cwd": "crates"}
], "mutation": {"cargo_mutants_version": "27.1.0", "cwd": "crates"}}"#;

/// A ticket declaring one mutation scope (a named function inside the
/// declared deliverable paths), with an optional wall-time bound entry.
fn mutation_ticket(bound: Option<&str>) -> String {
    let bound_entry = bound.map_or_else(String::new, |entry| format!("- {entry}\n"));
    format!(
        "# Ticket\n\nDeliverable paths:\n- crates/demo/src/lib.rs\n\n\
         Mutation policy:\n- crates/demo/src/lib.rs::controller\n{bound_entry}"
    )
}

/// A verify harness whose stage reaches the mutation plane (MAMBO-3-51):
/// three green commands, four steady inventory listings, the pinned
/// cargo-mutants version probe, then the given per-scope runs — with the
/// scripted `mutants.out` evidence seeded into the workspace. A scope run
/// past the end of the step table observes the supervision deadline.
fn mutation_harness(
    scope_steps: &[(i32, &'static str)],
    files: &'static [(&'static str, &'static str)],
    ticket: &str,
) -> Harness {
    let mut steps = vec![
        (0, ""),
        (0, ""),
        (0, ""),
        (0, "alpha::keeps_working: test\n"),
        (0, ""),
        (0, "alpha::keeps_working: test\n"),
        (0, ""),
        (0, "cargo-mutants 27.1.0\n"),
    ];
    steps.extend_from_slice(scope_steps);
    let script = WorkloadScript::ExitSequenceWithStdoutAndFiles {
        steps: Vec::leak(steps),
        files,
    };
    let mut harness = Harness::with_fixture("verify", script, fixture(), None);
    let digest = harness.cas.seed(VERIFY_COMMANDS_MUTATION);
    harness.inputs.insert("verify-command".to_owned(), digest);
    seed_ticket(&mut harness, ticket);
    harness
}

/// MAMBO-3-49: the deterministic verify stage runs the resolved profile's
/// commands strictly in order with zero model interactions; a clean run
/// (every command exits 0) persists a passing `verify-report.v1` whose
/// per-command results carry full outputs AND their content digests
/// (AC5's report shape), with no result tree — publication stays with the
/// post-review test stage.
#[test]
fn verify_stage_passes_only_when_green_and_clean_and_reports_output_digests() {
    let mut harness = verify_harness(steady_green_script());
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    assert_eq!(report.artifacts.len(), 1, "no result tree from verify");
    assert_eq!(report.artifacts[0].name, "verify-report.v1");
    assert!(report.head.is_none(), "verify publishes nothing");

    // Zero facade/model interactions on the deterministic path (ADR-0003).
    assert!(harness.facade.calls.is_empty());
    let environment = harness.sandbox.launch_environment.clone().unwrap();
    assert!(environment.is_empty(), "no token, no identity env");
    assert_eq!(harness.sandbox.launch_gateway, Some(None));

    // Strict order with per-command cwd, then the four inventory
    // listings the test-integrity guard derives from the registered
    // `cargo test` command (MAMBO-3-50).
    {
        let state = harness.supervisor.state.borrow();
        assert_eq!(
            state.started_argv.len(),
            7,
            "every command ran, then four inventory listings"
        );
        assert!(state.started_argv[0].contains(&"fmt".to_owned()));
        assert!(state.started_argv[1].contains(&"clippy".to_owned()));
        assert!(state.started_argv[2].contains(&"test".to_owned()));
        assert!(
            state.started_argv[0].contains(&"/workspace/crates".to_owned()),
            "per-command cwd is honored"
        );
        for (index, listing) in state.started_argv.iter().enumerate().skip(3) {
            assert!(
                listing.contains(&"--list".to_owned()),
                "start {index} is an inventory listing"
            );
            assert!(
                listing.contains(&"/workspace/crates".to_owned()),
                "listings honor the registered command's cwd"
            );
        }
        assert!(!state.started_argv[3].contains(&"--ignored".to_owned()));
        assert!(state.started_argv[4].contains(&"--ignored".to_owned()));
        assert!(!state.started_argv[5].contains(&"--ignored".to_owned()));
        assert!(state.started_argv[6].contains(&"--ignored".to_owned()));
    }

    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["schema_version"], "verify-report.v1");
    assert_eq!(parsed["profile"], "rust");
    assert_eq!(parsed["verdict"], "pass");
    assert_eq!(parsed["failure"], serde_json::Value::Null);
    // MAMBO-3-50: a clean pass reports zero guard findings and the four
    // inventory listings as auditable command runs.
    assert_eq!(parsed["guard_findings"], serde_json::json!([]));
    assert_eq!(parsed["inventory_commands"].as_array().unwrap().len(), 4);
    // MAMBO-3-51 AC3: a ticket with no `Mutation policy:` section skips
    // the mutation plane, and the report says so explicitly.
    assert_eq!(parsed["mutation"]["status"], "skipped");
    assert_eq!(
        parsed["mutation"]["reason"],
        "the ticket declares no `Mutation policy:` section"
    );
    assert_eq!(parsed["mutation_commands"], serde_json::json!([]));
    let commands = parsed["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 3);
    for command in commands {
        assert_eq!(command["verdict"], "pass");
        assert_eq!(command["exit_code"], 0);
        assert!(command["duration_ms"].as_u64().is_some());
        // The per-command output digests are the content digests of the
        // captured outputs — verifiable from the report bytes alone.
        let stdout = command["stdout"].as_str().unwrap();
        let stderr = command["stderr"].as_str().unwrap();
        assert_eq!(
            command["stdout_digest"].as_str().unwrap(),
            sha256_artifact_ref(stdout.as_bytes())
        );
        assert_eq!(
            command["stderr_digest"].as_str().unwrap(),
            sha256_artifact_ref(stderr.as_bytes())
        );
    }

    let events = harness.event_names();
    assert_eq!(
        events
            .iter()
            .filter(|name| **name == "verify_completed")
            .count(),
        1
    );
}

/// MAMBO-3-49 AC1 (runner half): a candidate whose first check (the
/// `cargo fmt --check` slot) exits non-zero FAILS the verify stage at that
/// command — subsequent commands never start, the report names the failing
/// command's identity, and the verdict routes FAIL (the machine half then
/// routes FAIL to fix without consuming review budget).
#[test]
fn verify_stage_fails_at_the_first_unclean_command_with_identity() {
    let mut harness = verify_harness(WorkloadScript::ExitSequence(&[5, 0, 0]));
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    assert_eq!(report.artifacts.len(), 1);
    assert_eq!(report.artifacts[0].name, "verify-report.v1");

    {
        let state = harness.supervisor.state.borrow();
        assert_eq!(state.started_argv.len(), 1, "first failure stops the run");
    }

    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "fail");
    let commands = parsed["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 1, "only executed commands are reported");
    assert_eq!(commands[0]["exit_code"], 5);
    assert_eq!(commands[0]["verdict"], "fail");
    assert!(
        commands[0]["stderr"]
            .as_str()
            .unwrap()
            .contains("stderr of command 1"),
        "failing command output is captured in full"
    );
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("command 1"), "{detail}");
    assert!(detail.contains("fmt"), "{detail}");
    assert!(detail.contains("exit code 5"), "{detail}");
    assert!(
        detail.contains("subsequent commands did not run"),
        "{detail}"
    );

    assert!(harness.facade.calls.is_empty());
    assert!(harness.sandbox.destroyed, "cleanup still runs");
}

/// MAMBO-3-50 AC1 (negative): a candidate whose suites are all green but
/// whose active test inventory lost `alpha::deleted_test` FAILs the verify
/// stage, naming the vanished test in a machine-readable finding and in
/// the failure summary — green is not enough when tests were deleted.
#[test]
fn verify_guard_fails_an_unauthorized_test_removal_naming_it() {
    let script = green_verify_script(
        "alpha::keeps_working: test\n",
        "",
        "alpha::keeps_working: test\nalpha::deleted_test: test\n",
        "",
    );
    let mut harness = verify_harness(script);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "fail");
    // Every green-and-clean command still passed — the guard is the
    // failure, with the exact test named machine-readably.
    for command in parsed["commands"].as_array().unwrap() {
        assert_eq!(command["verdict"], "pass");
    }
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "test-inventory");
    let message = findings[0]["message"].as_str().unwrap();
    assert!(message.contains("alpha::deleted_test"), "{message}");
    assert!(
        message.contains("removed, renamed, or excluded"),
        "{message}"
    );
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("test-integrity guards"), "{detail}");
    assert!(detail.contains("alpha::deleted_test"), "{detail}");
    // The four listings are reported as auditable runs.
    assert_eq!(parsed["inventory_commands"].as_array().unwrap().len(), 4);
    assert!(harness.sandbox.destroyed, "cleanup still runs");
}

/// MAMBO-3-50 AC1 (positive): the SAME candidate passes when the ticket's
/// `Authorized test removals:` block names the removed test exactly — the
/// ticket, not the agent, holds the escape hatch.
#[test]
fn verify_guard_passes_the_same_removal_when_the_ticket_authorizes_it() {
    let script = green_verify_script(
        "alpha::keeps_working: test\n",
        "",
        "alpha::keeps_working: test\nalpha::deleted_test: test\n",
        "",
    );
    let mut harness = verify_harness(script);
    seed_ticket(
        &mut harness,
        "# Ticket\n\nAuthorized test removals:\n- alpha::deleted_test\n",
    );
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "pass");
    assert_eq!(parsed["guard_findings"], serde_json::json!([]));
}

/// MAMBO-3-50 AC2: a test that is still listed but newly `#[ignore]`d at
/// the candidate FAILs the verify stage as an inventory regression, named
/// as newly ignored (not as a deletion).
#[test]
fn verify_guard_fails_a_newly_ignored_test_as_an_inventory_regression() {
    let script = green_verify_script(
        "alpha::keeps_working: test\nalpha::now_flaky: test\n",
        "alpha::now_flaky: test\n",
        "alpha::keeps_working: test\nalpha::now_flaky: test\n",
        "",
    );
    let mut harness = verify_harness(script);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "test-inventory");
    let message = findings[0]["message"].as_str().unwrap();
    assert!(message.contains("alpha::now_flaky"), "{message}");
    assert!(message.contains("newly `#[ignore]`d"), "{message}");
}

/// MAMBO-3-50 AC3 (suppression half): a green candidate whose diff adds
/// `#[allow(dead_code)]` on a changed line FAILs, with the finding naming
/// the exact file and line and the rule that fired.
#[test]
fn verify_guard_fails_a_new_allow_attribute_on_a_changed_line() {
    let fixture = fixture_with(&[]);
    let patch = patch_bundle_with(
        &fixture,
        &[(
            "crates/demo/src/lib.rs",
            "//! Demo.\n#[allow(dead_code)]\nfn helper() {}\n",
        )],
    );
    let mut harness = verify_harness_with(steady_green_script(), fixture, Some(patch));
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "suppression-attribute");
    assert_eq!(findings[0]["path"], "crates/demo/src/lib.rs");
    assert_eq!(findings[0]["line"], 2, "the exact changed line is named");
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("crates/demo/src/lib.rs:2"), "{detail}");
}

/// MAMBO-3-50 AC3 (surface half): editing the verification-profile
/// registry without declaring it FAILs; the SAME patch passes when the
/// ticket's `Deliverable paths:` block declares the file.
#[test]
fn verify_guard_polices_verification_surface_edits_via_declared_deliverables() {
    let surface_patch = |fixture: &Fixture| {
        patch_bundle_with(
            fixture,
            &[("config/verification-profiles.v1.toml", "# edited\n")],
        )
    };

    let fixture_undeclared = fixture_with(&[]);
    let patch = surface_patch(&fixture_undeclared);
    let mut undeclared =
        verify_harness_with(steady_green_script(), fixture_undeclared, Some(patch));
    let report = undeclared.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&undeclared.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "verification-surface");
    assert_eq!(findings[0]["path"], "config/verification-profiles.v1.toml");

    let fixture_declared = fixture_with(&[]);
    let patch = surface_patch(&fixture_declared);
    let mut declared = verify_harness_with(steady_green_script(), fixture_declared, Some(patch));
    seed_ticket(
        &mut declared,
        "# Ticket\n\nDeliverable paths:\n- config/verification-profiles.v1.toml\n",
    );
    let report = declared.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Pass);
}

/// MAMBO-3-50 AC4: a committed stage report whose fenced command output is
/// ellipsized FAILs the transcript-completeness lint; the same report with
/// complete output passes.
#[test]
fn verify_guard_fails_an_ellipsized_committed_report_and_passes_a_complete_one() {
    let elided = "# Report\n\n```text\ntest result: ok\n…\n```\n";
    let fixture_elided = fixture_with(&[]);
    let patch = patch_bundle_with(&fixture_elided, &[("docs/reports/mambo-3-50.md", elided)]);
    let mut failing = verify_harness_with(steady_green_script(), fixture_elided, Some(patch));
    let report = failing.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&failing.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "transcript-completeness");
    assert_eq!(findings[0]["path"], "docs/reports/mambo-3-50.md");

    let complete = "# Report\n\n```text\ntest result: ok. 3 passed; 0 failed\n```\n";
    let fixture_complete = fixture_with(&[]);
    let patch = patch_bundle_with(
        &fixture_complete,
        &[("docs/reports/mambo-3-50.md", complete)],
    );
    let mut passing = verify_harness_with(steady_green_script(), fixture_complete, Some(patch));
    let report = passing.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Pass);
}

/// MAMBO-3-50 AC5 (workflow half): a patch touching a declared `git-repo`
/// fixture that is NOT a real repository and carries a non-40-hex ref
/// produces distinct fixture-validity findings in the verify report.
#[test]
fn verify_guard_fails_an_invalid_declared_fixture_with_distinct_findings() {
    let fixture = fixture_with(&[]);
    let patch = patch_bundle_with(
        &fixture,
        &[
            (
                "crates/demo/tests/fixtures/repo/fixture.toml",
                "kind = \"git-repo\"\nbase_ref = \"abc123\"\n",
            ),
            ("crates/demo/tests/fixtures/repo/data.txt", "not a repo\n"),
        ],
    );
    let mut harness = verify_harness_with(steady_green_script(), fixture, Some(patch));
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    let rules: Vec<&str> = findings
        .iter()
        .map(|finding| finding["rule"].as_str().unwrap())
        .collect();
    assert!(rules.contains(&"fixture-git-repo"), "{rules:?}");
    assert!(rules.contains(&"fixture-ref"), "{rules:?}");
}

/// MAMBO-3-51 AC1: a green-and-clean candidate whose declared mutation
/// scope leaves a surviving mutant FAILS the verify stage, with the
/// survivor enumerated machine-readably — file, line, and mutation — in
/// the report, after the pinned cargo-mutants runs restricted to the
/// declared scope.
#[test]
fn verify_mutation_plane_fails_a_surviving_mutant_with_file_line_and_mutation() {
    let mut harness = mutation_harness(
        &[(2, "")],
        &[
            (
                "crates/.mambo-mutants/0/mutants.out/missed.txt",
                "demo/src/lib.rs:5:9: replace controller -> u32 with 0\n",
            ),
            ("crates/.mambo-mutants/0/mutants.out/timeout.txt", ""),
            ("crates/.mambo-mutants/0/mutants.out/unviable.txt", ""),
        ],
        &mutation_ticket(None),
    );
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    // The pinned version was verified, then exactly one scoped run with
    // the scope's file and function filters and its own output directory.
    {
        let state = harness.supervisor.state.borrow();
        assert_eq!(
            state.started_argv.len(),
            9,
            "7 green starts + probe + scope"
        );
        assert!(state.started_argv[7].contains(&"--version".to_owned()));
        let scope_run = &state.started_argv[8];
        assert!(scope_run.contains(&"mutants".to_owned()));
        assert!(scope_run.contains(&"--file".to_owned()));
        assert!(
            scope_run.contains(&"demo/src/lib.rs".to_owned()),
            "the scope path is relative to the mutation cwd: {scope_run:?}"
        );
        assert!(scope_run.contains(&"--re".to_owned()));
        assert!(scope_run.contains(&"\\bcontroller\\b".to_owned()));
        assert!(scope_run.contains(&".mambo-mutants/0".to_owned()));
    }

    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "fail");
    // Every command stayed green — the surviving mutant is the failure.
    for command in parsed["commands"].as_array().unwrap() {
        assert_eq!(command["verdict"], "pass");
    }
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "mutant-survived");
    assert_eq!(findings[0]["path"], "crates/demo/src/lib.rs");
    assert_eq!(findings[0]["line"], 5);
    let message = findings[0]["message"].as_str().unwrap();
    assert!(
        message.contains("replace controller -> u32 with 0"),
        "{message}"
    );
    // The mutation section enumerates the survivor machine-readably.
    assert_eq!(parsed["mutation"]["status"], "ran");
    assert_eq!(parsed["mutation"]["cargo_mutants_version"], "27.1.0");
    let scope = &parsed["mutation"]["scopes"][0];
    assert_eq!(scope["path"], "crates/demo/src/lib.rs");
    assert_eq!(scope["function"], "controller");
    assert_eq!(scope["outcome"], "survivors");
    assert_eq!(scope["missed"][0]["path"], "demo/src/lib.rs");
    assert_eq!(scope["missed"][0]["line"], 5);
    assert_eq!(
        scope["missed"][0]["description"],
        "demo/src/lib.rs:5:9: replace controller -> u32 with 0"
    );
    // The probe and the scoped run are auditable command runs.
    assert_eq!(parsed["mutation_commands"].as_array().unwrap().len(), 2);
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("mutant-survived"), "{detail}");
}

/// MAMBO-3-51 AC2: the SAME declared scope with no surviving mutants
/// PASSES, with the clean outcome recorded — and timeouts and unviable
/// mutants reported, never silently dropped.
#[test]
fn verify_mutation_plane_passes_a_clean_scope_recording_zero_survivors() {
    let mut harness = mutation_harness(
        &[(3, "")],
        &[
            ("crates/.mambo-mutants/0/mutants.out/missed.txt", ""),
            (
                "crates/.mambo-mutants/0/mutants.out/timeout.txt",
                "demo/src/lib.rs:9:1: replace helper -> bool with true\n",
            ),
            (
                "crates/.mambo-mutants/0/mutants.out/unviable.txt",
                "demo/src/lib.rs:12:1: replace helper -> ! with panic\n",
            ),
        ],
        &mutation_ticket(None),
    );
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "pass");
    assert_eq!(parsed["guard_findings"], serde_json::json!([]));
    assert_eq!(parsed["mutation"]["status"], "ran");
    let scope = &parsed["mutation"]["scopes"][0];
    assert_eq!(scope["outcome"], "clean");
    assert_eq!(scope["missed"], serde_json::json!([]), "zero survivors");
    // Reported, never silently dropped.
    assert_eq!(scope["timeouts"].as_array().unwrap().len(), 1);
    assert_eq!(scope["unviable"].as_array().unwrap().len(), 1);
}

/// MAMBO-3-51 AC4: a declared scope whose run exceeds its declared
/// wall-time bound FAILS the stage with the named `mutation-budget-exceeded`
/// finding — never a partial silent pass.
#[test]
fn verify_mutation_plane_fails_a_scope_exceeding_its_declared_bound() {
    // The step table ends before the scope run: its supervision observes
    // the (artificially low) 1-second bound expiring.
    let mut harness = mutation_harness(
        &[],
        &[],
        &mutation_ticket(Some("wall-time bound: 1s — fixture bound")),
    );
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "fail");
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["rule"], "mutation-budget-exceeded");
    assert_eq!(findings[0]["path"], "crates/demo/src/lib.rs");
    let message = findings[0]["message"].as_str().unwrap();
    assert!(message.contains("1s"), "{message}");
    assert!(message.contains("never a pass"), "{message}");
    // No partial pass is recorded for the interrupted scope.
    let scope = &parsed["mutation"]["scopes"][0];
    assert_eq!(scope["outcome"], "budget-exceeded");
    assert!(scope.get("missed").is_none(), "no partial results");
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("mutation-budget-exceeded"), "{detail}");
}

/// SALSA-3-40 criteria 2 and 4 (gap #52, the SALSA-3-28 replay): a patch
/// modifying `tests/` files with no declarations file fails the test stage
/// BEFORE anything launches, with the publish guard's refusal text — naming
/// each policed path — in the persisted report, routed as a FAIL verdict.
#[test]
fn test_stage_prechecks_declarations_and_refuses_undeclared_test_edits() {
    let tests_files = [
        (
            "crates/model-gateway/tests/facade.rs",
            "fn placeholder() {}\n",
        ),
        (
            "crates/model-gateway/tests/live_codex_conformance.rs",
            "fn placeholder() {}\n",
        ),
        (
            "crates/model-gateway/tests/live_gateway_reachability.rs",
            "fn placeholder() {}\n",
        ),
    ];
    let fixture = fixture_with(&tests_files);
    let modified: Vec<(&str, &str)> = tests_files
        .iter()
        .map(|(name, _)| (*name, "fn modified() {}\n"))
        .collect();
    let patch = patch_bundle_with(&fixture, &modified);
    let mut harness = Harness::with_fixture("test", WorkloadScript::Exit(0), fixture, Some(patch));
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    assert_eq!(report.artifacts.len(), 1);
    assert_eq!(report.artifacts[0].name, "test-report.v2");
    let report_bytes = harness.cas.objects[&report.artifacts[0].digest].clone();
    let parsed: serde_json::Value = serde_json::from_slice(&report_bytes).unwrap();
    assert_eq!(parsed["verdict"], "fail");
    assert_eq!(parsed["commands"], serde_json::json!([]), "no command ran");
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains("guard declaration mismatch"), "{detail}");
    for (name, _) in &tests_files {
        assert!(detail.contains(&format!("{name} [test-path]")), "{detail}");
    }
    assert!(
        detail.contains(".mambo/deletion-declarations.toml"),
        "{detail}"
    );

    // Nothing launched and no test command ran: the refusal is pre-launch.
    let events = harness.event_names();
    assert!(!events.contains(&"sandbox_launch_started"), "{events:?}");
    assert!(!events.contains(&"workload_exec_started"), "{events:?}");
    assert!(harness.supervisor.state.borrow().started_argv.is_empty());
    assert!(harness.sandbox.destroyed, "cleanup still runs");
}

/// SALSA-3-40 criterion 2: an exact declarations file admits the guarded
/// test edit at the pre-check and the test command actually runs.
#[test]
fn test_stage_precheck_admits_exactly_declared_test_edits() {
    let fixture = fixture_with(&[(
        "crates/model-gateway/tests/facade.rs",
        "fn placeholder() {}\n",
    )]);
    let declaration = format!(
        "base = \"{}\"\n\n[[declarations]]\npath = \"crates/model-gateway/tests/facade.rs\"\n\
         categories = [\"test-path\"]\njustification = \"legitimate tests edit\"\n",
        fixture.base
    );
    let patch = patch_bundle_with(
        &fixture,
        &[
            ("crates/model-gateway/tests/facade.rs", "fn modified() {}\n"),
            (".mambo/deletion-declarations.toml", &declaration),
        ],
    );
    let mut harness = Harness::with_fixture("test", WorkloadScript::Exit(0), fixture, Some(patch));
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    let events = harness.event_names();
    assert!(events.contains(&"workload_exec_started"), "{events:?}");
}

/// SALSA-3-40 criterion 2: a patch touching nothing the guard polices needs
/// no declarations file — the pre-check admits it and the tests run.
#[test]
fn test_stage_precheck_admits_unpoliced_changes_without_declarations() {
    let fixture = fixture_with(&[]);
    let patch = patch_bundle_with(&fixture, &[("base.txt", "modified base\n")]);
    let mut harness = Harness::with_fixture("test", WorkloadScript::Exit(0), fixture, Some(patch));
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    let events = harness.event_names();
    assert!(events.contains(&"workload_exec_started"), "{events:?}");
}

/// SALSA-3-40 criterion 1 wiring: when the materialized fix-stage diff
/// touches guard-policed paths, the agent instructions carry the
/// declarations contract naming the exact path and categories.
#[test]
fn fix_stage_instructions_carry_the_declarations_contract_for_policed_diffs() {
    let fixture = fixture_with(&[(
        "crates/model-gateway/tests/facade.rs",
        "fn placeholder() {}\n",
    )]);
    let patch = patch_bundle_with(
        &fixture,
        &[("crates/model-gateway/tests/facade.rs", "fn modified() {}\n")],
    );
    let mut harness = Harness::with_fixture(
        "fix",
        WorkloadScript::CommitAndSucceed,
        fixture,
        Some(patch),
    );
    harness.run().unwrap();

    let state = harness.supervisor.state.borrow();
    let instructions = state.started_argv[0].last().unwrap().clone();
    assert!(
        instructions.contains("## Publication declarations contract"),
        "{instructions}"
    );
    assert!(instructions.contains("`crates/model-gateway/tests/facade.rs` [test-path]"));
    assert!(instructions.contains(".mambo/deletion-declarations.toml"));
    assert!(instructions.contains(&format!("base = \"{}\"", harness.fixture.base)));
}

#[test]
fn passing_test_over_a_dirtied_worktree_fails_closed_without_a_result_tree() {
    // The workload leaves an untracked file outside the runner-owned
    // directories and the tests pass: the committed tree cannot represent
    // the tested filesystem, so no result tree may be digested.
    let mut harness = Harness::new("test", WorkloadScript::TaintAndExitZero);
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Substantive);
    assert!(error.detail.contains("stray.txt"));
    assert!(
        !harness
            .cas
            .media_types
            .contains(&"application/x-tar".to_owned()),
        "no result tree reaches the CAS"
    );
    assert!(harness.sandbox.destroyed, "cleanup still runs");
}

#[cfg(unix)]
#[test]
fn captured_result_tree_is_canonicalized_and_strictly_publishable() {
    // SALSA-3-14 / SALSA-3-06 defect shape: builder output carrying a
    // group-writable (0664) file and a group-writable executable (0775)
    // must be captured as a result tree the publish path's strict
    // validator accepts: 644 for regular files, 755 for executables.
    use stage_runner::archive::{FileMode, validate_archive};

    let mut harness = Harness::new("test", WorkloadScript::CommitModeVariantsAndExitZero);
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Pass);
    assert_eq!(report.artifacts[1].name, "result-tree.v1");
    let archive_bytes = harness.cas.objects[&report.artifacts[1].digest].clone();
    let tree = validate_archive(&archive_bytes)
        .expect("stored result tree passes the strict publish validator");
    let mode_of = |path: &str| {
        tree.files
            .iter()
            .find(|file| file.path == path)
            .unwrap_or_else(|| panic!("{path} missing from result tree"))
            .mode
    };
    assert_eq!(mode_of("notes.md"), FileMode::Regular, "0664 → 644");
    assert_eq!(mode_of("run.sh"), FileMode::Executable, "executable → 755");
}

#[cfg(unix)]
#[test]
fn unpublishable_result_tree_fails_capture_before_any_cas_write() {
    // SALSA-3-14: a deliberately unpublishable tree (a committed symlink)
    // must fail the run at result capture — Substantive, naming the
    // offending path and observed mode — so the request can never
    // converge, and nothing reaches the CAS.
    let mut harness = Harness::new("test", WorkloadScript::CommitSymlinkAndExitZero);
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Substantive);
    assert!(
        error.detail.contains("result tree is unpublishable"),
        "capture-phase classification: {}",
        error.detail
    );
    assert!(
        error.detail.contains("symlink") && error.detail.contains("\"loop-link\""),
        "names the offending entry and path: {}",
        error.detail
    );
    assert!(
        error.detail.contains("mode "),
        "names the observed numeric mode: {}",
        error.detail
    );
    assert!(
        !harness
            .cas
            .media_types
            .contains(&"application/x-tar".to_owned()),
        "no result tree reaches the CAS"
    );
    assert!(harness.sandbox.destroyed, "cleanup still runs");
}

#[test]
fn launch_timeout_starts_no_workload_and_still_finalizes() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.sandbox.launch_behavior = LaunchBehavior::Timeout;
    let error = failure(harness.run().unwrap_err());

    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetWallTimeCap);
    assert!(error.exported.is_empty(), "launch timeout exports nothing");
    assert!(harness.supervisor.state.borrow().started_argv.is_empty());
    assert!(harness.cas.media_types.is_empty());
    assert_eq!(harness.facade.revoked(), 1, "registration revoked");
    assert!(harness.sandbox.destroyed);
    assert_eq!(
        harness.event_names(),
        vec![
            "workspace_provisioned",
            "facade_registered",
            "sandbox_launch_started",
            "sandbox_launch_timeout",
            "sandbox_launch_cleanup_completed",
            "facade_revoked",
            "sandbox_destroyed",
        ]
    );
}

#[test]
fn hung_agent_times_out_with_best_effort_export_and_timeout_primacy() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndHang);
    harness.sandbox.quiesce_behavior = QuiesceBehavior::TimedOut;
    harness.sandbox.fail_destroy = true; // cleanup also fails: timeout stays primary
    let error = failure(harness.run().unwrap_err());

    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetWallTimeCap);
    assert_eq!(error.exported.len(), 1, "best-effort bundle export");
    assert_eq!(error.exported[0].name, "patch.v1");
    assert!(
        error
            .cleanup_errors
            .iter()
            .any(|detail| detail.contains("destroy failed")),
        "cleanup failure attached without displacing the timeout: {:?}",
        error.cleanup_errors
    );
    assert!(
        harness.supervisor.state.borrow().terminated,
        "host exec client terminated and reaped"
    );
    assert_eq!(harness.facade.revoked(), 1);

    let events = harness.event_names();
    assert!(events.contains(&"workload_exec_timeout"));
    assert!(events.contains(&"workload_exec_terminated"));
    assert!(events.contains(&"sandbox_quiesced"));

    // Same deadline charged across launch, workload wait, and quiescence.
    let launch = harness.sandbox.launch_deadline.unwrap();
    assert_eq!(launch, harness.sandbox.quiesce_deadline.unwrap());
    assert_eq!(
        launch,
        harness.supervisor.state.borrow().wait_deadline.unwrap()
    );
}

#[test]
fn hung_test_stage_times_out_with_zero_facade_interactions() {
    let mut harness = Harness::new("test", WorkloadScript::Hang);
    harness.sandbox.quiesce_behavior = QuiesceBehavior::TimedOut;
    let error = failure(harness.run().unwrap_err());

    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetWallTimeCap);
    assert!(
        error.exported.is_empty(),
        "test stages export nothing on timeout"
    );
    assert!(harness.facade.calls.is_empty());
    assert!(harness.supervisor.state.borrow().terminated);
    assert!(harness.sandbox.destroyed);
    assert!(harness.cas.media_types.is_empty());
}

#[test]
fn quiesce_failure_produces_no_artifacts_and_triggers_destruction() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.sandbox.quiesce_behavior = QuiesceBehavior::Fail;
    let error = failure(harness.run().unwrap_err());

    assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);
    assert!(harness.cas.media_types.is_empty(), "no artifact escaped");
    assert_eq!(harness.facade.revoked(), 1);
    assert!(harness.sandbox.destroyed);
}

#[test]
fn export_failure_still_revokes_and_destroys() {
    // Agent exits successfully without committing: export must fail before
    // CAS persistence, and finalization still runs both cleanup steps.
    let mut harness = Harness::new("code", WorkloadScript::Exit(0));
    let error = failure(harness.run().unwrap_err());

    assert_eq!(error.taxonomy, FailureTaxonomy::Substantive);
    assert!(error.detail.contains("no commit beyond the pinned base"));
    assert!(harness.cas.media_types.is_empty());
    assert_eq!(harness.facade.revoked(), 1);
    assert!(harness.sandbox.destroyed);
}

#[test]
fn cleanup_failure_after_cas_success_is_typed_without_invalidating_bytes() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.sandbox.fail_destroy = true;
    let error = harness.run().unwrap_err();

    let ExecutionError::CleanupFailed {
        report,
        cleanup_errors,
    } = error
    else {
        panic!("expected typed cleanup failure, got {error:?}");
    };
    assert_eq!(report.verdict, StageVerdict::Report);
    assert_eq!(report.artifacts.len(), 1);
    // The stored bytes remain valid and addressable.
    assert!(
        harness
            .cas
            .objects
            .contains_key(&report.artifacts[0].digest)
    );
    assert!(
        cleanup_errors
            .iter()
            .any(|detail| detail.contains("destroy"))
    );
}

#[test]
fn budget_refusals_map_to_the_established_taxonomy() {
    // Admission refusal at registration: fail before invocation.
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.facade.refuse = Some(BudgetStop::AdmissionRefused);
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetAdmissionRefused);
    assert!(harness.supervisor.state.borrow().started_argv.is_empty());
    assert!(harness.sandbox.destroyed, "workspace cleaned up");
    assert_eq!(harness.facade.revoked(), 0, "nothing to revoke");

    // Agent stopped by the turn cap: the revocation's budget stop drives
    // the taxonomy when the agent exits non-zero.
    let mut harness = Harness::new("code", WorkloadScript::Exit(1));
    harness.facade.stop = FacadeStop {
        requests_served: 12,
        budget_stop: Some(BudgetStop::TurnCapExceeded),
    };
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetTurnCap);

    // Same exit without a budget stop is substantive.
    let mut harness = Harness::new("code", WorkloadScript::Exit(1));
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Substantive);
}

/// Gap #88 AC1: a review-stage failure whose gateway recorded a budget
/// stop leads with the budget cause and the served-request count; the
/// agent exit and the stderr tail are demoted to labeled trailing
/// context. A failure with no budget stop keeps today's exit-led message.
/// The taxonomy mapping is unchanged in both cases.
#[test]
fn budget_terminal_detail_leads_with_the_stop_cause_and_consumption() {
    let mut harness = Harness::new("review", WorkloadScript::Exit(1));
    harness.facade.stop = FacadeStop {
        requests_served: 12,
        budget_stop: Some(BudgetStop::TurnCapExceeded),
    };
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetTurnCap);
    assert!(
        error
            .detail
            .starts_with("turn cap exceeded after 12 gateway request(s); agent exit 1;"),
        "budget-terminal detail must lead with the stop cause: {}",
        error.detail
    );
    assert!(
        error.detail.contains("stderr tail:"),
        "stderr is demoted, not dropped: {}",
        error.detail
    );

    // The wall-time variant leads with its own cause and consumption.
    let mut harness = Harness::new("review", WorkloadScript::Exit(1));
    harness.facade.stop = FacadeStop {
        requests_served: 3,
        budget_stop: Some(BudgetStop::WallTimeCapExceeded),
    };
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetWallTimeCap);
    assert!(
        error
            .detail
            .starts_with("wall-time cap exceeded after 3 gateway request(s);"),
        "wall-time detail must lead with its cause: {}",
        error.detail
    );

    // A non-budget failure is unchanged: today's exit-led message exactly.
    let mut harness = Harness::new("review", WorkloadScript::Exit(1));
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Substantive);
    assert!(
        error.detail.starts_with("agent exited with 1:"),
        "non-budget failures keep the established message: {}",
        error.detail
    );
}

#[test]
fn revocation_failure_is_cleanup_bearing_but_not_primary() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.facade.fail_revoke = true;
    let error = harness.run().unwrap_err();
    let ExecutionError::CleanupFailed {
        report,
        cleanup_errors,
    } = error
    else {
        panic!("expected typed cleanup failure, got {error:?}");
    };
    assert_eq!(report.verdict, StageVerdict::Report);
    assert!(
        cleanup_errors
            .iter()
            .any(|detail| detail.contains("revocation failed"))
    );
    assert!(harness.sandbox.destroyed, "destroy still attempted");
}

#[test]
fn validation_failures_happen_before_any_lifecycle_work() {
    // Wrong digest shape.
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness
        .inputs
        .insert("ticket".to_owned(), "ticket.v1".to_owned());
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);
    assert!(harness.event_names().is_empty(), "no lifecycle started");
    assert!(harness.facade.calls.is_empty());

    // Missing required input.
    let mut harness = Harness::new("test", WorkloadScript::Exit(0));
    harness.inputs.remove("test-command");
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);

    // Malformed test command fails closed before provisioning.
    let mut harness = Harness::new("test", WorkloadScript::Exit(0));
    let digest = harness
        .cas
        .seed(br#"{"argv": ["sh", "-c", "evil"], "cwd": "../.."}"#);
    harness.inputs.insert("test-command".to_owned(), digest);
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Format);
    assert!(harness.event_names().is_empty());
}

// SALSA-2-21 fail-closed: a probabilistic stage without a configured
// gateway hostname refuses before any provisioning — it must not launch an
// agent that can never reach the model gateway. The deterministic test
// stage needs no gateway host.
#[test]
fn probabilistic_stage_without_a_gateway_host_fails_closed_before_provisioning() {
    for missing in [None, Some(String::new()), Some("  ".to_owned())] {
        let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
        harness.gateway_sandbox_host = missing;
        let error = failure(harness.run().unwrap_err());
        assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);
        assert!(error.detail.contains("gateway_sandbox_host"));
        assert!(harness.event_names().is_empty(), "no lifecycle started");
        assert!(harness.facade.calls.is_empty());
    }

    let mut harness = Harness::new("test", WorkloadScript::Exit(0));
    harness.gateway_sandbox_host = None;
    harness.run().expect("deterministic stage needs no gateway");
}

// SALSA-2-21 AC5: the facade's buffered events are drained at revocation
// and surface as named execution events, in order, before facade_revoked.
#[test]
fn drained_facade_events_surface_in_order_before_facade_revoked() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.facade.events = vec![
        FacadeEvent::WireProfileSelected {
            registration_id: "registration-1".to_owned(),
            profile: "responses.v1",
        },
        FacadeEvent::TokenizerCounted {
            registration_id: "registration-1".to_owned(),
            actual_input_tokens: 321,
        },
        FacadeEvent::TransportRetry {
            registration_id: "registration-1".to_owned(),
            attempt: 1,
        },
    ];
    harness.facade.stop = FacadeStop {
        requests_served: 2,
        budget_stop: Some(BudgetStop::TurnCapExceeded),
    };
    harness.run().unwrap();

    let names = harness.event_names();
    let wire = names
        .iter()
        .position(|name| *name == "codex_wire_profile_selected")
        .expect("wire profile event surfaced");
    assert_eq!(names[wire + 1], "tokenizer_counted");
    assert_eq!(names[wire + 2], "provider_transport_retry");
    assert_eq!(names[wire + 3], "facade_revoked");
    assert!(
        harness.events.0.contains(&ExecutionEvent::FacadeRevoked {
            requests_served: 2,
            budget_stop: Some("TurnCapExceeded".to_owned()),
        }),
        "revocation carries served count and budget-stop status"
    );
    assert!(
        harness
            .events
            .0
            .contains(&ExecutionEvent::FacadeTokenizerCounted {
                actual_input_tokens: 321,
            })
    );
}

// ---------------------------------------------------------------------------
// SALSA-3-42: live transcript capture through the shipping stage lifecycle
// ---------------------------------------------------------------------------

/// AC2 through the full runner: a probabilistic stage streams its agent
/// stdout into the transcript store with every credential redacted — the
/// facade bearer token never persists, the mask does — while the raw
/// evidence-path bytes stay byte-identical.
#[test]
fn probabilistic_stage_streams_redacted_transcript_chunks() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let stdout: Vec<u8> = (0..80)
        .map(|n| format!("line {n}: auth fake-bearer-token-value used\n"))
        .collect::<String>()
        .into_bytes();
    harness.supervisor.agent_stdout = stdout.clone();

    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);

    // Only the probabilistic stage opened a sink.
    assert_eq!(harness.transcripts.opened_stages, vec!["code".to_owned()]);

    let chunks = harness.transcripts.chunks.lock().unwrap().clone();
    assert!(!chunks.is_empty(), "transcript chunks persisted");
    // Monotonic, gapless sequence from zero.
    for (index, (seq, _)) in chunks.iter().enumerate() {
        assert_eq!(*seq, i64::try_from(index).unwrap());
    }
    let joined = chunks
        .iter()
        .map(|(_, content)| content.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !joined.contains("fake-bearer-token-value"),
        "the facade token must never persist"
    );
    assert!(joined.contains(REDACTION_MASK), "redaction mask persisted");
    assert!(
        joined.contains("line 79:"),
        "the tail reaches the last line"
    );

    // The evidence path saw the raw, unredacted bytes unchanged.
    assert_eq!(
        harness.supervisor.state.borrow().drained_stdout,
        Some(stdout)
    );
    assert!(!harness.event_names().contains(&"transcript_write_degraded"));
}

/// AC3: a workload louder than the 8 MiB cap gets truncated with an
/// explicit terminal marker; the stage itself and the raw evidence bytes
/// are unaffected.
#[test]
fn transcript_cap_truncates_with_marker_and_stage_is_unaffected() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let line = format!("{}\n", "x".repeat(199));
    let stdout: Vec<u8> = line
        .repeat(TRANSCRIPT_CAP_BYTES / line.len() + 64)
        .into_bytes();
    assert!(stdout.len() > TRANSCRIPT_CAP_BYTES, "fixture exceeds cap");
    harness.supervisor.agent_stdout = stdout.clone();

    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);

    let chunks = harness.transcripts.chunks.lock().unwrap().clone();
    let (_, terminal) = chunks.last().expect("chunks persisted");
    assert_eq!(terminal, TRUNCATION_MARKER, "explicit truncation marker");
    let persisted: usize = chunks[..chunks.len() - 1]
        .iter()
        .map(|(_, content)| content.len() + 1)
        .sum();
    assert!(
        persisted <= TRANSCRIPT_CAP_BYTES,
        "persisted transcript bytes stay within the cap"
    );
    // Truncation is a bound, not a failure: no degradation event, and the
    // evidence path still carries every raw byte.
    assert!(!harness.event_names().contains(&"transcript_write_degraded"));
    assert_eq!(
        harness.supervisor.state.borrow().drained_stdout,
        Some(stdout)
    );
}

/// AC4: every transcript write failing does not fail, block, or alter the
/// stage — the run completes normally, the degradation is a span event,
/// and the evidence-path bytes are untouched.
#[test]
fn transcript_write_failures_never_fail_the_stage() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.transcripts.fail_appends = true;
    let stdout = b"agent progress line one\nagent progress line two\n".to_vec();
    harness.supervisor.agent_stdout = stdout.clone();

    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report, "stage unaffected");

    assert!(harness.transcripts.chunks.lock().unwrap().is_empty());
    assert!(
        harness.event_names().contains(&"transcript_write_degraded"),
        "degradation surfaces as an observability event"
    );
    assert_eq!(
        harness.supervisor.state.borrow().drained_stdout,
        Some(stdout),
        "evidence path is byte-identical despite persistence failure"
    );
}

/// Deterministic stages never open a transcript sink: capture is scoped
/// to probabilistic stages by contract.
#[test]
fn deterministic_test_stage_never_opens_a_transcript() {
    let mut harness = Harness::new("test", WorkloadScript::Exit(0));
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Pass);
    assert!(harness.transcripts.opened_stages.is_empty());
    assert!(harness.transcripts.chunks.lock().unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// MAMBO-6-04: budget-stop checkpoints and resume-over-checkpoint
// ---------------------------------------------------------------------------

/// MAMBO-6-04 AC1 + AC2: a budget stop over a dirty workspace leaves one
/// explicitly-marked checkpoint commit on a `checkpoint/<request-id>`
/// branch in the source repository — never on `main` — the escalation
/// detail carries the checkpoint sha and branch in the parseable note
/// grammar, and no artifact or CAS record derives from the checkpoint.
#[test]
fn budget_stop_with_dirty_workspace_leaves_a_marked_checkpoint() {
    let mut harness = Harness::new("code", WorkloadScript::TaintAndFail);
    harness.facade.stop = FacadeStop {
        requests_served: 7,
        budget_stop: Some(BudgetStop::TurnCapExceeded),
    };
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetTurnCap);

    // AC2: the escalation detail carries the machine-parseable note.
    let found = parse_checkpoint_note(&error.detail).expect("detail carries the checkpoint note");
    let expected_branch = checkpoint::checkpoint_branch(&harness.contract.request_id.to_string());
    assert_eq!(found.branch, expected_branch);

    // AC1: the branch tip in the SOURCE repository is the checkpoint, and
    // its subject carries the unambiguous marker prefix.
    let repo = &harness.fixture.repo;
    let tip = git_out(
        repo,
        &["rev-parse", &format!("refs/heads/{expected_branch}")],
    );
    assert_eq!(tip, found.sha);
    let subject = git_out(repo, &["log", "-1", "--format=%s", &found.sha]);
    assert!(
        subject.starts_with("checkpoint(code): budget stop"),
        "marked subject: {subject}"
    );
    let wip = git_out(repo, &["show", &format!("{}:wip.txt", found.sha)]);
    assert_eq!(wip, "half-finished work");

    // Never on main: the default branch is untouched.
    assert_eq!(
        git_out(repo, &["rev-parse", "refs/heads/main"]),
        harness.fixture.base
    );

    // No artifact, verdict, or evidence record derives from the
    // checkpoint: nothing was exported and nothing reached the CAS.
    assert!(error.exported.is_empty(), "no export from a budget exit");
    assert!(harness.cas.media_types.is_empty(), "no CAS writes");
    assert!(harness.event_names().contains(&"checkpoint_committed"));
    assert!(harness.sandbox.destroyed, "cleanup unchanged");
}

/// MAMBO-6-04 AC5: a clean-workspace budget stop produces no checkpoint
/// commit, no checkpoint branch, and the escalation says so explicitly.
#[test]
fn clean_workspace_budget_stop_checkpoints_nothing_and_says_so() {
    let mut harness = Harness::new("code", WorkloadScript::Exit(1));
    harness.facade.stop = FacadeStop {
        requests_served: 2,
        budget_stop: Some(BudgetStop::MidStageInputCostExceedsRemaining),
    };
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetMidStageRefused);
    assert!(
        error.detail.contains(checkpoint::NO_CHECKPOINT_NOTE),
        "escalation states the no-checkpoint disposition: {}",
        error.detail
    );
    assert_eq!(parse_checkpoint_note(&error.detail), None);
    assert_eq!(
        git_out(&harness.fixture.repo, &["branch", "--list", "checkpoint/*"]),
        "",
        "no checkpoint branch appears in the source repository"
    );
    assert!(!harness.event_names().contains(&"checkpoint_committed"));
}

/// The same disposition holds for a non-budget failure: a substantive
/// agent exit must never checkpoint (the take is impeached, not stopped
/// by budget), so no note and no branch appear.
#[test]
fn substantive_failures_never_checkpoint() {
    let mut harness = Harness::new("code", WorkloadScript::TaintAndFail);
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Substantive);
    assert!(!error.detail.contains("checkpoint"), "{}", error.detail);
    assert_eq!(
        git_out(&harness.fixture.repo, &["branch", "--list", "checkpoint/*"]),
        ""
    );
}

/// A wall-clock budget timeout checkpoints committed-but-unexported work
/// AFTER the best-effort salvage export, so the salvage bundle never
/// contains the checkpoint commit (MAMBO-6-04 §2.1: nothing attested
/// derives from a checkpoint).
#[test]
fn wall_time_budget_stop_checkpoints_after_the_salvage_export() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndHang);
    harness.sandbox.quiesce_behavior = QuiesceBehavior::TimedOut;
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::BudgetWallTimeCap);

    // Salvage export still happens and carries ONLY the agent commit.
    assert_eq!(error.exported.len(), 1, "best-effort bundle export");
    let bundle = harness.cas.objects[&error.exported[0].digest].clone();
    let header = stage_runner::gitops::parse_bundle_header(&bundle).unwrap();
    let salvage_head = header.head().unwrap();
    let found = parse_checkpoint_note(&error.detail).expect("timeout detail carries the note");
    assert_ne!(
        found.sha, salvage_head,
        "the checkpoint commit sits on top of the salvaged head, never inside it"
    );
    let subject = git_out(
        &harness.fixture.repo,
        &["log", "-1", "--format=%s", &found.sha],
    );
    assert!(subject.starts_with("checkpoint(code): budget stop"));
    // The checkpoint's parent is the salvaged agent commit: committed
    // work is carried forward even when the worktree itself was clean.
    let parent = git_out(
        &harness.fixture.repo,
        &["rev-parse", &format!("{}^", found.sha)],
    );
    assert_eq!(parent, salvage_head);
}

/// MAMBO-6-04 AC3: the code stage of a budget re-arm retry materializes
/// its workspace over the dead take's checkpoint — the prior WIP file is
/// present and rides into the exported patch — and the agent instructions
/// state the resume with the original goal unchanged.
#[test]
fn budget_rearm_retry_resumes_the_code_stage_over_the_checkpoint() {
    // First take: budget-dies with uncommitted WIP; checkpoint preserved.
    let mut first = Harness::new("code", WorkloadScript::TaintAndFail);
    first.facade.stop = FacadeStop {
        requests_served: 3,
        budget_stop: Some(BudgetStop::TurnCapExceeded),
    };
    let error = failure(first.run().unwrap_err());
    let found = parse_checkpoint_note(&error.detail).expect("checkpoint recorded");

    // Retried take over the same source repository, told to resume.
    let fixture = first.fixture;
    let mut second = Harness::with_fixture("code", WorkloadScript::CommitAndSucceed, fixture, None);
    second.resume_checkpoint = Some(found.sha.clone());
    let report = second.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);
    assert!(second.event_names().contains(&"checkpoint_resumed"));

    // The stage is told, in its prompt inputs, that it resumes over its
    // own prior work-in-progress (the instructions ride the exec argv).
    let argv = second.supervisor.state.borrow().started_argv[0].join(" ");
    assert!(argv.contains("Resuming over your own prior work-in-progress"));
    assert!(argv.contains(&found.sha));
    assert!(argv.contains("original goal is unchanged"));

    // The exported patch bundle rides over the checkpoint: materializing
    // it onto a fresh pinned-base clone yields the sentinel WIP file, the
    // marked checkpoint commit in history, and the new agent commit.
    let patch = report
        .artifacts
        .iter()
        .find(|artifact| artifact.name == "patch.v1")
        .expect("patch exported");
    let bundle = second.cas.objects[&patch.digest].clone();
    let verify = second.fixture.root.join("resume-verify");
    let output = Command::new("git")
        .args([
            "clone",
            "--quiet",
            second.fixture.repo.to_str().unwrap(),
            verify.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    git_in(
        &verify,
        &["checkout", "--quiet", "--detach", &second.fixture.base],
    );
    let head =
        stage_runner::gitops::materialize_patch(&verify, &second.fixture.base, &bundle).unwrap();
    assert_eq!(head, report.head.clone().unwrap());
    assert_eq!(
        git_out(&verify, &["show", "HEAD:wip.txt"]),
        "half-finished work",
        "the dead take's WIP survives into the resumed take's output"
    );
    let log = git_out(
        &verify,
        &[
            "log",
            "--format=%s",
            &format!("{}..HEAD", second.fixture.base),
        ],
    );
    assert!(log.contains("checkpoint(code): budget stop"));
    assert!(log.contains("agent commit"));
}

/// MAMBO-6-04 AC4: a missing or unreachable checkpoint falls back to
/// today's fresh-base behavior with an operator-visible fallback event;
/// the stage itself succeeds untouched and gets no resume note.
#[test]
fn unreachable_checkpoint_falls_back_to_the_fresh_base_visibly() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.resume_checkpoint = Some("a".repeat(40));
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);

    let events = harness.event_names();
    assert!(events.contains(&"checkpoint_resume_fallback"));
    assert!(!events.contains(&"checkpoint_resumed"));
    assert!(
        harness.events.0.iter().any(|event| matches!(
            event,
            ExecutionEvent::CheckpointResumeFallback { detail }
                if detail.contains("resuming from the fresh pinned base")
        )),
        "fallback carries an operator-legible diagnostic"
    );
    let argv = harness.supervisor.state.borrow().started_argv[0].join(" ");
    assert!(
        !argv.contains("Resuming over"),
        "no resume note on fallback"
    );
}

/// A resume checkpoint on any stage but code fails closed at validation,
/// before any lifecycle work.
#[test]
fn resume_checkpoint_applies_only_to_the_code_stage() {
    let mut harness = Harness::new("review", WorkloadScript::ReviewAndSucceed);
    harness.resume_checkpoint = Some("a".repeat(40));
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);
    assert!(error.detail.contains("only to the code stage"));
    assert!(harness.event_names().is_empty(), "no lifecycle started");

    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.resume_checkpoint = Some("not-a-sha".to_owned());
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);
    assert!(error.detail.contains("not a full commit id"));
}

/// MAMBO-6-04 AC6: a source repository bearing a checkpoint branch is a
/// plain repository to every other subsystem. The deterministic test
/// stage — whose result tree is the publication input — produces
/// byte-identical artifacts before and after a real budget-stop
/// checkpoint lands in the source repository.
#[test]
fn checkpoint_bearing_branches_are_plain_branches_to_other_subsystems() {
    let fixture = fixture();
    let patch = patch_bundle(&fixture);

    // Baseline: test stage over the pristine source repository.
    let mut before = Harness::with_fixture(
        "test",
        WorkloadScript::Exit(0),
        fixture,
        Some(patch.clone()),
    );
    let report_before = before.run().unwrap();
    assert_eq!(report_before.verdict, StageVerdict::Pass);

    // Land a REAL checkpoint via the production path: a code take dies on
    // budget with WIP, checkpointing onto a branch in the same repo.
    let fixture = before.fixture;
    let mut dying = Harness::with_fixture("code", WorkloadScript::TaintAndFail, fixture, None);
    dying.facade.stop = FacadeStop {
        requests_served: 1,
        budget_stop: Some(BudgetStop::TurnCapExceeded),
    };
    let error = failure(dying.run().unwrap_err());
    parse_checkpoint_note(&error.detail).expect("checkpoint landed");

    // Same test stage, same patch, checkpoint branch now present: every
    // artifact digest is byte-identical.
    let fixture = dying.fixture;
    let mut after = Harness::with_fixture("test", WorkloadScript::Exit(0), fixture, Some(patch));
    let report_after = after.run().unwrap();
    assert_eq!(report_after.verdict, StageVerdict::Pass);
    assert_eq!(
        report_before.artifacts, report_after.artifacts,
        "publication inputs are byte-identical over a checkpoint-bearing repository"
    );
    assert_eq!(report_before.head, report_after.head);
}

/// MAMBO-3-52 criteria 1 and 2: a re-armed code stage handed the rejected
/// take's review-findings digests materializes each artifact verbatim
/// under `.mambo-stage-input/prior-take-findings/` — one file per review
/// round, in the rejected take's stage order, bytes exactly matching the
/// sealed artifacts — before the agent launches, and the agent
/// instructions frame them as advisory findings from a discarded prior
/// attempt.
#[test]
fn rearmed_code_stage_materializes_forwarded_prior_take_findings() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let round_one: &[u8] = br#"{"verdict": "HOLD", "findings": [{"id": 1}]}"#;
    let round_two: &[u8] = br#"{"verdict": "HOLD", "findings": [{"id": 2}]}"#;
    let first = harness.cas.seed(round_one);
    let second = harness.cas.seed(round_two);
    harness.prior_take_findings = vec![first, second];
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);

    let state = harness.supervisor.state.borrow();
    assert_eq!(
        state
            .observed_prior_findings
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["01.json", "02.json"],
        "one file per review round, in the rejected take's stage order"
    );
    assert_eq!(state.observed_prior_findings["01.json"], round_one);
    assert_eq!(state.observed_prior_findings["02.json"], round_two);

    let argv = state.started_argv[0].join(" ");
    assert!(argv.contains("## Review findings from a previous rejected attempt (advisory)"));
    assert!(argv.contains("/workspace/.mambo-stage-input/prior-take-findings/01.json"));
    assert!(argv.contains("/workspace/.mambo-stage-input/prior-take-findings/02.json"));
    assert!(argv.contains("do not repeat the mistakes"));
    assert!(argv.contains("advisory context only"));
}

/// MAMBO-3-52 criterion 4: with nothing forwarded (the rejected take
/// sealed no review stages) the re-armed code stage runs exactly as a
/// fresh take — no findings directory, no advisory section, no failure.
#[test]
fn code_stage_without_forwarded_findings_runs_as_a_fresh_take() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.prior_take_findings = Vec::new();
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Report);
    let state = harness.supervisor.state.borrow();
    assert!(state.observed_prior_findings.is_empty());
    let argv = state.started_argv[0].join(" ");
    assert!(!argv.contains("previous rejected attempt"));
    assert!(!argv.contains("prior-take-findings"));
}

/// MAMBO-3-52: forwarded findings on any stage but code — or a digest
/// that is not content addressed — fail closed at validation, before any
/// lifecycle work.
#[test]
fn prior_take_findings_apply_only_to_the_code_stage() {
    let mut harness = Harness::new("review", WorkloadScript::ReviewAndSucceed);
    let digest = harness.cas.seed(br#"{"verdict": "HOLD", "findings": []}"#);
    harness.prior_take_findings = vec![digest];
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);
    assert!(error.detail.contains("only to the code stage"));
    assert!(harness.event_names().is_empty(), "no lifecycle started");

    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.prior_take_findings = vec!["not-a-digest".to_owned()];
    let error = failure(harness.run().unwrap_err());
    assert_eq!(error.taxonomy, FailureTaxonomy::Tooling);
    assert!(error.detail.contains("not content addressed"));
}

// ---------------------------------------------------------------------------
// MAMBO-3-55: harness-spec first planning
// ---------------------------------------------------------------------------

/// The shipped spec file: one failing test and one helper, in the dialect
/// the activation guard reads.
const SPEC_SOURCE: &str = "\
//! Shipped harness spec.\n\
\n\
#[test]\n\
fn widget_rejects_a_negative_size() {\n\
    assert_eq!(demo::widget(-1), None);\n\
}\n";

const SPEC_PATH: &str = "crates/demo/tests/spec_widget.rs";

/// Canonical `harness-spec.v1` bytes shipping `files`.
fn spec_artifact(files: &[(&str, &str)]) -> Vec<u8> {
    let specs: Vec<harness_spec::SpecFile> = files
        .iter()
        .map(|(path, content)| harness_spec::SpecFile {
            path: (*path).to_owned(),
            content: (*content).to_owned(),
        })
        .collect();
    harness_spec::to_artifact_bytes(&specs)
}

/// A ticket declaring the shipped spec inside its deliverable paths.
fn spec_ticket() -> String {
    format!("# Ticket\n\nDeliverable paths:\n- {SPEC_PATH}\n\nHarness spec:\n- {SPEC_PATH}\n")
}

/// MAMBO-3-55 AC1: the code stage materializes a planning-shipped harness
/// spec into the builder's workspace VERBATIM at its declared path — and
/// keeps a byte-identical read-only copy under the stage input dir —
/// before the agent's first token, recording the paths as an event.
#[test]
fn code_stage_materializes_a_shipped_harness_spec_before_the_agent_starts() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let digest = harness
        .cas
        .seed(&spec_artifact(&[(SPEC_PATH, SPEC_SOURCE)]));
    harness.inputs.insert("harness-spec".to_owned(), digest);

    harness.run().unwrap();

    let state = harness.supervisor.state.borrow();
    let workspace_copy = state
        .observed_workspace
        .get(SPEC_PATH)
        .expect("the spec is in the workspace at its declared path");
    assert_eq!(
        workspace_copy.as_slice(),
        SPEC_SOURCE.as_bytes(),
        "materialized verbatim"
    );
    let input_copy = state
        .observed_workspace
        .get(&format!(".mambo-stage-input/harness-spec/{SPEC_PATH}"))
        .expect("the spec is also a read-only stage input");
    assert_eq!(input_copy.as_slice(), SPEC_SOURCE.as_bytes());
    // Both copies carry exactly the artifact's content address.
    let expected = sha256_artifact_ref(SPEC_SOURCE.as_bytes());
    assert_eq!(sha256_artifact_ref(workspace_copy), expected);
    assert_eq!(sha256_artifact_ref(input_copy), expected);
    drop(state);

    assert!(
        harness.event_names().contains(&"harness_spec_materialized"),
        "{:?}",
        harness.event_names()
    );
}

/// MAMBO-3-55 AC3: a ticket with no harness spec runs exactly as before —
/// no spec event, no spec input directory, and an unchanged event
/// sequence. Adoption is ratcheted, never retroactive.
#[test]
fn a_code_stage_without_a_harness_spec_is_bit_identical_to_pre_spec_runs() {
    let mut baseline = Harness::new("code", WorkloadScript::CommitAndSucceed);
    baseline.run().unwrap();
    let baseline_events = baseline.event_names();

    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.run().unwrap();

    assert_eq!(harness.event_names(), baseline_events);
    assert!(!harness.event_names().contains(&"harness_spec_materialized"));
    let state = harness.supervisor.state.borrow();
    assert!(
        !state
            .observed_workspace
            .keys()
            .any(|path| path.contains("harness-spec")),
        "no spec directory exists"
    );
}

/// MAMBO-3-55: a harness spec is accepted only where it is acted on. A
/// review stage handed one fails closed at validation rather than
/// silently ignoring a shipped contract.
#[test]
fn a_harness_spec_applies_only_to_the_code_and_verify_stages() {
    let mut harness = Harness::new("review", WorkloadScript::ReviewAndSucceed);
    let digest = harness
        .cas
        .seed(&spec_artifact(&[(SPEC_PATH, SPEC_SOURCE)]));
    harness.inputs.insert("harness-spec".to_owned(), digest);

    let detail = failure(harness.run().unwrap_err());
    assert_eq!(detail.taxonomy, FailureTaxonomy::Tooling);
    assert!(
        detail.detail.contains("code and verify stages"),
        "{}",
        detail.detail
    );
    assert!(harness.event_names().is_empty(), "no lifecycle started");
}

/// A verify harness whose candidate commits `spec_content` at the spec
/// path and whose stage receives the pristine shipped artifact.
fn harness_spec_verify_harness(spec_content: &str, script: WorkloadScript) -> Harness {
    let fixture = fixture();
    let patch = patch_bundle_with(&fixture, &[(SPEC_PATH, spec_content)]);
    let mut harness = verify_harness_with(script, fixture, Some(patch));
    let digest = harness
        .cas
        .seed(&spec_artifact(&[(SPEC_PATH, SPEC_SOURCE)]));
    harness.inputs.insert("harness-spec".to_owned(), digest);
    seed_ticket(&mut harness, &spec_ticket());
    harness
}

/// A listing script whose candidate runs the shipped spec test actively.
fn spec_active_script() -> WorkloadScript {
    green_verify_script(
        "spec_widget::widget_rejects_a_negative_size: test\n",
        "",
        "",
        "",
    )
}

/// MAMBO-3-55 AC5 (positive): a candidate that keeps the shipped spec
/// byte-for-byte and makes its test pass — the builder-equivalent
/// outcome — passes the verify stage with no findings.
#[test]
fn verify_passes_a_candidate_that_honors_the_shipped_harness_spec() {
    let mut harness = harness_spec_verify_harness(SPEC_SOURCE, spec_active_script());
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "pass");
    assert_eq!(parsed["guard_findings"], serde_json::json!([]));
}

/// MAMBO-3-55 AC5 (tamper): the same green candidate FAILs verify when it
/// edited the shipped spec file, with the finding naming the exact file
/// and the `harness-spec` rule.
#[test]
fn verify_fails_a_candidate_that_edited_the_shipped_harness_spec() {
    let weakened = SPEC_SOURCE.replace("assert_eq!(demo::widget(-1), None);", "assert!(true);");
    let mut harness = harness_spec_verify_harness(&weakened, spec_active_script());
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    // Every verification command was green: the spec guard is the failure.
    for command in parsed["commands"].as_array().unwrap() {
        assert_eq!(command["verdict"], "pass");
    }
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["rule"], "harness-spec");
    assert_eq!(findings[0]["path"], SPEC_PATH);
    let message = findings[0]["message"].as_str().unwrap();
    assert!(message.contains("was modified"), "{message}");
    assert!(
        message.contains("the shipped spec is the contract"),
        "{message}"
    );
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains(SPEC_PATH), "{detail}");
}

/// MAMBO-3-55 AC5 (deletion): dropping the shipped spec file entirely
/// FAILs verify naming the missing file — a green suite that no longer
/// contains the contract is not a pass.
#[test]
fn verify_fails_a_candidate_that_deleted_the_shipped_harness_spec() {
    let fixture = fixture();
    let patch = patch_bundle_with(&fixture, &[("unrelated.txt", "work\n")]);
    let mut harness = verify_harness_with(steady_green_script(), fixture, Some(patch));
    let digest = harness
        .cas
        .seed(&spec_artifact(&[(SPEC_PATH, SPEC_SOURCE)]));
    harness.inputs.insert("harness-spec".to_owned(), digest);
    seed_ticket(&mut harness, &spec_ticket());

    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    let spec_findings: Vec<&serde_json::Value> = findings
        .iter()
        .filter(|finding| finding["rule"] == "harness-spec")
        .collect();
    assert!(
        spec_findings
            .iter()
            .any(|finding| finding["path"] == SPEC_PATH
                && finding["message"]
                    .as_str()
                    .unwrap()
                    .contains("missing from the candidate")),
        "{findings:?}"
    );
}

/// MAMBO-3-55 AC5 (disabled): a byte-identical spec whose test the
/// candidate `#[ignore]`s FAILs verify — the spec guard checks activation,
/// not just bytes, so silencing the contract is caught even though the
/// test has no base-side history for the inventory guard to compare.
#[test]
fn verify_fails_a_candidate_that_ignored_the_shipped_harness_spec_test() {
    let script = green_verify_script(
        "spec_widget::widget_rejects_a_negative_size: test\n",
        "spec_widget::widget_rejects_a_negative_size: test\n",
        "",
        "",
    );
    let mut harness = harness_spec_verify_harness(SPEC_SOURCE, script);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["rule"], "harness-spec");
    assert_eq!(findings[0]["path"], SPEC_PATH);
    let message = findings[0]["message"].as_str().unwrap();
    assert!(
        message.contains("widget_rejects_a_negative_size"),
        "{message}"
    );
    assert!(message.contains("`#[ignore]`d"), "{message}");
}

/// MAMBO-3-55 AC5 (cfg-excluded): the spec file is intact and not ignored,
/// but its test never reaches the harness (a `cfg` exclusion, an
/// unregistered module, a removed target). That FAILs verify too, named
/// distinctly from the ignore case.
#[test]
fn verify_fails_a_candidate_whose_shipped_spec_test_never_reaches_the_harness() {
    let mut harness = harness_spec_verify_harness(SPEC_SOURCE, steady_green_script());
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["rule"], "harness-spec");
    let message = findings[0]["message"].as_str().unwrap();
    assert!(
        message.contains("absent from the candidate's test inventory"),
        "{message}"
    );
}

/// MAMBO-3-55 AC2: the ticket's `Harness spec:` declaration and the
/// shipped artifact must agree. A ticket that declares a spec no artifact
/// shipped FAILs verify rather than quietly enforcing nothing.
#[test]
fn verify_fails_a_declared_harness_spec_that_never_shipped() {
    let mut harness = verify_harness(steady_green_script());
    seed_ticket(&mut harness, &spec_ticket());

    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    let findings = parsed["guard_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["rule"], "harness-spec");
    assert_eq!(findings[0]["path"], SPEC_PATH);
    let message = findings[0]["message"].as_str().unwrap();
    assert!(
        message.contains("no `harness-spec.v1` artifact"),
        "{message}"
    );
}

/// MAMBO-3-55: a malformed `harness-spec.v1` artifact is refused as a
/// FORMAT failure before any workspace is provisioned — a spec that
/// cannot be parsed never reaches a builder.
#[test]
fn a_malformed_harness_spec_artifact_fails_closed_before_provisioning() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let digest = harness
        .cas
        .seed(br#"{"schema_version": "harness-spec.v1", "files": []}"#);
    harness.inputs.insert("harness-spec".to_owned(), digest);

    let detail = failure(harness.run().unwrap_err());
    assert_eq!(detail.taxonomy, FailureTaxonomy::Format);
    assert!(harness.event_names().is_empty(), "no lifecycle started");
}

// ---------------------------------------------------------------------------
// MAMBO-3-58: skeleton-first code stage
// ---------------------------------------------------------------------------

/// The pilot ticket's shipped skeleton: module layout, a type, and two
/// signatures with `todo!()` bodies — the architecture, decided at
/// planning time.
const SKELETON_SOURCE: &str = "\
//! Shipped skeleton: the widget builder's architecture.\n\
\n\
/// The builder's product.\n\
pub struct Widget {\n\
    size: u8,\n\
}\n\
\n\
pub fn build(size: u8) -> Widget {\n\
    todo!()\n\
}\n\
\n\
pub fn render(widget: &Widget) -> String {\n\
    todo!()\n\
}\n";

/// The builder's candidate: every body filled, a private helper and a
/// private field added, one signature reflowed. Nothing public moved.
const SKELETON_FILLED: &str = "\
//! The widget builder.\n\
\n\
/// The builder's product.\n\
pub struct Widget {\n\
    size: u8,\n\
    label: String,\n\
}\n\
\n\
fn label_for(size: u8) -> String {\n\
    format!(\"widget-{size}\")\n\
}\n\
\n\
pub fn build(\n\
    size: u8,\n\
) -> Widget {\n\
    Widget { size, label: label_for(size) }\n\
}\n\
\n\
pub fn render(widget: &Widget) -> String {\n\
    widget.label.clone()\n\
}\n";

const SKELETON_PATH: &str = "crates/demo/src/widget.rs";

/// Canonical `skeleton.v1` bytes shipping `files`.
fn skeleton_artifact(files: &[(&str, &str)]) -> Vec<u8> {
    let shipped: Vec<skeleton::SkeletonFile> = files
        .iter()
        .map(|(path, content)| skeleton::SkeletonFile {
            path: (*path).to_owned(),
            content: (*content).to_owned(),
        })
        .collect();
    skeleton::to_artifact_bytes(&shipped)
}

/// The pilot ticket, optionally carrying authorized skeleton changes.
fn skeleton_ticket(authorized: &[&str]) -> String {
    let mut ticket = format!("# Ticket\n\nDeliverable paths:\n- {SKELETON_PATH}\n");
    if !authorized.is_empty() {
        ticket.push_str("\nAuthorized skeleton changes:\n");
        for entry in authorized {
            ticket.push_str(&format!("- {entry}\n"));
        }
    }
    ticket
}

/// A verify harness whose candidate commits `candidate` at the skeleton
/// path and whose stage receives the pristine shipped skeleton.
fn skeleton_verify_harness(candidate: &str, authorized: &[&str]) -> Harness {
    let fixture = fixture();
    let patch = patch_bundle_with(&fixture, &[(SKELETON_PATH, candidate)]);
    let mut harness = verify_harness_with(steady_green_script(), fixture, Some(patch));
    let digest = harness
        .cas
        .seed(&skeleton_artifact(&[(SKELETON_PATH, SKELETON_SOURCE)]));
    harness.inputs.insert("skeleton".to_owned(), digest);
    seed_ticket(&mut harness, &skeleton_ticket(authorized));
    harness
}

/// The guard findings of a finished verify stage, by rule.
fn guard_findings(
    harness: &Harness,
    report: &stage_runner::execution::ExecutionReport,
    rule: &str,
) -> Vec<serde_json::Value> {
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    parsed["guard_findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["rule"] == rule)
        .cloned()
        .collect()
}

/// MAMBO-3-58 AC1: the code stage materializes a planning-shipped
/// skeleton into the builder's DELIVERABLE path verbatim — and keeps a
/// byte-identical read-only copy under the stage input dir — before the
/// agent's first token, recording the paths as an event.
#[test]
fn code_stage_materializes_a_shipped_skeleton_before_the_agent_starts() {
    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let digest = harness
        .cas
        .seed(&skeleton_artifact(&[(SKELETON_PATH, SKELETON_SOURCE)]));
    harness.inputs.insert("skeleton".to_owned(), digest);

    harness.run().unwrap();

    let state = harness.supervisor.state.borrow();
    let workspace_copy = state
        .observed_workspace
        .get(SKELETON_PATH)
        .expect("the skeleton is in the workspace at its deliverable path");
    assert_eq!(
        workspace_copy.as_slice(),
        SKELETON_SOURCE.as_bytes(),
        "materialized verbatim"
    );
    let input_copy = state
        .observed_workspace
        .get(&format!(".mambo-stage-input/skeleton/{SKELETON_PATH}"))
        .expect("the skeleton is also a read-only stage input");
    assert_eq!(input_copy.as_slice(), SKELETON_SOURCE.as_bytes());
    // Both copies carry exactly the artifact's content address (AC1:
    // digest-checked).
    let expected = sha256_artifact_ref(SKELETON_SOURCE.as_bytes());
    assert_eq!(sha256_artifact_ref(workspace_copy), expected);
    assert_eq!(sha256_artifact_ref(input_copy), expected);
    // It landed in the deliverable tree, not the test tree.
    assert!(
        state
            .observed_workspace
            .keys()
            .all(|path| !path.contains("/tests/")),
        "a skeleton ships deliverables, never tests"
    );
    drop(state);

    assert!(
        harness.event_names().contains(&"skeleton_materialized"),
        "{:?}",
        harness.event_names()
    );
}

/// MAMBO-3-58 AC2 (passing half) and scope item 5, end to end: the
/// skeleton the code stage materialized is the one the builder fills, and
/// a candidate that only filled bodies and added private items passes the
/// verify stage with no findings.
#[test]
fn the_pilot_skeleton_ticket_runs_from_code_stage_to_a_green_verify() {
    // Code stage: the builder opens the take against the shipped skeleton.
    let mut code = Harness::new("code", WorkloadScript::CommitAndSucceed);
    let digest = code
        .cas
        .seed(&skeleton_artifact(&[(SKELETON_PATH, SKELETON_SOURCE)]));
    code.inputs.insert("skeleton".to_owned(), digest);
    code.run().unwrap();
    let materialized =
        String::from_utf8(code.supervisor.state.borrow().observed_workspace[SKELETON_PATH].clone())
            .unwrap();

    // The builder's candidate keeps exactly that public surface.
    assert_eq!(
        skeleton::public_surface(&materialized),
        skeleton::public_surface(SKELETON_FILLED),
        "filling bodies and adding private items leaves the architecture intact"
    );

    // Verify stage: green commands, and no guard has anything to say.
    let mut harness = skeleton_verify_harness(SKELETON_FILLED, &[]);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    assert_eq!(parsed["verdict"], "pass");
    assert_eq!(parsed["guard_findings"], serde_json::json!([]));
}

/// MAMBO-3-58 AC2 (removal): a green candidate that dropped a `pub` item
/// the skeleton declared FAILs verify, naming the item, the path, and the
/// `skeleton-surface` rule.
#[test]
fn verify_fails_a_candidate_that_dropped_a_skeleton_public_item() {
    let dropped = SKELETON_FILLED.replace("pub fn render", "fn render");
    let mut harness = skeleton_verify_harness(&dropped, &[]);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let parsed: serde_json::Value =
        serde_json::from_slice(&harness.cas.objects[&report.artifacts[0].digest]).unwrap();
    // Every verification command was green: the skeleton guard is the
    // failure.
    for command in parsed["commands"].as_array().unwrap() {
        assert_eq!(command["verdict"], "pass");
    }
    let findings = guard_findings(&harness, &report, "skeleton-surface");
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["path"], SKELETON_PATH);
    let message = findings[0]["message"].as_str().unwrap();
    assert!(message.contains("`render`"), "{message}");
    assert!(
        message.contains("is missing from the candidate"),
        "{message}"
    );
    assert!(
        message.contains("the skeleton is the architecture"),
        "{message}"
    );
    let detail = parsed["failure"].as_str().unwrap();
    assert!(detail.contains(SKELETON_PATH), "{detail}");
}

/// MAMBO-3-58 AC2 (signature): a green candidate that re-signed a shipped
/// `pub` item FAILs verify with both signatures named — the redesign the
/// plan did not call for, caught at the stage instead of three stages
/// later.
#[test]
fn verify_fails_a_candidate_that_changed_a_skeleton_signature() {
    let resigned = SKELETON_FILLED.replace(
        "pub fn render(widget: &Widget)",
        "pub fn render(widget: Widget)",
    );
    let mut harness = skeleton_verify_harness(&resigned, &[]);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    let findings = guard_findings(&harness, &report, "skeleton-surface");
    assert_eq!(findings.len(), 1, "{findings:?}");
    let message = findings[0]["message"].as_str().unwrap();
    assert!(message.contains("`render`"), "{message}");
    assert!(message.contains("changed signature"), "{message}");
    assert!(
        message.contains("shipped `pub fn render(widget:&Widget)->String`"),
        "{message}"
    );
    assert!(
        message.contains("found `pub fn render(widget:Widget)->String`"),
        "{message}"
    );
}

/// MAMBO-3-58 AC3: an `Authorized skeleton changes:` entry suppresses
/// EXACTLY the failure it names — the other drift still fails the stage.
#[test]
fn authorized_skeleton_changes_suppress_exactly_the_named_item() {
    let drifted = SKELETON_FILLED
        .replace("pub fn render", "fn render")
        .replace("pub fn build(", "pub fn build(label: &str, ");

    // Unauthorized: both the dropped item and the re-signed one fail.
    let mut harness = skeleton_verify_harness(&drifted, &[]);
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Fail);
    assert_eq!(
        guard_findings(&harness, &report, "skeleton-surface").len(),
        2
    );

    // One authorization: exactly its own finding disappears.
    let mut harness = skeleton_verify_harness(&drifted, &[&format!("{SKELETON_PATH}::render")]);
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Fail);
    let findings = guard_findings(&harness, &report, "skeleton-surface");
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]["message"].as_str().unwrap().contains("`build`"),
        "{findings:?}"
    );

    // Both authorized: the stage passes clean.
    let mut harness = skeleton_verify_harness(
        &drifted,
        &[
            &format!("{SKELETON_PATH}::build"),
            &format!("{SKELETON_PATH}::render"),
        ],
    );
    let report = harness.run().unwrap();
    assert_eq!(report.verdict, StageVerdict::Pass);
    assert!(guard_findings(&harness, &report, "skeleton-surface").is_empty());
}

/// MAMBO-3-58 AC3 (fail-closed half): an authorization the ticket lint
/// would reject (TKT019) is never honored by the guard.
#[test]
fn a_malformed_authorization_entry_suppresses_nothing() {
    let dropped = SKELETON_FILLED.replace("pub fn render", "fn render");
    let mut harness =
        skeleton_verify_harness(&dropped, &["crates/demo/src/widget.rs::Widget::render"]);
    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Fail);
    assert_eq!(
        guard_findings(&harness, &report, "skeleton-surface").len(),
        1
    );
}

/// MAMBO-3-58 AC4: a ticket with no skeleton runs exactly as before — no
/// skeleton event, no skeleton input directory, and an unchanged event
/// sequence. Adoption is opt-in per ticket, never retroactive.
#[test]
fn a_code_stage_without_a_skeleton_is_bit_identical_to_pre_skeleton_runs() {
    let mut baseline = Harness::new("code", WorkloadScript::CommitAndSucceed);
    baseline.run().unwrap();
    let baseline_events = baseline.event_names();

    let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
    harness.run().unwrap();

    assert_eq!(harness.event_names(), baseline_events);
    assert!(!harness.event_names().contains(&"skeleton_materialized"));
    let state = harness.supervisor.state.borrow();
    assert!(
        !state
            .observed_workspace
            .keys()
            .any(|path| path.contains("skeleton")),
        "no skeleton directory exists"
    );
}

/// MAMBO-3-58 AC4 (verify half): a verify stage with no skeleton input
/// produces no skeleton finding, whatever the candidate's public items
/// do.
#[test]
fn a_verify_stage_without_a_skeleton_never_reports_a_surface_finding() {
    let fixture = fixture();
    let patch = patch_bundle_with(&fixture, &[(SKELETON_PATH, "fn only_private() {}\n")]);
    let mut harness = verify_harness_with(steady_green_script(), fixture, Some(patch));
    seed_ticket(&mut harness, &skeleton_ticket(&[]));

    let report = harness.run().unwrap();

    assert_eq!(report.verdict, StageVerdict::Pass);
    assert!(guard_findings(&harness, &report, "skeleton-surface").is_empty());
}

/// MAMBO-3-58: a skeleton is accepted only where it is acted on. A review
/// stage handed one fails closed at validation rather than silently
/// ignoring a shipped architecture.
#[test]
fn a_skeleton_applies_only_to_the_code_and_verify_stages() {
    let mut harness = Harness::new("review", WorkloadScript::ReviewAndSucceed);
    let digest = harness
        .cas
        .seed(&skeleton_artifact(&[(SKELETON_PATH, SKELETON_SOURCE)]));
    harness.inputs.insert("skeleton".to_owned(), digest);

    let detail = failure(harness.run().unwrap_err());
    assert_eq!(detail.taxonomy, FailureTaxonomy::Tooling);
    assert!(
        detail
            .detail
            .contains("skeleton applies only to the code and verify stages"),
        "{}",
        detail.detail
    );
    assert!(harness.event_names().is_empty(), "no lifecycle started");
}

/// MAMBO-3-58: a malformed `skeleton.v1` artifact — including a
/// well-formed artifact of ANOTHER kind — is refused as a FORMAT failure
/// before any workspace is provisioned.
#[test]
fn a_malformed_skeleton_artifact_fails_closed_before_provisioning() {
    for bytes in [
        br#"{"schema_version": "skeleton.v1", "files": []}"#.to_vec(),
        spec_artifact(&[(SKELETON_PATH, SKELETON_SOURCE)]),
    ] {
        let mut harness = Harness::new("code", WorkloadScript::CommitAndSucceed);
        let digest = harness.cas.seed(&bytes);
        harness.inputs.insert("skeleton".to_owned(), digest);

        let detail = failure(harness.run().unwrap_err());
        assert_eq!(detail.taxonomy, FailureTaxonomy::Format);
        assert!(harness.event_names().is_empty(), "no lifecycle started");
    }
}
