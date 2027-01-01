//! Execution-stage runner (SALSA-2-10): agent-in-workspace, git-bundle
//! export.
//!
//! Owns the full lifecycle of one execution stage (`code`, `review`, `fix`,
//! `test`): contract validation, skill verification, workspace provisioning,
//! patch materialization, facade registration (probabilistic stages only),
//! sandbox launch, shell-free `docker exec` workload supervision,
//! quiescence, output protocols, CAS persistence, and explicit finalization
//! (revoke, then destroy — both always attempted, never via `Drop`).
//!
//! One absolute deadline is established exactly once, immediately before
//! sandbox launch, and governs launch, workload supervision, and quiescence
//! (E2-15 ratified). Timeout retains the workspace for best-effort export;
//! launch timeout exports nothing.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use contracts::{RetryClass, StageContract, StageKind, StageName, StageVerdict, VerdictKind};
use model_gateway::{
    BudgetStop, FacadeEvent, FacadeHandle, FacadeIdentity, GatewayError, StageBudget,
};
use sandbox::{
    GatewayEndpoint, SandboxConfig, SandboxError, SandboxHandle, StageCompletion, WorkspaceHandle,
    provision_workspace,
};

use crate::adapters::{
    self, INPUT_DIR, OUTPUT_DIR, StageIdentityValues, TestCommand, facade_environment,
};
use crate::archive::ValidatedTree;
use crate::bar;
use crate::checkpoint;
use crate::declarations;
use crate::gitops;
use crate::grounding;
use crate::harness_spec;
use crate::mutation;
use crate::planning_artifact;
use crate::skeleton;
use crate::transcript::{TranscriptRedactor, TranscriptStore, TranscriptTail, drain_with_tail};
use crate::verify_guards;
use crate::{FailureTaxonomy, RunnerConfig, budget_taxonomy, load_skill, sha256_artifact_ref};

/// Media types for execution-stage artifacts.
pub const BUNDLE_MEDIA_TYPE: &str = "application/x-git-bundle";
pub const DIFF_MEDIA_TYPE: &str = "text/x-diff";
pub const REVIEW_MEDIA_TYPE: &str = "text/markdown";
pub const JSON_MEDIA_TYPE: &str = "application/json";

/// Artifact names (stage contract `expected_outputs`).
pub const PATCH_ARTIFACT: &str = "patch.v1";
pub const PATCH_DIFF_ARTIFACT: &str = "patch-diff.v1";
pub const REVIEW_ARTIFACT: &str = "review.v1";
pub const REVIEW_FINDINGS_ARTIFACT: &str = "review-findings.v1";
pub const TEST_REPORT_ARTIFACT: &str = "test-report.v2";
/// Deterministic verify-stage report (MAMBO-3-49): machine-readable
/// per-command results (argv, cwd, exit status, duration, output digests)
/// plus the full captured output.
pub const VERIFY_REPORT_ARTIFACT: &str = "verify-report.v1";
/// Canonical post-PASS result tree (SALSA-2-11, defect 4): a `git archive`
/// tar of the tested `HEAD` commit, exported from the quiesced workspace
/// before cleanup and addressed by its CAS SHA-256 — never a Git object id.
pub const RESULT_TREE_ARTIFACT: &str = "result-tree.v1";
pub const RESULT_TREE_MEDIA_TYPE: &str = "application/x-tar";

/// Content-addressed store access as the runner needs it. Implementations
/// must return the SHA-256 reference computed by the store itself
/// (`ArtifactStore::put`).
pub trait ExecutionCas {
    fn get(&mut self, digest: &str) -> Result<Vec<u8>, String>;
    fn put(&mut self, content: &[u8], media_type: &str) -> Result<String, String>;
}

/// A live facade registration: the minted bearer token (environment-only;
/// never logged, never argv), the container-visible base URL, and the
/// pinned route model the gateway enforces for this stage (MAMBO-3-56):
/// the launch passes it to the harness so it never assumes a built-in
/// default model (gap #103).
#[derive(Debug, Clone)]
pub struct FacadeLease {
    pub registration_id: String,
    pub token: String,
    pub base_url: String,
    pub pinned_model: String,
}

/// Terminal registration accounting surfaced at revocation.
#[derive(Debug, Clone, PartialEq)]
pub struct FacadeStop {
    pub requests_served: u64,
    pub budget_stop: Option<BudgetStop>,
}

/// Registration failure: budget admission refusals keep their typed stop.
#[derive(Debug, Clone, PartialEq)]
pub enum FacadeRegisterError {
    Budget(BudgetStop),
    Other(String),
}

/// Facade registration lifecycle owned by the runner.
pub trait FacadeAccess {
    fn register(
        &mut self,
        identity: &StageIdentityValues,
        budget: StageBudget,
        remaining_request_usd: f64,
        transport_retry_max_attempts: u32,
    ) -> Result<FacadeLease, FacadeRegisterError>;
    fn revoke(&mut self, registration_id: &str) -> Result<FacadeStop, String>;
    /// Drain the facade's buffered non-sensitive events (SALSA-2-21); the
    /// runner surfaces them as execution events at revocation. The default
    /// keeps facade-free fakes trivial.
    fn drain_events(&mut self) -> Vec<FacadeEvent> {
        Vec::new()
    }
}

/// Sandbox lifecycle as the runner drives it. The real implementation
/// ([`PlaneAStageSandbox`]) delegates to the `sandbox` crate's
/// deadline-authoritative APIs; tests substitute Docker-free fakes.
pub trait StageSandbox {
    /// Provision the clean pinned-base workspace; returns its host path.
    fn provision(&mut self) -> Result<PathBuf, SandboxError>;
    /// Launch the stage runtime against the shared absolute deadline. A
    /// `gateway` endpoint (facade-leased stages, SALSA-2-21) adds the
    /// single host:port plain-HTTP gateway allow to the stage proxy policy.
    fn launch_until(
        &mut self,
        environment: &BTreeMap<OsString, OsString>,
        deadline: Instant,
        gateway: Option<&GatewayEndpoint>,
    ) -> Result<(), SandboxError>;
    /// Quiesce against the same deadline: stage runtime removed, workspace
    /// retained for export.
    fn wait_and_quiesce_until(
        &mut self,
        deadline: Instant,
    ) -> Result<StageCompletion, SandboxError>;
    /// Remove every stage resource including the retained workspace.
    fn destroy(&mut self) -> Result<(), SandboxError>;
    /// Stage container name for `docker exec` argv construction.
    fn container_name(&self) -> String;
}

/// Completed workload observation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkloadWait {
    Exited {
        success: bool,
        exit_code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    DeadlineExpired,
}

/// A started, supervised workload child (`docker exec` on the real path).
pub trait WorkloadChild {
    /// Observe completion against the shared absolute deadline without
    /// blocking past it.
    fn wait_until(&mut self, deadline: Instant) -> Result<WorkloadWait, String>;
    /// Bounded termination and reaping of the host client process.
    fn terminate(&mut self) -> Result<(), String>;
}

/// Starts shell-free asynchronous workloads: the child handle is returned
/// to the lifecycle supervisor, never synchronously awaited at start.
/// `transcript` (SALSA-3-42) tails the child's stdout into the stage
/// transcript stream while the raw bytes stay byte-identical for the
/// evidence path; `None` (deterministic stages, no transcript store)
/// preserves the pre-transcript behavior exactly.
pub trait WorkloadSupervisor {
    fn start(
        &mut self,
        argv: &[String],
        transcript: Option<TranscriptTail>,
    ) -> Result<Box<dyn WorkloadChild>, String>;
}

/// Non-sensitive lifecycle events, in emission order. No tokens, no
/// environment values, no prompt or artifact content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionEvent {
    WorkspaceProvisioned,
    PatchMaterialized {
        head: String,
    },
    FacadeRegistered,
    SandboxLaunchStarted,
    SandboxLaunched,
    SandboxLaunchTimeout,
    SandboxLaunchCleanupCompleted,
    WorkloadExecStarted,
    /// Which headless harness the probabilistic workload launched with
    /// (SALSA-3-32): a stable identifier (`codex`/`claude`), observability
    /// only.
    HarnessSelected {
        harness: String,
    },
    AgentCompleted {
        success: bool,
    },
    TestCompleted {
        success: bool,
    },
    /// MAMBO-3-49: the deterministic verify stage's ordered command list
    /// completed (green-and-clean only when every command exited 0).
    VerifyCompleted {
        success: bool,
    },
    /// Review citation grounding demoted one or more blocking findings
    /// whose file citations do not exist in the reviewed tree (see
    /// `crate::grounding`). Counts and the verdict decision only — the
    /// demoted findings themselves stay verbatim (marked) in the persisted
    /// `review-findings.v1` artifact, never in an event.
    ReviewFindingsUngrounded {
        blocking: u64,
        ungrounded: u64,
        verdict_demoted: bool,
    },
    WorkloadExecTimeout,
    WorkloadExecTerminated,
    SandboxQuiesced {
        timed_out: bool,
    },
    ArtifactExported {
        name: String,
    },
    CasPersisted {
        name: String,
        digest: String,
    },
    /// Drained facade event (SALSA-2-21): which frozen wire profile served
    /// the lease. Identifier only.
    FacadeWireProfileSelected {
        profile: String,
    },
    /// Drained facade event: deterministic input-token count over the exact
    /// provider-bound bytes. Count only — never content.
    FacadeTokenizerCounted {
        actual_input_tokens: u64,
    },
    /// Drained facade event: a bounded transport-only retry attempt.
    FacadeTransportRetry {
        attempt: u32,
    },
    FacadeSettlementFailed {
        registration_id: String,
    },
    /// Drained facade event (MAMBO-3-53): the agent-asserted `model` named
    /// a model other than the pinned route's; the pinned model was
    /// enforced. Routing-config identifiers only — never content.
    FacadeModelPinMismatch {
        route_class: String,
        requested_model: String,
        pinned_model: String,
    },
    FacadeRevoked {
        requests_served: u64,
        /// Terminal budget stop (if any), as its stable debug identifier —
        /// a status, never content.
        budget_stop: Option<String>,
    },
    /// SALSA-3-42: live transcript capture degraded (sink open or write
    /// failure). Observability only — the stage proceeded unaffected and
    /// the evidence-path workload transcript is unchanged. The detail is
    /// a persistence diagnostic, never transcript content or credentials.
    TranscriptWriteDegraded {
        detail: String,
    },
    /// MAMBO-6-04: a budget stop preserved the workspace work-in-progress
    /// as a marked checkpoint commit pushed to a branch in the source
    /// repository. Identifiers only — never workspace content.
    CheckpointCommitted {
        sha: String,
        branch: String,
    },
    /// MAMBO-6-04: the code stage of a budget re-arm retry checked out a
    /// prior budget-stop checkpoint and resumes over it.
    CheckpointResumed {
        head: String,
    },
    /// MAMBO-6-04: a requested checkpoint resume could not materialize the
    /// checkpoint; the stage fell back to the fresh pinned base. The
    /// detail is a git diagnostic, never workspace content.
    CheckpointResumeFallback {
        detail: String,
    },
    /// MAMBO-3-55: the code stage materialized a planning-shipped
    /// `harness-spec.v1` artifact into the builder's workspace. The
    /// attribute is the repo-relative spec paths, never their content.
    HarnessSpecMaterialized {
        files: Vec<String>,
    },
    /// MAMBO-3-58: the code stage materialized a planning-shipped
    /// `skeleton.v1` artifact into the builder's deliverable paths. The
    /// attribute is the repo-relative skeleton paths, never their content.
    SkeletonMaterialized {
        files: Vec<String>,
    },
    SandboxDestroyed,
}

impl ExecutionEvent {
    /// Stable snake_case event name for observability pipelines.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::WorkspaceProvisioned => "workspace_provisioned",
            Self::PatchMaterialized { .. } => "patch_materialized",
            Self::FacadeRegistered => "facade_registered",
            Self::SandboxLaunchStarted => "sandbox_launch_started",
            Self::SandboxLaunched => "sandbox_launched",
            Self::SandboxLaunchTimeout => "sandbox_launch_timeout",
            Self::SandboxLaunchCleanupCompleted => "sandbox_launch_cleanup_completed",
            Self::WorkloadExecStarted => "workload_exec_started",
            Self::HarnessSelected { .. } => "harness_selected",
            Self::AgentCompleted { .. } => "agent_completed",
            Self::TestCompleted { .. } => "test_completed",
            Self::VerifyCompleted { .. } => "verify_completed",
            Self::ReviewFindingsUngrounded { .. } => "review_findings_ungrounded",
            Self::WorkloadExecTimeout => "workload_exec_timeout",
            Self::WorkloadExecTerminated => "workload_exec_terminated",
            Self::SandboxQuiesced { .. } => "sandbox_quiesced",
            Self::ArtifactExported { .. } => "artifact_exported",
            Self::CasPersisted { .. } => "cas_persisted",
            Self::FacadeWireProfileSelected { .. } => "codex_wire_profile_selected",
            Self::FacadeTokenizerCounted { .. } => "tokenizer_counted",
            Self::FacadeTransportRetry { .. } => "provider_transport_retry",
            Self::FacadeSettlementFailed { .. } => "settlement_failed",
            Self::FacadeModelPinMismatch { .. } => "model_pin_mismatch",
            Self::FacadeRevoked { .. } => "facade_revoked",
            Self::TranscriptWriteDegraded { .. } => "transcript_write_degraded",
            Self::CheckpointCommitted { .. } => "checkpoint_committed",
            Self::CheckpointResumed { .. } => "checkpoint_resumed",
            Self::CheckpointResumeFallback { .. } => "checkpoint_resume_fallback",
            Self::HarnessSpecMaterialized { .. } => "harness_spec_materialized",
            Self::SkeletonMaterialized { .. } => "skeleton_materialized",
            Self::SandboxDestroyed => "sandbox_destroyed",
        }
    }
}

/// Event sink owned by the caller.
pub trait EventSink {
    fn record(&mut self, event: ExecutionEvent);
}

/// One execution-stage request. `inputs` maps contract input names to CAS
/// digests (`sha256:<64 hex>`); the `workspace` input is satisfied by the
/// provisioned pinned-base checkout and needs no digest.
#[derive(Debug, Clone)]
pub struct ExecutionRequest<'a> {
    pub contract: &'a StageContract,
    pub pinned_base: String,
    pub inputs: BTreeMap<String, String>,
    pub remaining_request_usd: f64,
    /// The container-visible hostname for the model-gateway facade
    /// (`[gateway].sandbox_host`, SALSA-2-21). Required for probabilistic
    /// stages — a missing value fails closed before any provisioning —
    /// and unused by the deterministic test stage.
    pub gateway_sandbox_host: Option<String>,
    /// The headless agent runtime for probabilistic stages (SALSA-3-32),
    /// resolved by the caller from the committed harness registry. The
    /// deterministic test stage ignores it. Defaults to Codex: a request
    /// that never sets it behaves bit-identically to pre-harness runs.
    pub harness: adapters::Harness,
    /// MAMBO-6-04: a budget-stop checkpoint commit (full commit id) the
    /// code stage of a budget re-arm retry resumes over. Only valid for
    /// the code stage. An unreachable checkpoint falls back to the fresh
    /// pinned base with an operator-visible note — never a stage failure.
    pub resume_checkpoint: Option<String>,
    /// MAMBO-3-52 (gap #104): review-findings artifact digests sealed by
    /// the rejected take this re-armed request supersedes, in that take's
    /// stage order. Only valid for the code stage. Each artifact is
    /// fetched by digest and materialized verbatim under
    /// `.mambo-stage-input/prior-take-findings/` as advisory context for
    /// the fresh take — never instructions.
    pub prior_take_findings: Vec<String>,
    /// MAMBO-V2-03: session context for the test stage's QA bar — the
    /// 1-based QA round, the envelope's verify checks (for the bar-met
    /// receipt conjunct), prior per-clause outcomes (determinism duty),
    /// and the publication branch (continuity ledger). The default is
    /// fail-closed for a v2 bar and inert for every other stage and for
    /// legacy clause-less test commands.
    pub bar: bar::BarContext,
}

/// Collaborators the runner drives. All interaction goes through these
/// seams so the full lifecycle is testable without Docker.
pub struct ExecutionDeps<'a> {
    pub repository_root: &'a Path,
    pub cas: &'a mut dyn ExecutionCas,
    pub facade: &'a mut dyn FacadeAccess,
    pub sandbox: &'a mut dyn StageSandbox,
    pub supervisor: &'a mut dyn WorkloadSupervisor,
    pub events: &'a mut dyn EventSink,
    /// SALSA-3-42: per-stage transcript sinks for the live tail. The
    /// no-capture [`crate::transcript::NoTranscripts`] preserves the
    /// pre-transcript behavior bit-identically.
    pub transcripts: &'a mut dyn TranscriptStore,
}

/// A persisted stage output: contract output name and the SHA-256 reference
/// returned by the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageArtifact {
    pub name: String,
    pub digest: String,
}

/// Successful stage outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionReport {
    pub verdict: StageVerdict,
    pub artifacts: Vec<StageArtifact>,
    /// Workspace `HEAD` after the workload: the exported commit for
    /// `code`/`fix`, and the tested commit for a passing `test` stage.
    pub head: Option<String>,
    pub requests_served: u64,
    /// MAMBO-V2-03: attempt-scoped envelope measures (flat `key=value`
    /// strings, destined for `outcome.measures` only — stage records
    /// stay closed). Populated by the test stage's QA bar; empty
    /// everywhere else.
    pub measures: Vec<String>,
}

/// Primary stage failure with taxonomy, any best-effort timeout exports,
/// and cleanup diagnostics attached (the primary failure stays primary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutionFailure {
    pub taxonomy: FailureTaxonomy,
    pub detail: String,
    pub exported: Vec<StageArtifact>,
    pub cleanup_errors: Vec<String>,
}

impl ExecutionFailure {
    fn new(taxonomy: FailureTaxonomy, detail: impl Into<String>) -> Self {
        Self {
            taxonomy,
            detail: detail.into(),
            exported: Vec::new(),
            cleanup_errors: Vec::new(),
        }
    }
}

/// Terminal error: either a primary stage failure, or valid primary work
/// whose cleanup failed (stored bytes remain valid; the failure is typed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExecutionError {
    Failure(ExecutionFailure),
    CleanupFailed {
        report: ExecutionReport,
        cleanup_errors: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExecStage {
    Code,
    Verify,
    Review,
    Fix,
    Test,
}

impl ExecStage {
    const fn is_probabilistic(self) -> bool {
        !matches!(self, Self::Test | Self::Verify)
    }
}

struct Prepared {
    stage: ExecStage,
    skill: Option<String>,
    bundle: Option<Vec<u8>>,
    /// Ordered `test-command.v2` list (SALSA-3-43): executed strictly in
    /// order. A legacy clause-less list stops at the first non-zero
    /// exit; a v2 QA bar (MAMBO-V2-03) executes EVERY clause with its
    /// bounded retries.
    test_commands: Option<Vec<adapters::BarCommand>>,
    /// Resolved `verify-command.v1` (MAMBO-3-49): the registry profile id
    /// and the ordered verification command list, executed strictly in
    /// order; the first non-zero exit fails the stage.
    verify_commands: Option<adapters::VerifyCommands>,
    /// Parsed `harness-spec.v1` files (MAMBO-3-55), in canonical path
    /// order. Empty when no spec shipped — every pre-spec behaviour is
    /// then bit-identical.
    harness_spec: Vec<harness_spec::SpecFile>,
    /// Parsed `skeleton.v1` files (MAMBO-3-58), in canonical path order.
    /// Empty when no skeleton shipped — every pre-skeleton behaviour is
    /// then bit-identical.
    skeleton: Vec<skeleton::SkeletonFile>,
    aux_inputs: BTreeMap<String, Vec<u8>>,
}

/// MAMBO-V2-03: the QA bar's assessment of one test round — everything
/// `persist_test_report` needs to render the verdict, the enriched
/// `test-report.v2`, the envelope measures, and the continuity ledger.
struct BarAssessment {
    /// 1-based QA round, scoping every measure key.
    attempt: u32,
    /// Per physical run, parallel to the runs slice: the clause and the
    /// 0-based retry index of that execution.
    annotations: Vec<(bar::BarClause, u32)>,
    /// Final per-clause outcomes after bounded retries, in first-seen
    /// clause order.
    outcomes: Vec<bar::ClauseOutcome>,
    /// The verify-receipt conjunct: `Ok(report digest)` when a passing
    /// verify record names the candidate tree, the exact refusal reason
    /// otherwise (fail-closed in every direction).
    receipt: Result<String, String>,
    /// Determinism-duty divergence measures (empty when outcomes
    /// reproduce the prior record or no prior record exists).
    divergence: Vec<String>,
    /// Continuity-ledger context (spec §8).
    publication_branch: Option<String>,
    probe_inventory: BTreeMap<String, String>,
}

impl BarAssessment {
    /// The QA verdict `bar-met`: ALL QA-class clauses pass AND the
    /// verify receipt names the candidate tree.
    fn bar_met(&self) -> bool {
        self.outcomes.iter().all(|outcome| outcome.passed) && self.receipt.is_ok()
    }
}

/// MAMBO-V2-03: fold the physical runs into the bar's assessment —
/// per-clause final outcomes and retry consumption, the verify-receipt
/// conjunct against the candidate `patch` input digest, the divergence
/// record, and the continuity-ledger context.
fn assess_bar(
    request: &ExecutionRequest<'_>,
    runs: &[CommandRun],
    annotations: &[(bar::BarClause, u32)],
) -> BarAssessment {
    debug_assert_eq!(runs.len(), annotations.len());
    // Final outcome per clause, in first-seen order: the last run of a
    // clause decides; the highest retry index is the consumption.
    let mut order: Vec<String> = Vec::new();
    let mut by_id: BTreeMap<String, bar::ClauseOutcome> = BTreeMap::new();
    for (run, (clause, retry)) in runs.iter().zip(annotations) {
        let entry = by_id.entry(clause.id.clone()).or_insert_with(|| {
            order.push(clause.id.clone());
            bar::ClauseOutcome {
                clause: clause.clone(),
                passed: run.success,
                retries_used: *retry,
            }
        });
        entry.passed = run.success;
        entry.retries_used = entry.retries_used.max(*retry);
    }
    let outcomes: Vec<bar::ClauseOutcome> = order
        .iter()
        .map(|id| {
            by_id
                .get(id)
                .expect("outcome recorded for ordered id")
                .clone()
        })
        .collect();
    // The candidate tree IS the stage's `patch` input: the verify
    // receipt's `patch=<digest>` field names the same CAS digest when
    // verify ran over this candidate. A missing input fails closed.
    let receipt = request.inputs.get("patch").map_or_else(
        || {
            Err("the test stage carries no patch input digest; the verify \
                 receipt cannot be bound to a candidate tree"
                .to_owned())
        },
        |patch| bar::verify_receipt_conjunct(&request.bar.verify_checks, patch),
    );
    let divergence = bar::divergence_measures(
        request.bar.test_attempt,
        &request.bar.prior_clause_outcomes,
        &outcomes,
    );
    // Probe inventory (spec §8): the exact probe-set and candidate
    // digests this round ran, so a resumed session proves it re-runs
    // the same bar over the same tree.
    let probe_inventory: BTreeMap<String, String> = request
        .inputs
        .iter()
        .filter(|(name, _)| matches!(name.as_str(), "test-command" | "patch"))
        .map(|(name, digest)| (name.clone(), digest.clone()))
        .collect();
    BarAssessment {
        attempt: request.bar.test_attempt,
        annotations: annotations.to_vec(),
        outcomes,
        receipt,
        divergence,
        publication_branch: request.bar.publication_branch.clone(),
        probe_inventory,
    }
}

/// One executed test command's observation, in execution order
/// (SALSA-3-43). Raw output bytes are kept until report assembly, where
/// deterministic tails are captured in `test-report.v2`.
struct CommandRun {
    command: TestCommand,
    success: bool,
    exit_code: Option<i32>,
    /// Wall-clock supervision time of this command (MAMBO-3-49): recorded
    /// for every deterministic command run, reported by `verify-report.v1`.
    duration: Duration,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Exit observation of the single probabilistic agent workload.
struct AgentExit {
    success: bool,
    exit_code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

#[derive(Default)]
struct LifecycleState {
    provisioned: bool,
    lease: Option<FacadeLease>,
    revocation: Option<FacadeStop>,
    cleanup_errors: Vec<String>,
}

/// The facade's actually-bound port, from the host-local base URL the
/// registration advertises (`http://<addr>:<port>/v1`). Anything that does
/// not carry an explicit nonzero port fails closed.
fn facade_port(base_url: &str) -> Result<u16, String> {
    let rest = base_url
        .strip_prefix("http://")
        .ok_or_else(|| format!("not a plain-HTTP URL: {base_url}"))?;
    let authority = rest
        .split('/')
        .next()
        .ok_or_else(|| format!("no authority in {base_url}"))?;
    let (_, port) = authority
        .rsplit_once(':')
        .ok_or_else(|| format!("no explicit port in {base_url}"))?;
    let port: u16 = port
        .parse()
        .map_err(|error| format!("invalid port in {base_url}: {error}"))?;
    if port == 0 {
        return Err(format!("port must be nonzero in {base_url}"));
    }
    Ok(port)
}

fn is_sha256_ref(value: &str) -> bool {
    value
        .strip_prefix("sha256:")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn is_full_commit_id(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn validate(request: &ExecutionRequest<'_>) -> Result<ExecStage, ExecutionFailure> {
    let contract = request.contract;
    let tooling = |detail: String| ExecutionFailure::new(FailureTaxonomy::Tooling, detail);
    let stage = match contract.name {
        StageName::Code => ExecStage::Code,
        StageName::Verify => ExecStage::Verify,
        StageName::Review => ExecStage::Review,
        StageName::Fix => ExecStage::Fix,
        StageName::Test => ExecStage::Test,
        other => {
            return Err(tooling(format!(
                "{} is not an execution stage",
                other.as_str()
            )));
        }
    };
    let expected_kind = if stage.is_probabilistic() {
        StageKind::Probabilistic
    } else {
        StageKind::Deterministic
    };
    if contract.kind != expected_kind {
        return Err(tooling(format!(
            "stage {} must be {}",
            contract.name.as_str(),
            expected_kind.as_str()
        )));
    }
    if contract.budgets.wall_time_seconds == 0 {
        return Err(tooling("wall_time_seconds must be positive".to_owned()));
    }
    if !is_full_commit_id(&request.pinned_base) {
        return Err(tooling(format!(
            "pinned base is not a full commit id: {}",
            request.pinned_base
        )));
    }
    // MAMBO-6-04: checkpoint resume is a code-stage concern only — the
    // retried take's fix/review/test stages materialize their patch
    // bundles exactly as before.
    if let Some(resume) = request.resume_checkpoint.as_deref() {
        if !is_full_commit_id(resume) {
            return Err(tooling(format!(
                "resume checkpoint is not a full commit id: {resume}"
            )));
        }
        if stage != ExecStage::Code {
            return Err(tooling(format!(
                "resume checkpoint applies only to the code stage, not {}",
                contract.name.as_str()
            )));
        }
    }
    // MAMBO-3-52: forwarded prior-take findings are a code-stage concern
    // only — the re-armed take's fix/review/test stages see exactly the
    // inputs a fresh take's would.
    if !request.prior_take_findings.is_empty() {
        if stage != ExecStage::Code {
            return Err(tooling(format!(
                "prior-take findings apply only to the code stage, not {}",
                contract.name.as_str()
            )));
        }
        for digest in &request.prior_take_findings {
            if !is_sha256_ref(digest) {
                return Err(tooling(format!(
                    "prior-take finding is not content addressed: {digest}"
                )));
            }
        }
    }
    if stage.is_probabilistic() {
        if contract.skill_ref.is_none() {
            return Err(tooling("probabilistic stage requires skill_ref".to_owned()));
        }
        if !contract
            .budgets
            .cost_usd
            .is_some_and(|cost| cost.is_finite() && cost > 0.0)
        {
            return Err(tooling(
                "probabilistic stage requires a positive cost_usd budget".to_owned(),
            ));
        }
        if contract
            .budgets
            .max_agent_turns
            .is_none_or(|turns| turns == 0)
        {
            return Err(tooling(
                "probabilistic stage requires a positive max_agent_turns budget".to_owned(),
            ));
        }
        if contract.retry.class != RetryClass::TransportOnly {
            return Err(tooling(
                "probabilistic execution stages are transport-only retry".to_owned(),
            ));
        }
        // SALSA-2-21 fail-closed: a facade-leased stage without a
        // container-visible gateway hostname would launch an agent that can
        // never reach the model gateway. Refuse before any provisioning.
        if request
            .gateway_sandbox_host
            .as_deref()
            .is_none_or(|host| host.trim().is_empty())
        {
            return Err(tooling(
                "probabilistic stage requires gateway_sandbox_host (config [gateway].sandbox_host)"
                    .to_owned(),
            ));
        }
    } else {
        if contract.skill_ref.is_some() || contract.model_route.is_some() {
            return Err(tooling(format!(
                "deterministic {} stage must not carry skill or model route",
                contract.name.as_str()
            )));
        }
        if contract.retry.class != RetryClass::None {
            return Err(tooling(format!(
                "{} stage retry class must be none",
                contract.name.as_str()
            )));
        }
    }
    // MAMBO-3-55, MAMBO-3-58: a shipped planning contract — the harness
    // spec (behavior) or the skeleton (shape) — is meaningful only where
    // it is acted on: materialized for the builder (code) and pinned
    // against the candidate (verify). Any other stage fails closed rather
    // than silently ignoring it.
    for (input, label) in [
        (harness_spec::INPUT_NAME, "harness spec"),
        (skeleton::INPUT_NAME, "skeleton"),
    ] {
        if request.inputs.contains_key(input)
            && !matches!(stage, ExecStage::Code | ExecStage::Verify)
        {
            return Err(tooling(format!(
                "{label} applies only to the code and verify stages, not {}",
                contract.name.as_str()
            )));
        }
    }
    let declared: Vec<&str> = contract
        .inputs
        .iter()
        .map(|input| input.name.as_str())
        .collect();
    for (name, digest) in &request.inputs {
        if !declared.contains(&name.as_str()) {
            return Err(tooling(format!("input {name:?} is not in the contract")));
        }
        if !is_sha256_ref(digest) {
            return Err(tooling(format!(
                "input {name:?} is not content addressed: {digest}"
            )));
        }
    }
    let mut required: Vec<&str> = Vec::new();
    match stage {
        ExecStage::Code => required.push("ticket"),
        ExecStage::Review | ExecStage::Fix => {
            required.push("ticket");
            required.push("patch");
        }
        ExecStage::Test => {
            required.push("patch");
            required.push("test-command");
        }
        ExecStage::Verify => {
            // MAMBO-3-50: the ticket carries the guards' only escape
            // hatches (`Authorized test removals:`, `Deliverable paths:`).
            required.push("ticket");
            required.push("patch");
            required.push("verify-command");
        }
    }
    for name in required {
        if !request.inputs.contains_key(name) {
            return Err(tooling(format!(
                "stage {} requires input {name:?}",
                contract.name.as_str()
            )));
        }
    }
    Ok(stage)
}

fn prepare(
    request: &ExecutionRequest<'_>,
    stage: ExecStage,
    repository_root: &Path,
    cas: &mut dyn ExecutionCas,
) -> Result<Prepared, ExecutionFailure> {
    let tooling = |detail: String| ExecutionFailure::new(FailureTaxonomy::Tooling, detail);
    let skill = if stage.is_probabilistic() {
        let config = RunnerConfig {
            artifact_root: repository_root.to_path_buf(),
            repository_root: repository_root.to_path_buf(),
        };
        Some(
            load_skill(&config, request.contract)
                .map_err(|error| tooling(format!("skill verification failed: {error}")))?,
        )
    } else {
        None
    };
    let mut bundle = None;
    let mut test_commands = None;
    let mut verify_commands = None;
    let mut harness_spec: Vec<harness_spec::SpecFile> = Vec::new();
    let mut skeleton: Vec<skeleton::SkeletonFile> = Vec::new();
    let mut aux_inputs = BTreeMap::new();
    for (name, digest) in &request.inputs {
        if name == "workspace" {
            continue; // satisfied by the provisioned pinned-base checkout
        }
        let content = cas
            .get(digest)
            .map_err(|error| tooling(format!("cannot fetch input {name:?}: {error}")))?;
        match name.as_str() {
            "patch" => bundle = Some(content),
            "test-command" => {
                test_commands = Some(
                    adapters::parse_test_commands(&content)
                        .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Format, error))?,
                );
            }
            "verify-command" => {
                verify_commands = Some(
                    adapters::parse_verify_commands(&content)
                        .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Format, error))?,
                );
            }
            // MAMBO-3-55: the planning-shipped executable harness spec.
            // Parsed fail-closed here so a malformed artifact never
            // reaches a workspace.
            harness_spec::INPUT_NAME => {
                harness_spec = harness_spec::parse(&content)
                    .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Format, error))?;
            }
            // MAMBO-3-58: the planning-shipped compiling skeleton, parsed
            // fail-closed on the same terms.
            skeleton::INPUT_NAME => {
                skeleton = skeleton::parse(&content)
                    .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Format, error))?;
            }
            _ => {
                aux_inputs.insert(name.clone(), content);
            }
        }
    }
    // MAMBO-3-52: the rejected take's review findings, fetched by digest
    // (so the materialized bytes are exactly the sealed artifacts) and
    // named one file per review round in the rejected take's stage order.
    for (index, digest) in request.prior_take_findings.iter().enumerate() {
        let name = format!(
            "{}/{:02}.json",
            adapters::PRIOR_TAKE_FINDINGS_DIR,
            index + 1
        );
        let content = cas.get(digest).map_err(|error| {
            tooling(format!("cannot fetch prior-take finding {name:?}: {error}"))
        })?;
        aux_inputs.insert(name, content);
    }
    // MAMBO-3-55: the code stage also receives the spec as read-only
    // stage input, so the builder can diff what landed in the workspace
    // against the artifact it came from.
    // MAMBO-3-58: the shipped skeleton rides the same read-only path.
    if stage == ExecStage::Code {
        for (directory, files) in [
            (harness_spec::SPEC_DIR, &harness_spec),
            (skeleton::SKELETON_DIR, &skeleton),
        ] {
            for file in files {
                aux_inputs.insert(
                    format!("{directory}/{}", file.path),
                    file.content.clone().into_bytes(),
                );
            }
        }
    }
    Ok(Prepared {
        stage,
        skill,
        bundle,
        test_commands,
        verify_commands,
        harness_spec,
        skeleton,
        aux_inputs,
    })
}

/// The explicit container environment for the selected harness. All three
/// arms share the same facade lease and identity; only the variable names
/// differ (ADR-0003 seam).
fn harness_environment(
    harness: adapters::Harness,
    lease: &FacadeLease,
    identity: &StageIdentityValues,
) -> BTreeMap<OsString, OsString> {
    match harness {
        adapters::Harness::Codex => facade_environment(&lease.token, identity),
        adapters::Harness::Claude => adapters::claude_facade_environment(
            &lease.base_url,
            &lease.token,
            identity,
            &lease.pinned_model,
        ),
        adapters::Harness::MamboAgent => adapters::mambo_agent_facade_environment(
            &lease.base_url,
            &lease.token,
            identity,
            &lease.pinned_model,
        ),
    }
}

/// The shell-free launch argv for the selected harness. All three arms share
/// the same assembled instructions and stage container; only the harness
/// invocation differs (ADR-0003 seam).
fn harness_argv(
    harness: adapters::Harness,
    container: &str,
    lease: &FacadeLease,
    max_turns: Option<u64>,
    instructions: &str,
) -> Vec<String> {
    match harness {
        adapters::Harness::Codex => adapters::codex_exec_argv(
            container,
            &lease.base_url,
            &lease.pinned_model,
            instructions,
        ),
        adapters::Harness::Claude => adapters::claude_exec_argv(container, max_turns, instructions),
        adapters::Harness::MamboAgent => adapters::mambo_agent_exec_argv(
            container,
            max_turns,
            adapters::mambo_agent_max_context_tokens(&lease.pinned_model),
            instructions,
        ),
    }
}

/// Run one execution stage end to end. The returned report's artifact
/// references are exactly the store-returned SHA-256 digests; on failure the
/// taxonomy follows the established stage-runner classification and all
/// cleanup diagnostics are attached without displacing the primary outcome.
pub fn run_execution_stage(
    request: &ExecutionRequest<'_>,
    deps: &mut ExecutionDeps<'_>,
) -> Result<ExecutionReport, ExecutionError> {
    let mut lifecycle = LifecycleState::default();
    let primary = match validate(request) {
        Ok(stage) => match prepare(request, stage, deps.repository_root, deps.cas) {
            Ok(prepared) => execute(request, &prepared, deps, &mut lifecycle),
            Err(failure) => Err(failure),
        },
        Err(failure) => Err(failure),
    };
    finalize(deps, &mut lifecycle, primary)
}

fn revoke_now(deps: &mut ExecutionDeps<'_>, lifecycle: &mut LifecycleState) {
    if lifecycle.revocation.is_some() {
        return;
    }
    let Some(lease) = lifecycle.lease.as_ref() else {
        return;
    };
    match deps.facade.revoke(&lease.registration_id) {
        Ok(stop) => {
            // SALSA-2-21: surface the facade's buffered non-sensitive
            // events (identifiers and counts only) before the terminal
            // revocation event.
            for event in deps.facade.drain_events() {
                deps.events.record(match event {
                    FacadeEvent::WireProfileSelected { profile, .. } => {
                        ExecutionEvent::FacadeWireProfileSelected {
                            profile: profile.to_owned(),
                        }
                    }
                    FacadeEvent::TokenizerCounted {
                        actual_input_tokens,
                        ..
                    } => ExecutionEvent::FacadeTokenizerCounted {
                        actual_input_tokens,
                    },
                    FacadeEvent::TransportRetry { attempt, .. } => {
                        ExecutionEvent::FacadeTransportRetry { attempt }
                    }
                    FacadeEvent::SettlementFailed { registration_id } => {
                        ExecutionEvent::FacadeSettlementFailed { registration_id }
                    }
                    FacadeEvent::ModelPinMismatch {
                        route_class,
                        requested_model,
                        pinned_model,
                        ..
                    } => ExecutionEvent::FacadeModelPinMismatch {
                        route_class,
                        requested_model,
                        pinned_model,
                    },
                });
            }
            deps.events.record(ExecutionEvent::FacadeRevoked {
                requests_served: stop.requests_served,
                budget_stop: stop.budget_stop.as_ref().map(|stop| format!("{stop:?}")),
            });
            lifecycle.revocation = Some(stop);
        }
        Err(error) => {
            lifecycle
                .cleanup_errors
                .push(format!("facade revocation failed: {error}"));
            lifecycle.revocation = Some(FacadeStop {
                requests_served: 0,
                budget_stop: None,
            });
        }
    }
}

fn finalize(
    deps: &mut ExecutionDeps<'_>,
    lifecycle: &mut LifecycleState,
    primary: Result<ExecutionReport, ExecutionFailure>,
) -> Result<ExecutionReport, ExecutionError> {
    revoke_now(deps, lifecycle);
    if lifecycle.provisioned {
        match deps.sandbox.destroy() {
            Ok(()) => deps.events.record(ExecutionEvent::SandboxDestroyed),
            Err(error) => lifecycle
                .cleanup_errors
                .push(format!("sandbox destroy failed: {error}")),
        }
    }
    match primary {
        Ok(report) => {
            if lifecycle.cleanup_errors.is_empty() {
                Ok(report)
            } else {
                Err(ExecutionError::CleanupFailed {
                    report,
                    cleanup_errors: std::mem::take(&mut lifecycle.cleanup_errors),
                })
            }
        }
        Err(mut failure) => {
            failure.cleanup_errors.append(&mut lifecycle.cleanup_errors);
            Err(ExecutionError::Failure(failure))
        }
    }
}

/// Gap #88 Part A: the cause-first phrase a budget-terminal defect leads
/// with, one per [`BudgetStop`] variant — honest attribution of WHY the
/// stage died instead of the stderr fallout the stop produced. Reading a
/// terminal defect must never require diving into this source.
const fn budget_stop_cause(stop: &BudgetStop) -> &'static str {
    match stop {
        BudgetStop::AdmissionRefused => "budget admission refused",
        BudgetStop::FirstCallInputCostExceedsRemaining => {
            "first-call input cost exceeded the remaining stage budget"
        }
        BudgetStop::FirstCallBelowMinimumUsefulOutput => {
            "remaining stage budget fell below the minimum useful first-call output"
        }
        BudgetStop::MidStageInputCostExceedsRemaining => {
            "mid-stage input cost exceeded the remaining stage budget"
        }
        BudgetStop::MidStageBelowMinimumUsefulOutput => {
            "remaining stage budget fell below the minimum useful mid-stage output"
        }
        BudgetStop::ClampTruncation => "output clamp truncated below the useful minimum",
        BudgetStop::TurnCapExceeded => "turn cap exceeded",
        BudgetStop::WallTimeCapExceeded => "wall-time cap exceeded",
        BudgetStop::DailyCeilingReached => "daily spend ceiling reached",
    }
}

/// Gap #88 Part A: the failure detail of a probabilistic stage whose agent
/// exited non-zero. A recorded budget stop leads with its cause and the
/// gateway consumption it served, demoting the agent exit and the stderr
/// tail to clearly labeled trailing context; a failure with no budget stop
/// keeps today's exit-led message byte-for-byte unless stderr is empty or
/// consists only of Claude Code's startup `unrecognized_model` warning, in
/// which case any real terminal result/error line from stdout is appended.
fn agent_failure_detail(
    budget_stop: Option<&BudgetStop>,
    requests_served: u64,
    exit_code: Option<i32>,
    stdout: &[u8],
    stderr: &[u8],
) -> String {
    let exit = exit_code.map_or_else(|| "signal".to_owned(), |code| code.to_string());
    let stderr_summary = stderr_tail(stderr);
    let stdout_diag = if stderr_is_only_model_warning(&stderr_summary) {
        stdout_error_tail(stdout)
    } else {
        None
    };
    let tail_with_stdout = match stdout_diag {
        Some(diag) if stderr_summary.is_empty() => format!("stdout tail: {diag}"),
        Some(diag) => format!("{stderr_summary}; stdout tail: {diag}"),
        None => stderr_summary,
    };
    match budget_stop {
        Some(stop) => format!(
            "{} after {requests_served} gateway request(s); agent exit {exit}; \
             stderr tail: {tail_with_stdout}",
            budget_stop_cause(stop),
        ),
        None => format!("agent exited with {exit}: {tail_with_stdout}"),
    }
}

fn stderr_is_only_model_warning(stderr_summary: &str) -> bool {
    let trimmed = stderr_summary.trim();
    trimmed.is_empty() || trimmed.contains("[claude-code:unrecognized_model]")
}

fn stdout_error_tail(stdout: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stdout);
    let meaningful: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.contains("\"subtype\":\"thinking_tokens\"")
                && !line.contains("\"subtype\": \"thinking_tokens\"")
        })
        .collect();
    if let Some(result_line) = meaningful.iter().rev().find(|line| {
        (line.contains("\"type\":\"result\"") || line.contains("\"type\": \"result\""))
            || (line.contains("\"is_error\":true") || line.contains("\"is_error\": true"))
            || line.contains("\"type\":\"error\"")
            || line.contains("\"type\": \"error\"")
    }) {
        return Some(truncate_diag(result_line, 400));
    }
    meaningful.last().map(|line| truncate_diag(line, 400))
}

fn truncate_diag(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("...");
    }
    out
}

fn stderr_tail(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    text.lines()
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" | ")
}

/// MAMBO-6-04: preserve a budget-stopped stage's work-in-progress as a
/// marked checkpoint commit pushed to `checkpoint/<request-id>` in the
/// source repository, and render the escalation-detail suffix carrying the
/// disposition. Best-effort: a checkpoint failure degrades to a note and
/// never displaces the primary budget failure. Callers run this AFTER any
/// best-effort salvage export, so no artifact derives from the checkpoint.
fn budget_stop_note(
    workspace: &Path,
    contract: &StageContract,
    baseline: &str,
    reason: &str,
    events: &mut dyn EventSink,
) -> String {
    let branch = checkpoint::checkpoint_branch(&contract.request_id.to_string());
    match checkpoint::preserve(
        workspace,
        contract.name.as_str(),
        &branch,
        baseline,
        reason,
        &[INPUT_DIR, OUTPUT_DIR],
    ) {
        Ok(Some(saved)) => {
            events.record(ExecutionEvent::CheckpointCommitted {
                sha: saved.sha.clone(),
                branch: saved.branch.clone(),
            });
            format!(
                "; {}",
                checkpoint::checkpoint_note(&saved.sha, &saved.branch)
            )
        }
        Ok(None) => format!("; {}", checkpoint::NO_CHECKPOINT_NOTE),
        Err(error) => {
            eprintln!("budget-stop checkpoint failed: {error}");
            format!("; budget-stop checkpoint failed: {error}")
        }
    }
}

/// MAMBO-3-55, MAMBO-3-58: write one planning-shipped file set into the
/// take's workspace at the declared repo-relative paths, verbatim, before
/// the builder's first turn. Returns the paths written, in the artifact's
/// canonical order, for the lifecycle event. `kind` names the artifact in
/// any diagnostic; no file content ever reaches one.
fn materialize_shipped_files(
    workspace: &Path,
    kind: &str,
    files: &[planning_artifact::ShippedFile],
) -> Result<Vec<String>, ExecutionFailure> {
    let tooling = |detail: String| ExecutionFailure::new(FailureTaxonomy::Tooling, detail);
    let mut written = Vec::with_capacity(files.len());
    for file in files {
        let path = workspace.join(&file.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| tooling(format!("cannot create {kind} dir: {error}")))?;
        }
        fs::write(&path, file.content.as_bytes()).map_err(|error| {
            tooling(format!("cannot write {kind} file {:?}: {error}", file.path))
        })?;
        written.push(file.path.clone());
    }
    Ok(written)
}

#[expect(
    clippy::too_many_lines,
    reason = "single auditable lifecycle sequence; splitting would scatter the ordered protocol"
)]
fn execute(
    request: &ExecutionRequest<'_>,
    prepared: &Prepared,
    deps: &mut ExecutionDeps<'_>,
    lifecycle: &mut LifecycleState,
) -> Result<ExecutionReport, ExecutionFailure> {
    let contract = request.contract;
    let stage = prepared.stage;
    let tooling = |detail: String| ExecutionFailure::new(FailureTaxonomy::Tooling, detail);

    // Workspace: clean checkout at the pinned base.
    let workspace = deps.sandbox.provision().map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Tooling,
            format!("provision failed: {error}"),
        )
    })?;
    lifecycle.provisioned = true;
    deps.events.record(ExecutionEvent::WorkspaceProvisioned);

    // Patch materialization happens BEFORE workload launch. The head after
    // materialization is the stage baseline a budget-stop checkpoint
    // measures work-in-progress against (MAMBO-6-04): the pinned base for
    // the code stage, the materialized patch head for the others.
    let mut checkpoint_baseline = request.pinned_base.clone();
    if let Some(bundle) = prepared.bundle.as_deref() {
        let head = gitops::materialize_patch(&workspace, &request.pinned_base, bundle)
            .map_err(|error| tooling(format!("patch materialization failed: {error}")))?;
        checkpoint_baseline.clone_from(&head);
        deps.events
            .record(ExecutionEvent::PatchMaterialized { head });
    }

    // MAMBO-6-04: a budget re-arm retry resumes the code stage over the
    // dead take's budget-stop checkpoint. Fail-open to the fresh base: a
    // missing or unreachable checkpoint is an operator-visible fallback
    // note, never a stage failure. The checkpoint baseline deliberately
    // stays the pinned base, so a repeat budget stop re-checkpoints the
    // carried-forward work under this take's own branch.
    let mut resumed_checkpoint: Option<String> = None;
    if let Some(resume) = request.resume_checkpoint.as_deref() {
        match gitops::checkout_detached(&workspace, resume) {
            Ok(()) => {
                deps.events.record(ExecutionEvent::CheckpointResumed {
                    head: resume.to_owned(),
                });
                resumed_checkpoint = Some(resume.to_owned());
            }
            Err(error) => {
                let detail = format!(
                    "budget-stop checkpoint {resume} is unavailable ({error}); \
                     resuming from the fresh pinned base"
                );
                eprintln!("checkpoint resume fallback: {detail}");
                deps.events
                    .record(ExecutionEvent::CheckpointResumeFallback { detail });
            }
        }
    }

    // SALSA-3-40: early declaration validation. Before anything launches,
    // the deterministic test stage runs the SAME guard publish admission
    // enforces (`declarations::evaluate`, re-exported as `gh::admission`)
    // over the materialized diff. An undeclared guarded change fails
    // cheaply here — a FAIL test report carrying the guard's refusal text
    // verbatim routes into the fix loop — instead of surfacing at
    // post-acceptance publish admission.
    if stage == ExecStage::Test
        && let Some(refusal) = declarations_precheck(&workspace, &request.pinned_base)?
    {
        let message = format!(
            "declaration pre-check refused the candidate before any test ran \
             (publish admission would refuse it identically): {refusal}\n\
             Author `{path}` at the repository root declaring EXACTLY the \
             listed paths and categories, with `base` set to the pinned \
             base, and commit it with the change.",
            path = declarations::DECLARATIONS_PATH,
        );
        return persist_test_report(deps, &workspace, &[], Some(message), None);
    }

    // Materialize auxiliary inputs for the agent.
    if !prepared.aux_inputs.is_empty() {
        let input_dir = workspace.join(INPUT_DIR);
        fs::create_dir_all(&input_dir)
            .map_err(|error| tooling(format!("cannot create input dir: {error}")))?;
        for (name, content) in &prepared.aux_inputs {
            let path = input_dir.join(name);
            // MAMBO-3-52: input names may carry one directory level
            // (`prior-take-findings/01.json`); flat names are unaffected.
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|error| tooling(format!("cannot create input dir: {error}")))?;
            }
            fs::write(&path, content)
                .map_err(|error| tooling(format!("cannot write input {name:?}: {error}")))?;
        }
    }

    // MAMBO-3-55, MAMBO-3-58: materialize the shipped planning contracts
    // at their declared repo-relative paths, so the builder opens the
    // stage against a workspace whose failing tests are already the
    // behavior contract and whose skeleton is already the architecture.
    // The bytes are the artifacts' bytes; the verify stage re-derives the
    // same content addresses (spec) and public surface (skeleton) from
    // the candidate and fails any drift.
    if stage == ExecStage::Code {
        if !prepared.harness_spec.is_empty() {
            let files = materialize_shipped_files(
                &workspace,
                harness_spec::SCHEMA_VERSION,
                &prepared.harness_spec,
            )?;
            deps.events
                .record(ExecutionEvent::HarnessSpecMaterialized { files });
        }
        if !prepared.skeleton.is_empty() {
            let files = materialize_shipped_files(
                &workspace,
                skeleton::SCHEMA_VERSION,
                &prepared.skeleton,
            )?;
            deps.events
                .record(ExecutionEvent::SkeletonMaterialized { files });
        }
    }

    let identity = StageIdentityValues {
        request_id: contract.request_id.to_string(),
        stage_id: contract.stage_id.to_string(),
        stage_name: contract.name.as_str().to_owned(),
    };

    // Facade registration: probabilistic stages only. The deterministic
    // test path constructs no facade, no token, no model configuration —
    // and no gateway allow in its proxy policy.
    let mut gateway: Option<GatewayEndpoint> = None;
    if stage.is_probabilistic() {
        let budget = StageBudget {
            cost_usd: contract.budgets.cost_usd.unwrap_or_default(),
            wall_time_seconds: contract.budgets.wall_time_seconds,
            max_agent_turns: contract.budgets.max_agent_turns.unwrap_or_default(),
        };
        let lease = deps
            .facade
            .register(
                &identity,
                budget,
                request.remaining_request_usd,
                u32::from(contract.retry.max_attempts),
            )
            .map_err(|error| match error {
                FacadeRegisterError::Budget(stop) => ExecutionFailure::new(
                    budget_taxonomy(stop),
                    "facade registration refused by budget admission".to_owned(),
                ),
                FacadeRegisterError::Other(detail) => {
                    tooling(format!("facade registration failed: {detail}"))
                }
            })?;
        // SALSA-2-21: the facade advertises its host-local bind address;
        // from inside the sandbox the gateway is reachable only as the
        // configured sandbox host at the facade's actually-bound port. The
        // lease the agent sees carries the container-visible URL; the
        // host:port pair also becomes the stage proxy's gateway allow.
        let host = request
            .gateway_sandbox_host
            .as_deref()
            .expect("validated probabilistic stage carries a gateway host");
        let port = facade_port(&lease.base_url).map_err(|detail| {
            tooling(format!(
                "cannot derive the facade port from the registration base URL: {detail}"
            ))
        })?;
        let endpoint = GatewayEndpoint::new(host, port)
            .map_err(|error| tooling(format!("invalid gateway endpoint: {error}")))?;
        lifecycle.lease = Some(FacadeLease {
            base_url: format!("http://{host}:{port}/v1"),
            ..lease
        });
        gateway = Some(endpoint);
        deps.events.record(ExecutionEvent::FacadeRegistered);
    }

    let environment = lifecycle
        .lease
        .as_ref()
        .map_or_else(BTreeMap::new, |lease| {
            harness_environment(request.harness, lease, &identity)
        });

    // SALSA-3-42: live transcript tail for probabilistic stages only.
    // Opening is best-effort (a store that cannot open yields `None` and
    // the stage proceeds exactly as before); every chunk is redacted with
    // the full credential set the runner knows — the facade token plus
    // every credential-class value in the stage environment.
    let transcript_tail = if stage.is_probabilistic() {
        deps.transcripts.open(&identity).map(|sink| {
            let token = lifecycle.lease.as_ref().map(|lease| lease.token.as_str());
            TranscriptTail::new(sink, TranscriptRedactor::for_stage(&environment, token))
        })
    } else {
        None
    };
    let transcript_degradation = transcript_tail.as_ref().map(TranscriptTail::degradation);

    // THE deadline: established exactly once, immediately before launch.
    let deadline = Instant::now() + Duration::from_secs(contract.budgets.wall_time_seconds);

    deps.events.record(ExecutionEvent::SandboxLaunchStarted);
    match deps
        .sandbox
        .launch_until(&environment, deadline, gateway.as_ref())
    {
        Ok(()) => deps.events.record(ExecutionEvent::SandboxLaunched),
        Err(SandboxError::Timeout { .. }) => {
            // No workload started; sandbox cleaned its partial resources.
            deps.events.record(ExecutionEvent::SandboxLaunchTimeout);
            deps.events
                .record(ExecutionEvent::SandboxLaunchCleanupCompleted);
            return Err(ExecutionFailure::new(
                FailureTaxonomy::BudgetWallTimeCap,
                "sandbox launch timed out at the stage deadline",
            ));
        }
        Err(error) => {
            return Err(tooling(format!("sandbox launch failed: {error}")));
        }
    }

    // Workload: shell-free asynchronous docker exec, supervised against the
    // same deadline (never synchronously awaited at start).
    let container = deps.sandbox.container_name();

    // Observations. Deterministic stages — test (SALSA-3-43) and verify
    // (MAMBO-3-49): the resolved ordered command list runs strictly in
    // order, each command supervised against the SAME stage deadline; the
    // first non-zero exit stops the sequence. Agent stages: the single
    // probabilistic workload exit.
    let mut test_runs: Vec<CommandRun> = Vec::new();
    // MAMBO-V2-03: per physical run, parallel to `test_runs` in bar
    // mode — the clause it belongs to and the 0-based retry index.
    let mut clause_annotations: Vec<(bar::BarClause, u32)> = Vec::new();
    // MAMBO-V2-03: the QA bar's assessment of this round — per-clause
    // outcomes, the verify-receipt conjunct, and the divergence record.
    // None for legacy clause-less lists and for every non-test stage.
    let mut bar_assessment: Option<BarAssessment> = None;
    let mut exited: Option<AgentExit> = None;
    let mut workload_timed_out = false;
    // MAMBO-3-50: verify-stage test-integrity guard outcomes — the
    // machine-readable findings (any finding fails the stage) and the
    // inventory listing runs recorded for the report's audit trail.
    let mut guard_findings: Vec<verify_guards::GuardFinding> = Vec::new();
    let mut inventory_runs: Vec<CommandRun> = Vec::new();
    // MAMBO-3-51: the mutation plane's audit trail — its command runs and
    // the report's `mutation` section (skip reasons are stated, never
    // implied; the plane only runs after every earlier plane passed).
    let mut mutation_runs: Vec<CommandRun> = Vec::new();
    let mut mutation_report =
        serde_json::json!({"status": "skipped", "reason": "prior verify planes did not pass"});

    if !stage.is_probabilistic() {
        let raw_commands: Vec<adapters::BarCommand> = if stage == ExecStage::Test {
            prepared
                .test_commands
                .clone()
                .expect("validated test stage carries test commands")
        } else {
            prepared
                .verify_commands
                .as_ref()
                .expect("validated verify stage carries verify commands")
                .commands
                .iter()
                .map(|command| adapters::BarCommand {
                    command: command.clone(),
                    clause: None,
                })
                .collect()
        };
        let touched_for_scope: Vec<String> = gitops::export_diff(&workspace, &request.pinned_base)
            .map(|bytes| {
                verify_guards::parse_unified_diff(&String::from_utf8_lossy(&bytes))
                    .into_iter()
                    .flat_map(|file| file.touched)
                    .collect()
            })
            .unwrap_or_default();
        let mut commands = verify_guards::scope_commands_to_touched_products(
            raw_commands,
            |entry| &entry.command.cwd,
            |entry| entry.clause.is_some(),
            &touched_for_scope,
        );
        // When `verify` runs on a product-only diff whose product is not yet
        // listed in `verification-profiles.v1.toml` (e.g. a new v5 product),
        // `scope_commands_to_touched_products` falls back to the Rust profile.
        // Prefer that product's registered commands from `test-commands.v2.toml`
        // so new products never waste ~4 min/slice compiling untouched Rust crates.
        if stage == ExecStage::Verify
            && let Some(roots) = verify_guards::product_only_roots(&touched_for_scope)
            && !commands.iter().any(|entry| {
                let cwd = entry.command.cwd.trim_end_matches('/');
                roots
                    .iter()
                    .any(|root| cwd == root || cwd.starts_with(&format!("{root}/")))
            })
            && let Some(product_cmds) = verify_guards::product_verify_commands_from_test_registry(
                &workspace,
                &touched_for_scope,
            )
        {
            commands = product_cmds
                .into_iter()
                .map(|command| adapters::BarCommand {
                    command,
                    clause: None,
                })
                .collect();
        }
        let executed_verify_commands: Vec<adapters::TestCommand> =
            commands.iter().map(|entry| entry.command.clone()).collect();
        // MAMBO-V2-03: a clause on any entry means a clause on EVERY
        // entry (the parser enforces all-or-none) — the list is a v2 QA
        // bar: every clause executes with its bounded retries, no
        // first-failure stop. A clause-less list keeps the legacy
        // first-non-zero-exit-stops semantics bit-identically.
        let bar_mode = commands.iter().any(|entry| entry.clause.is_some());
        'commands: for entry in commands {
            let declared_retries = entry
                .clause
                .as_ref()
                .map_or(0u32, |clause| u32::from(clause.retries));
            let mut retry = 0u32;
            let final_success = loop {
                let argv = adapters::test_exec_argv(&container, &entry.command);
                // Deterministic stages never open a transcript.
                let mut child = deps
                    .supervisor
                    .start(&argv, None)
                    .map_err(|error| tooling(format!("workload start failed: {error}")))?;
                deps.events.record(ExecutionEvent::WorkloadExecStarted);
                let started = Instant::now();
                let wait = match child.wait_until(deadline) {
                    Ok(wait) => wait,
                    Err(error) => {
                        let _ = child.terminate();
                        return Err(tooling(format!("workload supervision failed: {error}")));
                    }
                };
                match wait {
                    WorkloadWait::DeadlineExpired => {
                        deps.events.record(ExecutionEvent::WorkloadExecTimeout);
                        if let Err(error) = child.terminate() {
                            lifecycle
                                .cleanup_errors
                                .push(format!("workload termination failed: {error}"));
                        }
                        deps.events.record(ExecutionEvent::WorkloadExecTerminated);
                        workload_timed_out = true;
                        break 'commands;
                    }
                    WorkloadWait::Exited {
                        success,
                        exit_code,
                        stdout,
                        stderr,
                    } => {
                        test_runs.push(CommandRun {
                            command: entry.command.clone(),
                            success,
                            exit_code,
                            duration: started.elapsed(),
                            stdout,
                            stderr,
                        });
                        if let Some(clause) = entry.clause.clone() {
                            clause_annotations.push((clause, retry));
                        }
                        if success {
                            break true;
                        }
                        if retry < declared_retries {
                            retry += 1;
                            continue;
                        }
                        break false;
                    }
                }
            };
            if !final_success && !bar_mode {
                break; // legacy: first failure stops the sequence
            }
        }
        if !workload_timed_out {
            let all_passed = test_runs.iter().all(|run| run.success);
            // MAMBO-3-50: the test-integrity guards run INSIDE verify,
            // strictly AFTER the green-and-clean commands all passed (a
            // red suite already fails the stage; the guards decide whether
            // green is honest). They run before quiescence because the
            // inventory listings execute in the live sandbox.
            if stage == ExecStage::Verify && all_passed {
                (guard_findings, inventory_runs) = run_verify_guards(
                    request,
                    prepared,
                    deps,
                    &workspace,
                    &container,
                    &executed_verify_commands,
                    deadline,
                )?;
                // MAMBO-3-51: the mutation plane runs last, only once the
                // MAMBO-3-49 commands and MAMBO-3-50 guards all passed.
                if guard_findings.is_empty() {
                    let outcome =
                        run_mutation_plane(prepared, deps, &workspace, &container, deadline)?;
                    guard_findings.extend(outcome.findings);
                    mutation_runs = outcome.runs;
                    mutation_report = outcome.report;
                }
            }
            // MAMBO-V2-03: assess the QA bar once every clause has run.
            // `bar-met` is a conjunction — ALL QA-class clauses pass AND
            // a passing verify receipt names this exact candidate tree.
            if bar_mode && stage == ExecStage::Test {
                bar_assessment = Some(assess_bar(request, &test_runs, &clause_annotations));
            }
            deps.events.record(if stage == ExecStage::Test {
                ExecutionEvent::TestCompleted {
                    success: bar_assessment
                        .as_ref()
                        .map_or(all_passed, BarAssessment::bar_met),
                }
            } else {
                ExecutionEvent::VerifyCompleted {
                    success: all_passed && guard_findings.is_empty(),
                }
            });
        }
    } else {
        let argv = {
            let lease = lifecycle
                .lease
                .as_ref()
                .expect("probabilistic stage holds a facade lease");
            let input_names: Vec<String> = prepared.aux_inputs.keys().cloned().collect();
            // SALSA-3-40: code/fix instructions carry the declarations
            // contract when the materialized diff touches guard-policed
            // paths. Advisory only — enforcement stays fail-closed at the
            // test-stage pre-check and at publish admission — so findings
            // computation degrades to empty on any error.
            let declaration_findings = if matches!(stage, ExecStage::Code | ExecStage::Fix) {
                workspace_declaration_findings(&workspace, &request.pinned_base)
            } else {
                BTreeMap::new()
            };
            let mut instructions = adapters::build_instructions(
                contract.name.as_str(),
                prepared.skill.as_deref().unwrap_or_default(),
                &input_names,
                &request.pinned_base,
                &declaration_findings,
                resumed_checkpoint.as_deref(),
            );
            if stage == ExecStage::Review
                && let Ok(diff_bytes) = gitops::export_diff(&workspace, &request.pinned_base)
            {
                adapters::append_review_diff(
                    &mut instructions,
                    &diff_bytes,
                    adapters::REVIEW_INLINE_DIFF_CAP_BYTES,
                );
            }
            deps.events.record(ExecutionEvent::HarnessSelected {
                harness: request.harness.id().to_owned(),
            });
            // Same instructions, same review protocol, same facade lease:
            // the harness changes only how the agent process launches
            // (ADR-0003 seam).
            harness_argv(
                request.harness,
                &container,
                lease,
                contract.budgets.max_agent_turns,
                &instructions,
            )
        };
        let mut child = deps
            .supervisor
            .start(&argv, transcript_tail)
            .map_err(|error| tooling(format!("workload start failed: {error}")))?;
        deps.events.record(ExecutionEvent::WorkloadExecStarted);

        let wait = match child.wait_until(deadline) {
            Ok(wait) => wait,
            Err(error) => {
                let _ = child.terminate();
                return Err(tooling(format!("workload supervision failed: {error}")));
            }
        };

        match wait {
            WorkloadWait::DeadlineExpired => {
                deps.events.record(ExecutionEvent::WorkloadExecTimeout);
                if let Err(error) = child.terminate() {
                    lifecycle
                        .cleanup_errors
                        .push(format!("workload termination failed: {error}"));
                }
                deps.events.record(ExecutionEvent::WorkloadExecTerminated);
                workload_timed_out = true;
            }
            WorkloadWait::Exited {
                success,
                exit_code,
                stdout,
                stderr,
            } => {
                deps.events
                    .record(ExecutionEvent::AgentCompleted { success });
                exited = Some(AgentExit {
                    success,
                    exit_code,
                    stdout,
                    stderr,
                });
            }
        }
    }

    // SALSA-3-42: a degraded transcript capture is a span event, never a
    // stage failure (fire-and-forget posture). Read after the workload
    // observation — the exited path has joined the drain, so the latch is
    // final; the timeout path reads best-effort.
    if let Some(handle) = transcript_degradation
        && let Some(detail) = handle.lock().ok().and_then(|slot| slot.clone())
    {
        deps.events
            .record(ExecutionEvent::TranscriptWriteDegraded { detail });
    }

    // Quiescence against the same deadline: runtime removed, workspace
    // retained. No artifact is read or written before this succeeds.
    let completion = deps
        .sandbox
        .wait_and_quiesce_until(deadline)
        .map_err(|error| tooling(format!("quiescence failed: {error}")))?;
    deps.events.record(ExecutionEvent::SandboxQuiesced {
        timed_out: completion == StageCompletion::TimedOut,
    });

    // The registration window ends before any export leaves the workspace.
    revoke_now(deps, lifecycle);

    let timed_out = workload_timed_out || completion == StageCompletion::TimedOut;
    if timed_out {
        let mut failure = ExecutionFailure::new(
            FailureTaxonomy::BudgetWallTimeCap,
            "stage deadline expired during workload execution",
        );
        // Authorized best-effort export from the retained workspace —
        // BEFORE the checkpoint commit, so no exported artifact ever
        // derives from a checkpoint commit (MAMBO-6-04 §2.1).
        if matches!(stage, ExecStage::Code | ExecStage::Fix) {
            failure.exported = best_effort_export(&workspace, &request.pinned_base, deps);
        }
        if stage.is_probabilistic() {
            failure.detail.push_str(&budget_stop_note(
                &workspace,
                contract,
                &checkpoint_baseline,
                "BudgetWallTimeCap",
                deps.events,
            ));
        }
        return Err(failure);
    }

    // Deterministic verdicts come from the exit statuses: pass requires
    // every command in the ordered list to succeed (SALSA-3-43 test,
    // MAMBO-3-49 verify).
    if stage == ExecStage::Test {
        return persist_test_report(deps, &workspace, &test_runs, None, bar_assessment);
    }
    if stage == ExecStage::Verify {
        let profile = prepared
            .verify_commands
            .as_ref()
            .expect("validated verify stage carries verify commands")
            .profile
            .clone();
        return persist_verify_report(
            deps,
            &profile,
            &test_runs,
            &inventory_runs,
            &guard_findings,
            &mutation_runs,
            &mutation_report,
        );
    }
    let AgentExit {
        success,
        exit_code,
        stdout,
        stderr,
    } = exited.expect("non-timeout agent path carries an exit observation");

    // Operator-facing transcript of the probabilistic workload: without
    // this the agent's reasoning is unrecoverable after the workspace is
    // destroyed (the dogfood's hardest-won lesson). Logged, not persisted
    // as an artifact, pending a dedicated observability ticket.
    eprintln!(
        "=== workload transcript (exit {exit_code:?}) ===\n--- stdout ---\n{}\n--- stderr ---\n{}\n=== end workload transcript ===",
        String::from_utf8_lossy(&stdout),
        String::from_utf8_lossy(&stderr)
    );

    // Probabilistic agent failure: budget-stop taxonomy when the facade
    // recorded one, substantive otherwise. Gap #88 Part A: a budget-
    // terminal defect leads with the budget-stop cause and the recorded
    // consumption — the stop is the cause, the exit and stderr are fallout.
    if !success {
        let budget_stop = lifecycle
            .revocation
            .as_ref()
            .and_then(|stop| stop.budget_stop.clone());
        let stopped_on_budget = budget_stop.is_some();
        let requests_served = lifecycle
            .revocation
            .as_ref()
            .map_or(0, |stop| stop.requests_served);
        let mut detail = agent_failure_detail(
            budget_stop.as_ref(),
            requests_served,
            exit_code,
            &stdout,
            &stderr,
        );
        let taxonomy = budget_stop.map_or(FailureTaxonomy::Substantive, budget_taxonomy);
        // MAMBO-6-04: a budget stop preserves the workspace WIP as a
        // marked checkpoint commit; the escalation detail carries the
        // checkpoint ref (or says there was nothing to preserve).
        if stopped_on_budget {
            detail.push_str(&budget_stop_note(
                &workspace,
                contract,
                &checkpoint_baseline,
                &format!("{taxonomy:?}"),
                deps.events,
            ));
        }
        return Err(ExecutionFailure::new(taxonomy, detail));
    }

    let requests_served = lifecycle
        .revocation
        .as_ref()
        .map_or(0, |stop| stop.requests_served);
    match stage {
        ExecStage::Code => {
            let (artifacts, head) =
                export_patch_outputs(&workspace, &request.pinned_base, deps, false)?;
            Ok(ExecutionReport {
                verdict: StageVerdict::Report,
                artifacts,
                head: Some(head),
                requests_served,
                measures: Vec::new(),
            })
        }
        ExecStage::Fix => {
            let (artifacts, head) =
                export_patch_outputs(&workspace, &request.pinned_base, deps, true)?;
            Ok(ExecutionReport {
                verdict: StageVerdict::Report,
                artifacts,
                head: Some(head),
                requests_served,
                measures: Vec::new(),
            })
        }
        ExecStage::Review => persist_review_outputs(
            contract,
            &workspace,
            &checkpoint_baseline,
            deps,
            requests_served,
        ),
        ExecStage::Test | ExecStage::Verify => unreachable!("handled above"),
    }
}

fn put_artifact(
    deps: &mut ExecutionDeps<'_>,
    name: &str,
    content: &[u8],
    media_type: &str,
) -> Result<StageArtifact, ExecutionFailure> {
    deps.events.record(ExecutionEvent::ArtifactExported {
        name: name.to_owned(),
    });
    let digest = deps.cas.put(content, media_type).map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Tooling,
            format!("cannot persist {name}: {error}"),
        )
    })?;
    deps.events.record(ExecutionEvent::CasPersisted {
        name: name.to_owned(),
        digest: digest.clone(),
    });
    Ok(StageArtifact {
        name: name.to_owned(),
        digest,
    })
}

fn export_patch_outputs(
    workspace: &Path,
    pinned_base: &str,
    deps: &mut ExecutionDeps<'_>,
    with_diff: bool,
) -> Result<(Vec<StageArtifact>, String), ExecutionFailure> {
    let head = gitops::rev_parse_head(workspace).map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Tooling,
            format!("cannot read HEAD: {error}"),
        )
    })?;
    if head == pinned_base {
        return Err(ExecutionFailure::new(
            FailureTaxonomy::Substantive,
            "workload produced no commit beyond the pinned base",
        ));
    }
    let exported = gitops::export_bundle(workspace, pinned_base).map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Tooling,
            format!("bundle export failed: {error}"),
        )
    })?;
    let mut artifacts = vec![put_artifact(
        deps,
        PATCH_ARTIFACT,
        &exported.bundle,
        BUNDLE_MEDIA_TYPE,
    )?];
    if with_diff {
        let diff = gitops::export_diff(workspace, pinned_base).map_err(|error| {
            ExecutionFailure::new(
                FailureTaxonomy::Tooling,
                format!("diff export failed: {error}"),
            )
        })?;
        artifacts.push(put_artifact(
            deps,
            PATCH_DIFF_ARTIFACT,
            &diff,
            DIFF_MEDIA_TYPE,
        )?);
    }
    Ok((artifacts, exported.head))
}

fn best_effort_export(
    workspace: &Path,
    pinned_base: &str,
    deps: &mut ExecutionDeps<'_>,
) -> Vec<StageArtifact> {
    let Ok(head) = gitops::rev_parse_head(workspace) else {
        return Vec::new();
    };
    if head == pinned_base {
        return Vec::new();
    }
    let Ok(exported) = gitops::export_bundle(workspace, pinned_base) else {
        return Vec::new();
    };
    match put_artifact(deps, PATCH_ARTIFACT, &exported.bundle, BUNDLE_MEDIA_TYPE) {
        Ok(artifact) => vec![artifact],
        Err(_) => Vec::new(),
    }
}

fn persist_review_outputs(
    contract: &StageContract,
    workspace: &Path,
    reviewed_commit: &str,
    deps: &mut ExecutionDeps<'_>,
    requests_served: u64,
) -> Result<ExecutionReport, ExecutionFailure> {
    if contract.verdict_spec.kind != VerdictKind::GoHold {
        return Err(ExecutionFailure::new(
            FailureTaxonomy::Tooling,
            "review contract must carry a go-hold verdict spec",
        ));
    }
    let outputs = adapters::read_review_outputs(workspace)
        .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Format, error))?;
    // Deterministic citation grounding (`crate::grounding`): verify each
    // blocking finding's file citations against the workload tree at the
    // reviewed commit (the materialized patch head) BEFORE the verdict is
    // reported to the routing machine. Fabricated citations demote the
    // finding (marked, preserved verbatim in the persisted artifact); a
    // HOLD whose blocking findings are ALL ungrounded demotes to GO. The
    // probe reads committed bytes (`git show <commit>:<path>`), never the
    // working tree, and fails open on git trouble.
    let grounded =
        grounding::ground_review_findings(&outputs.findings_json, outputs.verdict, &mut |path| {
            match gitops::show_file(workspace, reviewed_commit, path) {
                Ok(Some(content)) => grounding::FileProbe::Lines(grounding::count_lines(&content)),
                Ok(None) => grounding::FileProbe::Missing,
                Err(_) => grounding::FileProbe::Unknown,
            }
        });
    if grounded.ungrounded_findings > 0 {
        deps.events
            .record(ExecutionEvent::ReviewFindingsUngrounded {
                blocking: grounded.blocking_findings,
                ungrounded: grounded.ungrounded_findings,
                verdict_demoted: grounded.verdict_demoted,
            });
    }
    let review = put_artifact(deps, REVIEW_ARTIFACT, &outputs.review_md, REVIEW_MEDIA_TYPE)?;
    let findings = put_artifact(
        deps,
        REVIEW_FINDINGS_ARTIFACT,
        &grounded.findings_json,
        JSON_MEDIA_TYPE,
    )?;
    let verdict = match grounded.verdict {
        adapters::ReviewVerdict::Go => StageVerdict::Go,
        adapters::ReviewVerdict::Hold => StageVerdict::Hold,
    };
    Ok(ExecutionReport {
        verdict,
        artifacts: vec![review, findings],
        head: None,
        requests_served,
        measures: Vec::new(),
    })
}

/// SALSA-3-40: the test stage's early declaration validation. Exports the
/// pinned-base and candidate `HEAD` trees from the workspace and runs the
/// shared publish guard (`declarations::evaluate`) over them. `Ok(Some(_))`
/// carries the guard's refusal text verbatim; `Ok(None)` admits the
/// candidate for test execution.
fn declarations_precheck(
    workspace: &Path,
    pinned_base: &str,
) -> Result<Option<String>, ExecutionFailure> {
    let head = gitops::rev_parse_head(workspace).map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Tooling,
            format!("cannot resolve workspace HEAD: {error}"),
        )
    })?;
    let base = validated_tree_at(workspace, pinned_base, "pinned-base")?;
    let result = validated_tree_at(workspace, &head, "candidate")?;
    Ok(declarations::evaluate(pinned_base, &base.files, &result).err())
}

/// SALSA-3-40: guard-policed findings of the materialized workspace diff,
/// for rendering the declarations contract into code/fix instructions.
/// Advisory only, so every error degrades to "no findings": the pre-check
/// and publish admission remain the fail-closed enforcement points.
fn workspace_declaration_findings(
    workspace: &Path,
    pinned_base: &str,
) -> BTreeMap<String, BTreeSet<String>> {
    let Ok(head) = gitops::rev_parse_head(workspace) else {
        return BTreeMap::new();
    };
    if head == pinned_base {
        return BTreeMap::new();
    }
    let (Ok(base), Ok(result)) = (
        validated_tree_at(workspace, pinned_base, "pinned-base"),
        validated_tree_at(workspace, &head, "candidate"),
    ) else {
        return BTreeMap::new();
    };
    declarations::guarded_findings(&base.files, &result.files).unwrap_or_default()
}

/// One commit's tree snapshot through the same `git archive` export,
/// canonicalization, and strict validation path result-tree capture uses.
fn validated_tree_at(
    workspace: &Path,
    commit: &str,
    what: &str,
) -> Result<ValidatedTree, ExecutionFailure> {
    let archive = gitops::export_archive(workspace, commit).map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Tooling,
            format!("{what} tree archive export failed: {error}"),
        )
    })?;
    let archive = crate::archive::canonicalize_modes(&archive).map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Substantive,
            format!("{what} tree mode canonicalization failed: {error}"),
        )
    })?;
    crate::archive::validate_archive(&archive).map_err(|error| {
        ExecutionFailure::new(
            FailureTaxonomy::Substantive,
            format!("{what} tree is unpublishable: {error}"),
        )
    })
}

/// Deterministic tail of a command's output stream for the
/// `test-report.v2` artifact: last 200 lines, capped at 16 KiB.
fn report_tail(bytes: &[u8]) -> String {
    const MAX_LINES: usize = 200;
    const MAX_BYTES: usize = 16 * 1024;
    let text = String::from_utf8_lossy(bytes);
    let mut lines: Vec<&str> = text.lines().rev().take(MAX_LINES).collect();
    lines.reverse();
    let tail = lines.join("\n");
    if tail.len() <= MAX_BYTES {
        return tail;
    }
    let start = tail.len() - MAX_BYTES;
    let boundary = (start..tail.len())
        .find(|index| tail.is_char_boundary(*index))
        .unwrap_or(tail.len());
    tail[boundary..].to_owned()
}

/// Persist the `test-report.v2` stage artifact (SALSA-3-43): the ordered
/// per-command observations plus an explicit `failure` detail naming the
/// failing command's identity (or the declarations-precheck refusal, which
/// carries no runs). For a legacy clause-less list the overall verdict is
/// `pass` only when at least one command ran and every command succeeded.
/// For a v2 QA bar (MAMBO-V2-03) the verdict is `bar-met`: ALL QA-class
/// clauses pass AND a passing verify receipt names the candidate tree —
/// the report then additionally carries per-run clause annotations, the
/// `bar` section (provenance `test`, consumed downstream by the fix
/// round), the attempt-scoped envelope measures, and the CAS-persisted
/// continuity ledger.
#[expect(clippy::too_many_lines)]
fn persist_test_report(
    deps: &mut ExecutionDeps<'_>,
    workspace: &Path,
    runs: &[CommandRun],
    refusal: Option<String>,
    assessment: Option<BarAssessment>,
) -> Result<ExecutionReport, ExecutionFailure> {
    let failure = refusal.or_else(|| {
        if let Some(assessment) = &assessment {
            // Bar mode: every clause ran; the failure detail names every
            // failing clause, or the receipt refusal when the clauses
            // are green but the conjunct is not satisfied.
            if assessment.bar_met() {
                return None;
            }
            let failing: Vec<String> = assessment
                .outcomes
                .iter()
                .filter(|outcome| !outcome.passed)
                .map(|outcome| format!("{} ({})", outcome.clause.id, outcome.clause.class.as_str()))
                .collect();
            if failing.is_empty() {
                let reason = assessment
                    .receipt
                    .as_ref()
                    .expect_err("bar not met with green clauses means the receipt refused");
                return Some(format!(
                    "all QA-class bar clauses passed but the verify-receipt \
                     conjunct refused: {reason}"
                ));
            }
            return Some(format!(
                "QA bar not met: clause(s) {} failed after bounded retries",
                failing.join(", ")
            ));
        }
        runs.iter()
            .enumerate()
            .find(|(_, run)| !run.success)
            .map(|(index, run)| {
                format!(
                    "command {} ({:?} in {:?}) failed with {}; subsequent \
                     commands did not run",
                    index + 1,
                    run.command.argv,
                    run.command.cwd,
                    run.exit_code
                        .map_or_else(|| "a signal".to_owned(), |code| format!("exit code {code}")),
                )
            })
    });
    let success = failure.is_none() && !runs.is_empty();
    let verdict = if success {
        StageVerdict::Pass
    } else {
        StageVerdict::Fail
    };
    let commands: Vec<serde_json::Value> = runs
        .iter()
        .enumerate()
        .map(|(index, run)| {
            let mut entry = serde_json::json!({
                "argv": run.command.argv,
                "cwd": run.command.cwd,
                "exit_code": run.exit_code,
                "verdict": if run.success { "pass" } else { "fail" },
                "stdout_tail": report_tail(&run.stdout),
                "stderr_tail": report_tail(&run.stderr),
            });
            // Bar mode: annotate each physical run with its clause
            // identity and retry index, so the raw failing-clause output
            // (the tails above) returns to the fix round attributable.
            if let Some((clause, retry)) = assessment
                .as_ref()
                .and_then(|assessment| assessment.annotations.get(index))
            {
                entry["clause"] = serde_json::json!({
                    "id": clause.id,
                    "class": clause.class.as_str(),
                    "retry": retry,
                });
            }
            entry
        })
        .collect();
    let mut report_json = serde_json::json!({
        "schema_version": "test-report.v2",
        "verdict": if success { "pass" } else { "fail" },
        "commands": commands,
        "failure": failure,
    });
    // MAMBO-V2-03: measures destined for outcome.measures only (stage
    // records stay closed) — per-clause outcomes, divergence, and the
    // continuity-ledger digest, all attempt-scoped flat strings.
    let mut measures: Vec<String> = Vec::new();
    if let Some(assessment) = &assessment {
        let bar_met = assessment.bar_met();
        let receipt_json = match &assessment.receipt {
            Ok(report) => serde_json::json!({"satisfied": true, "report": report}),
            Err(reason) => serde_json::json!({"satisfied": false, "reason": reason}),
        };
        let clauses: Vec<serde_json::Value> = assessment
            .outcomes
            .iter()
            .map(|outcome| {
                serde_json::json!({
                    "id": outcome.clause.id,
                    "class": outcome.clause.class.as_str(),
                    "outcome": outcome.outcome_value(),
                    "retries_declared": outcome.clause.retries,
                    "retries_used": outcome.retries_used,
                    "retried_pass": outcome.retried_pass(),
                })
            })
            .collect();
        // The `bar` section rides the failed report into the fix round
        // with provenance `test` (shape-compatible with the machine's
        // FixProvenance routing and the transformer's additive parse).
        report_json["bar"] = serde_json::json!({
            "provenance": "test",
            "attempt": assessment.attempt,
            "bar_met": bar_met,
            "verify_receipt": receipt_json,
            "clauses": clauses,
            "divergence": assessment.divergence,
        });
        for outcome in &assessment.outcomes {
            measures.push(outcome.measure(assessment.attempt));
        }
        measures.extend(assessment.divergence.iter().cloned());
    }
    let content = serde_json::to_vec(&report_json)
        .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Tooling, error.to_string()))?;
    let artifact = put_artifact(deps, TEST_REPORT_ARTIFACT, &content, JSON_MEDIA_TYPE)?;
    let mut artifacts = vec![artifact];
    // MAMBO-V2-03 (spec §8): the continuity ledger is CAS-persisted on
    // BOTH verdicts — a parked session resumes from evidence, not from
    // memory — and its digest rides an envelope measure.
    if let Some(assessment) = &assessment {
        let ledger = bar::continuity_ledger_json(
            assessment.attempt,
            assessment.bar_met(),
            &assessment.receipt,
            assessment.publication_branch.as_deref(),
            &assessment.probe_inventory,
            &assessment.outcomes,
            &assessment.divergence,
        );
        let ledger_bytes = serde_json::to_vec(&ledger)
            .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Tooling, error.to_string()))?;
        let ledger_artifact = put_artifact(
            deps,
            bar::CONTINUITY_LEDGER_ARTIFACT,
            &ledger_bytes,
            JSON_MEDIA_TYPE,
        )?;
        measures.push(bar::continuity_ledger_measure(
            assessment.attempt,
            &ledger_artifact.digest,
        ));
        artifacts.push(ledger_artifact);
    }
    let mut head = None;
    // Digest-after-verify (SALSA-2-11, defect 4): ONLY after a passing
    // test, while the quiesced workspace is still live and before cleanup
    // destroys it, export the tested HEAD as the canonical result tree.
    // The tested filesystem must be representable by the committed tree:
    // any mutation outside the runner-owned input/output directories
    // fails closed instead of digesting a tree the tests did not see.
    if success {
        let mutations =
            gitops::worktree_mutations(workspace, &[INPUT_DIR, OUTPUT_DIR]).map_err(|error| {
                ExecutionFailure::new(
                    FailureTaxonomy::Tooling,
                    format!("worktree status failed: {error}"),
                )
            })?;
        if !mutations.is_empty() {
            return Err(ExecutionFailure::new(
                FailureTaxonomy::Substantive,
                format!(
                    "tested worktree mutated outside runner-owned directories; the \
                     canonical result tree cannot represent the tested filesystem: {}",
                    mutations.join(", ")
                ),
            ));
        }
        let tested_head = gitops::rev_parse_head(workspace).map_err(|error| {
            ExecutionFailure::new(
                FailureTaxonomy::Tooling,
                format!("cannot read tested HEAD: {error}"),
            )
        })?;
        let archive = gitops::export_archive(workspace, &tested_head).map_err(|error| {
            ExecutionFailure::new(
                FailureTaxonomy::Tooling,
                format!("result-tree archive export failed: {error}"),
            )
        })?;
        // SALSA-3-14: convergence is a promise of publishability. Regular
        // file modes are canonicalized to the publishable set (644, or 755
        // for executables) and the SAME strict validator the publish path
        // runs (`gh::archive` re-exports this module) must accept the
        // archive BEFORE it becomes a CAS artifact — an unpublishable tree
        // deterministically fails the run here, at capture, naming the
        // offending path and mode, instead of at publish days later.
        let archive = crate::archive::canonicalize_modes(&archive).map_err(|error| {
            ExecutionFailure::new(
                FailureTaxonomy::Substantive,
                format!("result-tree mode canonicalization failed: {error}"),
            )
        })?;
        crate::archive::validate_archive(&archive).map_err(|error| {
            ExecutionFailure::new(
                FailureTaxonomy::Substantive,
                format!("result tree is unpublishable: {error}"),
            )
        })?;
        artifacts.push(put_artifact(
            deps,
            RESULT_TREE_ARTIFACT,
            &archive,
            RESULT_TREE_MEDIA_TYPE,
        )?);
        head = Some(tested_head);
    }
    Ok(ExecutionReport {
        verdict,
        artifacts,
        head,
        requests_served: 0,
        measures,
    })
}

/// MAMBO-3-50: one deterministic guard command, supervised against the
/// SAME stage deadline as every other deterministic command. A deadline
/// expiry is the stage's wall-time budget failure; the guard never
/// tolerates a half-enumerated inventory.
fn run_guard_command(
    deps: &mut ExecutionDeps<'_>,
    container: &str,
    command: &TestCommand,
    deadline: Instant,
) -> Result<CommandRun, ExecutionFailure> {
    let tooling = |detail: String| ExecutionFailure::new(FailureTaxonomy::Tooling, detail);
    let argv = adapters::test_exec_argv(container, command);
    let mut child = deps
        .supervisor
        .start(&argv, None)
        .map_err(|error| tooling(format!("workload start failed: {error}")))?;
    deps.events.record(ExecutionEvent::WorkloadExecStarted);
    let started = Instant::now();
    let wait = match child.wait_until(deadline) {
        Ok(wait) => wait,
        Err(error) => {
            let _ = child.terminate();
            return Err(tooling(format!("workload supervision failed: {error}")));
        }
    };
    match wait {
        WorkloadWait::DeadlineExpired => {
            deps.events.record(ExecutionEvent::WorkloadExecTimeout);
            let _ = child.terminate();
            deps.events.record(ExecutionEvent::WorkloadExecTerminated);
            Err(ExecutionFailure::new(
                FailureTaxonomy::BudgetWallTimeCap,
                "stage deadline expired during a deterministic verify command",
            ))
        }
        WorkloadWait::Exited {
            success,
            exit_code,
            stdout,
            stderr,
        } => Ok(CommandRun {
            command: command.clone(),
            success,
            exit_code,
            duration: started.elapsed(),
            stdout,
            stderr,
        }),
    }
}

/// MAMBO-3-50: the verify stage's test-integrity guards and
/// report-evidence lints, run AFTER the green-and-clean commands all
/// passed and BEFORE the report is assembled. Returns the machine-readable
/// findings (any finding fails the stage) plus the inventory listing runs
/// for the report's audit trail. Pure guard policy lives in
/// [`crate::verify_guards`]; this function supplies it the materialized
/// diff, the committed candidate files, the ticket's declared escape
/// hatches, and the harness's own listings at base and candidate.
fn run_verify_guards(
    request: &ExecutionRequest<'_>,
    prepared: &Prepared,
    deps: &mut ExecutionDeps<'_>,
    workspace: &Path,
    container: &str,
    executed_verify_commands: &[adapters::TestCommand],
    deadline: Instant,
) -> Result<(Vec<verify_guards::GuardFinding>, Vec<CommandRun>), ExecutionFailure> {
    let tooling = |detail: String| ExecutionFailure::new(FailureTaxonomy::Tooling, detail);
    let verify = prepared
        .verify_commands
        .as_ref()
        .expect("validated verify stage carries verify commands");
    // The guards' only escape hatches are the ticket's declarations,
    // parsed by exactly the parsers intake lint enforces (TKT014/TKT015):
    // malformed entries were findings at intake and are never honored here.
    let ticket = prepared
        .aux_inputs
        .get("ticket")
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    let authorized: BTreeSet<String> = contracts::ticket_lint::authorized_test_removals(&ticket)
        .into_iter()
        .collect();
    let deliverables: BTreeSet<String> = contracts::ticket_lint::deliverable_paths(&ticket)
        .into_iter()
        .collect();

    let mut findings = Vec::new();

    // MAMBO-3-55: the harness spec is the contract. The ticket's
    // declaration and the shipped artifact must name the same files, and
    // every shipped file must exist in the candidate with exactly the
    // bytes planning sealed — a modified, moved, or deleted spec file
    // fails the stage naming the file and the rule.
    let declared_spec: BTreeSet<String> = contracts::ticket_lint::harness_spec_files(&ticket)
        .into_iter()
        .collect();
    let shipped_spec: BTreeSet<String> = prepared
        .harness_spec
        .iter()
        .map(|file| file.path.clone())
        .collect();
    if !declared_spec.is_empty() || !shipped_spec.is_empty() {
        findings.extend(verify_guards::spec_declaration_findings(
            &declared_spec,
            &shipped_spec,
        ));
    }
    let expected_spec: BTreeMap<String, String> = prepared
        .harness_spec
        .iter()
        .map(|file| (file.path.clone(), file.digest()))
        .collect();
    let candidate_spec: BTreeMap<String, String> = prepared
        .harness_spec
        .iter()
        .filter_map(|file| {
            let bytes = fs::read(workspace.join(&file.path)).ok()?;
            Some((file.path.clone(), sha256_artifact_ref(&bytes)))
        })
        .collect();
    findings.extend(verify_guards::spec_integrity_findings(
        &expected_spec,
        &candidate_spec,
    ));

    // MAMBO-3-58: the skeleton is the architecture. Every `pub` item the
    // shipped skeleton declares must survive into the candidate with the
    // same signature; bodies and private items are the builder's
    // business. The surface is extracted from both sides by the same
    // deterministic text pass, so a finding is reproducible from the
    // bytes alone. The ticket's `Authorized skeleton changes:` block
    // (TKT019) is the only escape hatch, parsed by exactly the parser
    // intake lint enforces.
    let expected_surface: BTreeMap<String, BTreeSet<skeleton::PublicItem>> = prepared
        .skeleton
        .iter()
        .map(|file| (file.path.clone(), skeleton::public_surface(&file.content)))
        .collect();
    let candidate_surface: BTreeMap<String, BTreeSet<skeleton::PublicItem>> = prepared
        .skeleton
        .iter()
        .filter_map(|file| {
            let source = fs::read_to_string(workspace.join(&file.path)).ok()?;
            Some((file.path.clone(), skeleton::public_surface(&source)))
        })
        .collect();
    let authorized_changes: BTreeSet<String> =
        contracts::ticket_lint::authorized_skeleton_changes(&ticket)
            .into_iter()
            .collect();
    findings.extend(verify_guards::skeleton_surface_findings(
        &expected_surface,
        &candidate_surface,
        &authorized_changes,
    ));

    // Diff-based guards over the materialized candidate patch.
    let diff_bytes = gitops::export_diff(workspace, &request.pinned_base)
        .map_err(|error| tooling(format!("verify guard diff export failed: {error}")))?;
    let diff_text = String::from_utf8_lossy(&diff_bytes);
    let files = verify_guards::parse_unified_diff(&diff_text);
    findings.extend(verify_guards::suppression_findings(&files));

    let touched: BTreeSet<&str> = files
        .iter()
        .flat_map(|file| file.touched.iter())
        .map(String::as_str)
        .collect();
    let mut lint_table_changes: Vec<String> = Vec::new();
    for path in &touched {
        if path.rsplit('/').next() == Some("Cargo.toml") {
            let base = gitops::show_file(workspace, &request.pinned_base, path)
                .map_err(|error| tooling(format!("verify guard base read failed: {error}")))?
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
            let candidate = fs::read_to_string(workspace.join(path)).ok();
            if verify_guards::manifest_lint_tables_differ(base.as_deref(), candidate.as_deref()) {
                lint_table_changes.push((*path).to_owned());
            }
        }
    }
    findings.extend(verify_guards::surface_findings(
        &files,
        &deliverables,
        &lint_table_changes,
    ));

    // Report-evidence lint: transcript completeness of every committed
    // stage report the patch touches (deleted reports have no candidate
    // content to lint).
    for path in &touched {
        if verify_guards::is_committed_report(path)
            && let Ok(content) = fs::read_to_string(workspace.join(path))
        {
            findings.extend(verify_guards::transcript_findings(path, &content));
        }
    }

    // Toolchain pin-skew guard (Layer 3): every changed/added package.json
    // must match the Plane A sandbox's baked package manager and offline
    // Playwright browser revision.
    let toolchain = sandbox::committed_toolchain();
    for path in &touched {
        if path.rsplit('/').next() == Some("package.json")
            && let Ok(content) = fs::read_to_string(workspace.join(path))
        {
            findings.extend(verify_guards::package_json_toolchain_findings(
                path, &content, &toolchain,
            ));
        }
    }

    // Secret-scanner guard (shifted left from publish admission): run gitleaks
    // on changed files now so synthetic high-entropy test placeholders fail
    // verify and get fixed by the fix stage instead of deadlocking publish.
    findings.extend(verify_guards::secret_scan_findings(workspace, &touched));

    // Entry-point wiring guard: once a product has UI components under
    // `components/`, `app/page.tsx` must not remain a scaffold placeholder.
    findings.extend(verify_guards::placeholder_entry_point_findings(
        workspace, &touched,
    ));

    // Report-evidence lint: validity of every declared fixture the patch
    // touches (the nearest ancestor directory carrying a declaration).
    let mut fixture_dirs: BTreeSet<String> = BTreeSet::new();
    for path in &touched {
        let mut directory = Path::new(path).parent();
        while let Some(current) = directory {
            let relative = current.to_string_lossy().into_owned();
            if relative.is_empty() {
                break;
            }
            if workspace
                .join(current)
                .join(verify_guards::FIXTURE_DECLARATION_FILE)
                .is_file()
            {
                fixture_dirs.insert(relative);
                break;
            }
            directory = current.parent();
        }
    }
    for fixture_dir in &fixture_dirs {
        findings.extend(verify_guards::fixture_findings(
            fixture_dir,
            &workspace.join(fixture_dir),
        ));
    }

    // Test-inventory regression guard: the ACTIVE inventory (full listing
    // minus ignored-only listing) at the pinned base versus the candidate,
    // enumerated by the harness's own listing commands in the live
    // sandbox. Base enumeration happens on a detached checkout of the
    // pinned base; the candidate checkout is restored before returning.
    let mut inventory_runs: Vec<CommandRun> = Vec::new();
    if let Some(plan) = verify_guards::listing_plan(&verify.profile, executed_verify_commands) {
        let candidate_head = gitops::rev_parse_head(workspace)
            .map_err(|error| tooling(format!("cannot resolve the candidate head: {error}")))?;
        let candidate_all = run_guard_command(deps, container, &plan.all, deadline)?;
        let candidate_ignored = run_guard_command(deps, container, &plan.ignored, deadline)?;
        gitops::checkout_detached(workspace, &request.pinned_base).map_err(|error| {
            tooling(format!(
                "cannot check out the pinned base for the inventory guard: {error}"
            ))
        })?;
        let base_all = run_guard_command(deps, container, &plan.all, deadline)?;
        let base_ignored = run_guard_command(deps, container, &plan.ignored, deadline)?;
        gitops::checkout_detached(workspace, &candidate_head)
            .map_err(|error| tooling(format!("cannot restore the candidate checkout: {error}")))?;
        let runs = [candidate_all, candidate_ignored, base_all, base_ignored];
        if let Some(failed) = runs.iter().find(|run| !run.success) {
            return Err(tooling(format!(
                "inventory listing command {:?} in {:?} failed with {}; \
                 the test inventory cannot be enumerated",
                failed.command.argv,
                failed.command.cwd,
                failed
                    .exit_code
                    .map_or_else(|| "a signal".to_owned(), |code| format!("exit code {code}")),
            )));
        }
        let listing = |run: &CommandRun| {
            verify_guards::parse_test_listing(&String::from_utf8_lossy(&run.stdout))
        };
        let candidate_full = listing(&runs[0]);
        let candidate_active = verify_guards::active_inventory(&candidate_full, &listing(&runs[1]));
        let base_active = verify_guards::active_inventory(&listing(&runs[2]), &listing(&runs[3]));
        findings.extend(verify_guards::inventory_findings(
            &base_active,
            &candidate_active,
            &candidate_full,
            &authorized,
        ));
        // MAMBO-3-55: a byte-identical spec is not enough — the tests it
        // declares must be ACTIVE in the candidate's own inventory, so an
        // `#[ignore]`, a `cfg` exclusion, or an unregistered module fails
        // the stage even though the inventory guard sees no base-side
        // regression.
        let spec_tests: BTreeMap<String, BTreeSet<String>> = prepared
            .harness_spec
            .iter()
            .map(|file| (file.path.clone(), file.test_names()))
            .collect();
        findings.extend(verify_guards::spec_activation_findings(
            &spec_tests,
            &candidate_active,
            &candidate_full,
        ));
        inventory_runs = runs.into();
    }

    // Candidate test-command self-test (Layer 2): if the candidate diff
    // modifies `config/test-commands.v2.toml`, execute every newly added
    // command inside the live sandbox BEFORE verify can pass so a broken
    // registration (missing binary, missing install step, broken script)
    // can never merge onto main and poison subsequent tickets.
    if touched.contains("config/test-commands.v2.toml") {
        let base_tc = gitops::show_file(
            workspace,
            &request.pinned_base,
            "config/test-commands.v2.toml",
        )
        .map_err(|error| {
            tooling(format!(
                "verify guard base test-commands read failed: {error}"
            ))
        })?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        match fs::read_to_string(workspace.join("config/test-commands.v2.toml")) {
            Ok(candidate_tc) => {
                match verify_guards::added_test_commands(base_tc.as_deref(), &candidate_tc) {
                    Ok(added) => {
                        for cmd in added {
                            let run = run_guard_command(deps, container, &cmd, deadline)?;
                            let ok = run.success;
                            let exit_label = run.exit_code.map_or_else(
                                || "a signal".to_owned(),
                                |code| format!("exit code {code}"),
                            );
                            let stderr_tail = String::from_utf8_lossy(&run.stderr);
                            let stderr_snippet: String = stderr_tail
                                .lines()
                                .rev()
                                .take(5)
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .collect::<Vec<_>>()
                                .join(" | ");
                            inventory_runs.push(run);
                            if !ok {
                                findings.push(verify_guards::GuardFinding::at(
                                    verify_guards::CANDIDATE_TEST_COMMANDS_RULE,
                                    "config/test-commands.v2.toml",
                                    None,
                                    format!(
                                        "newly registered test command {:?} in {:?} failed in the \
                                         Plane A sandbox with {exit_label}: {stderr_snippet}",
                                        cmd.argv, cmd.cwd
                                    ),
                                ));
                                break;
                            }
                        }
                    }
                    Err(reason) => {
                        findings.push(verify_guards::GuardFinding::at(
                            verify_guards::CANDIDATE_TEST_COMMANDS_RULE,
                            "config/test-commands.v2.toml",
                            None,
                            reason,
                        ));
                    }
                }
            }
            Err(error) => {
                findings.push(verify_guards::GuardFinding::at(
                    verify_guards::CANDIDATE_TEST_COMMANDS_RULE,
                    "config/test-commands.v2.toml",
                    None,
                    format!("cannot read candidate config/test-commands.v2.toml: {error}"),
                ));
            }
        }
    }

    Ok((findings, inventory_runs))
}

/// MAMBO-3-51: one mutation plane pass — findings (any finding fails
/// verify), the plane's command runs for the audit trail, and the
/// report's `mutation` section.
struct MutationOutcome {
    findings: Vec<verify_guards::GuardFinding>,
    runs: Vec<CommandRun>,
    report: serde_json::Value,
}

/// MAMBO-3-51: the verify stage's mutation plane, run strictly after the
/// MAMBO-3-49 commands and MAMBO-3-50 guards passed. Skipped — explicitly,
/// in the report — when the ticket declares no `Mutation policy:` section;
/// otherwise cargo-mutants (version-pinned by the registry, verified
/// before any mutant runs) executes once per declared scope with its
/// file/function filters, and every surviving mutant inside the scope is a
/// machine-readable finding. A scope run that exceeds the declared
/// wall-time bound is a `mutation-budget-exceeded` finding — never a
/// partial silent pass; the overall stage deadline keeps its MAMBO-3-49
/// budget semantics.
fn run_mutation_plane(
    prepared: &Prepared,
    deps: &mut ExecutionDeps<'_>,
    workspace: &Path,
    container: &str,
    deadline: Instant,
) -> Result<MutationOutcome, ExecutionFailure> {
    let tooling = |detail: String| ExecutionFailure::new(FailureTaxonomy::Tooling, detail);
    let skipped = |reason: &str| MutationOutcome {
        findings: Vec::new(),
        runs: Vec::new(),
        report: serde_json::json!({"status": "skipped", "reason": reason}),
    };
    let ticket = prepared
        .aux_inputs
        .get("ticket")
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
        .unwrap_or_default();
    // Adoption is ratcheted ticket-by-ticket: no declared policy, no plane.
    let Some(policy) = contracts::ticket_lint::mutation_policy(&ticket) else {
        return Ok(skipped("the ticket declares no `Mutation policy:` section"));
    };
    // Only lint-well-formed scopes are honored (TKT016); a policy whose
    // every scope is malformed slipped intake and fails closed here.
    if policy.scopes.is_empty() {
        return Err(tooling(
            "the ticket's `Mutation policy:` section names no well-formed scope \
             (TKT016 rejects this ticket at intake)"
                .to_owned(),
        ));
    }
    let verify = prepared
        .verify_commands
        .as_ref()
        .expect("validated verify stage carries verify commands");
    // Profile-dispatched: only a registry entry that pins mutation tooling
    // can honor a declared policy (Rust-only today). Fail closed, never
    // silently skip a declared policy.
    let Some(config) = verify.mutation.as_ref() else {
        return Err(tooling(format!(
            "the ticket declares a `Mutation policy:` but the verification-profile \
             registry pins no mutation tooling for profile {:?}",
            verify.profile,
        )));
    };

    // The pinned version is verified before any mutant runs.
    let version_run = run_guard_command(
        deps,
        container,
        &mutation::version_command(config),
        deadline,
    )?;
    if !version_run.success {
        return Err(tooling(format!(
            "cargo-mutants version probe failed with {}: {}",
            version_run
                .exit_code
                .map_or_else(|| "a signal".to_owned(), |code| format!("exit code {code}")),
            String::from_utf8_lossy(&version_run.stderr),
        )));
    }
    let version_stdout = String::from_utf8_lossy(&version_run.stdout).into_owned();
    if !mutation::version_matches(&version_stdout, &config.cargo_mutants_version) {
        return Err(tooling(format!(
            "execution plane carries {:?} but the registry pins cargo-mutants {}; \
             refusing to run an unpinned mutation tool",
            version_stdout.lines().next().unwrap_or_default(),
            config.cargo_mutants_version,
        )));
    }
    let mut runs = vec![version_run];

    let bound_secs = policy.wall_time_secs.or(config.default_wall_time_secs);
    let mut findings = Vec::new();
    let mut scopes_json = Vec::new();
    for (index, scope) in policy.scopes.iter().enumerate() {
        let Some(file_filter) = mutation::scope_file_filter(&config.cwd, &scope.path) else {
            return Err(tooling(format!(
                "mutation scope {:?} lies outside the registered mutation cwd {:?}",
                scope.path, config.cwd,
            )));
        };
        let command = mutation::scope_command(config, scope, &file_filter, index);
        // The declared bound tightens — never extends — the stage deadline.
        let now = Instant::now();
        let effective = bound_secs.map_or(deadline, |secs| {
            deadline.min(now + Duration::from_secs(secs))
        });
        let bounded = effective < deadline;
        let run = match run_guard_command(deps, container, &command, effective) {
            Ok(run) => run,
            Err(failure) if bounded && failure.taxonomy == FailureTaxonomy::BudgetWallTimeCap => {
                // The scope's own bound expired while the stage budget
                // still stood: a finding, with no partial pass recorded.
                findings.push(mutation::budget_finding(
                    scope,
                    bound_secs.expect("bounded runs carry a bound"),
                ));
                scopes_json.push(serde_json::json!({
                    "path": scope.path,
                    "function": scope.function,
                    "outcome": "budget-exceeded",
                }));
                break;
            }
            Err(failure) => return Err(failure),
        };
        let completed = mutation::run_completed(run.exit_code);
        let stderr = String::from_utf8_lossy(&run.stderr).into_owned();
        runs.push(run);
        if !completed {
            return Err(tooling(format!(
                "scoped cargo-mutants run for {:?} did not complete: {stderr}",
                scope.path,
            )));
        }
        // Evidence is the run's own mutants.out — fail closed when absent.
        let evidence_dir = workspace
            .join(&config.cwd)
            .join(mutation::OUTPUT_ROOT)
            .join(index.to_string())
            .join("mutants.out");
        let read_evidence = |name: &str| {
            fs::read_to_string(evidence_dir.join(name)).map_err(|error| {
                tooling(format!(
                    "mutation run for {:?} left no {name} evidence under {:?}: {error}",
                    scope.path, evidence_dir,
                ))
            })
        };
        let missed = mutation::parse_missed(&read_evidence("missed.txt")?);
        let timeouts = mutation::evidence_lines(&read_evidence("timeout.txt")?);
        let unviable = mutation::evidence_lines(&read_evidence("unviable.txt")?);
        findings.extend(mutation::survivor_findings(&config.cwd, &missed));
        scopes_json.push(serde_json::json!({
            "path": scope.path,
            "function": scope.function,
            "outcome": if missed.is_empty() { "clean" } else { "survivors" },
            "missed": missed
                .iter()
                .map(|mutant| serde_json::json!({
                    "path": mutant.path,
                    "line": mutant.line,
                    "description": mutant.description,
                }))
                .collect::<Vec<_>>(),
            "timeouts": timeouts,
            "unviable": unviable,
        }));
    }
    Ok(MutationOutcome {
        findings,
        runs,
        report: serde_json::json!({
            "status": "ran",
            "cargo_mutants_version": config.cargo_mutants_version,
            "scopes": scopes_json,
        }),
    })
}

/// Persist the `verify-report.v1` stage artifact (MAMBO-3-49): the ordered
/// per-command observations — argv, cwd, exit code, verdict, duration, the
/// FULL captured output, and the output digests — plus an explicit
/// `failure` detail naming the failing command's identity. The overall
/// verdict is `pass` only when at least one command ran and every command
/// succeeded (green and clean: the registry commands carry their own
/// warnings-as-errors flags, so exit 0 means zero warnings). Unlike the
/// test stage, verify exports no result tree — digest-after-verify stays
/// bound to the final test stage.
fn persist_verify_report(
    deps: &mut ExecutionDeps<'_>,
    profile: &str,
    runs: &[CommandRun],
    inventory_runs: &[CommandRun],
    guard_findings: &[verify_guards::GuardFinding],
    mutation_runs: &[CommandRun],
    mutation: &serde_json::Value,
) -> Result<ExecutionReport, ExecutionFailure> {
    let failure = runs
        .iter()
        .enumerate()
        .find(|(_, run)| !run.success)
        .map(|(index, run)| {
            format!(
                "command {} ({:?} in {:?}) failed with {}; subsequent \
                 commands did not run",
                index + 1,
                run.command.argv,
                run.command.cwd,
                run.exit_code
                    .map_or_else(|| "a signal".to_owned(), |code| format!("exit code {code}")),
            )
        })
        .or_else(|| {
            // MAMBO-3-50: a green run with guard findings fails; the
            // summary names every finding so the failure is actionable
            // without opening the structured list.
            (!guard_findings.is_empty()).then(|| {
                let rendered: Vec<String> = guard_findings
                    .iter()
                    .map(verify_guards::GuardFinding::render)
                    .collect();
                format!(
                    "test-integrity guards reported {} finding(s): {}",
                    rendered.len(),
                    rendered.join("; "),
                )
            })
        });
    let success = failure.is_none() && !runs.is_empty();
    let command_json = |run: &CommandRun| {
        serde_json::json!({
            "argv": run.command.argv,
            "cwd": run.command.cwd,
            "exit_code": run.exit_code,
            "verdict": if run.success { "pass" } else { "fail" },
            "duration_ms": u64::try_from(run.duration.as_millis()).unwrap_or(u64::MAX),
            "stdout": String::from_utf8_lossy(&run.stdout),
            "stderr": String::from_utf8_lossy(&run.stderr),
            "stdout_digest": crate::sha256_artifact_ref(&run.stdout),
            "stderr_digest": crate::sha256_artifact_ref(&run.stderr),
        })
    };
    let commands: Vec<serde_json::Value> = runs.iter().map(command_json).collect();
    let inventory_commands: Vec<serde_json::Value> =
        inventory_runs.iter().map(command_json).collect();
    let mutation_commands: Vec<serde_json::Value> =
        mutation_runs.iter().map(command_json).collect();
    // MAMBO-3-50: every guard finding is machine-readable — rule, path,
    // line, and message — alongside the human-readable failure summary.
    let findings: Vec<serde_json::Value> = guard_findings
        .iter()
        .map(|finding| {
            serde_json::json!({
                "rule": finding.rule,
                "path": finding.path,
                "line": finding.line,
                "message": finding.message,
            })
        })
        .collect();
    let report_json = serde_json::json!({
        "schema_version": "verify-report.v1",
        "profile": profile,
        "verdict": if success { "pass" } else { "fail" },
        "commands": commands,
        "inventory_commands": inventory_commands,
        "guard_findings": findings,
        "mutation_commands": mutation_commands,
        "mutation": mutation,
        "failure": failure,
    });
    let content = serde_json::to_vec(&report_json)
        .map_err(|error| ExecutionFailure::new(FailureTaxonomy::Tooling, error.to_string()))?;
    let artifact = put_artifact(deps, VERIFY_REPORT_ARTIFACT, &content, JSON_MEDIA_TYPE)?;
    Ok(ExecutionReport {
        verdict: if success {
            StageVerdict::Pass
        } else {
            StageVerdict::Fail
        },
        artifacts: vec![artifact],
        head: None,
        requests_served: 0,
        measures: Vec::new(),
    })
}

// ---------------------------------------------------------------------------
// Production implementations
// ---------------------------------------------------------------------------

/// Real Plane A sandbox driver over the `sandbox` crate's
/// deadline-authoritative lifecycle.
pub struct PlaneAStageSandbox {
    config: SandboxConfig,
    workspace_root: PathBuf,
    repository: PathBuf,
    pinned_base: String,
    request_id: String,
    stage_id: String,
    stage_name: String,
    workspace: Option<WorkspaceHandle>,
    handle: Option<SandboxHandle>,
}

impl PlaneAStageSandbox {
    #[must_use]
    pub fn new(
        config: SandboxConfig,
        workspace_root: PathBuf,
        repository: PathBuf,
        pinned_base: String,
        request_id: String,
        stage_id: String,
        stage_name: String,
    ) -> Self {
        Self {
            config,
            workspace_root,
            repository,
            pinned_base,
            request_id,
            stage_id,
            stage_name,
            workspace: None,
            handle: None,
        }
    }
}

impl StageSandbox for PlaneAStageSandbox {
    fn provision(&mut self) -> Result<PathBuf, SandboxError> {
        let workspace = provision_workspace(
            &self.workspace_root,
            &self.repository,
            &self.pinned_base,
            &self.request_id,
            &self.stage_id,
        )?;
        let path = workspace.path().to_path_buf();
        self.workspace = Some(workspace);
        Ok(path)
    }

    fn launch_until(
        &mut self,
        environment: &BTreeMap<OsString, OsString>,
        deadline: Instant,
        gateway: Option<&GatewayEndpoint>,
    ) -> Result<(), SandboxError> {
        let workspace = self.workspace.take().ok_or_else(|| {
            SandboxError::InvalidConfig("launch requires a provisioned workspace".to_owned())
        })?;
        let handle = sandbox::launch_until(
            &self.config,
            workspace,
            &self.request_id,
            &self.stage_id,
            &self.stage_name,
            deadline,
            environment,
            gateway,
        )?;
        self.handle = Some(handle);
        Ok(())
    }

    fn wait_and_quiesce_until(
        &mut self,
        deadline: Instant,
    ) -> Result<StageCompletion, SandboxError> {
        let handle = self.handle.as_ref().ok_or_else(|| {
            SandboxError::InvalidConfig("quiesce requires a launched sandbox".to_owned())
        })?;
        // The Plane A stage container idles (`sleep infinity`); the workload
        // runs via `docker exec`. Once the exec client has been observed,
        // signal the container so the deadline-authoritative wait sees it
        // exit instead of idling to the deadline. Best-effort: the expired-
        // deadline path inside `wait_and_quiesce_until` kills it anyway.
        let _ = Command::new("docker")
            .args(["kill", handle.container_name()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        sandbox::wait_and_quiesce_until(handle, deadline)
    }

    fn destroy(&mut self) -> Result<(), SandboxError> {
        if let Some(handle) = self.handle.as_ref() {
            return sandbox::destroy(handle);
        }
        if let Some(workspace) = self.workspace.take() {
            fs::remove_dir_all(workspace.path()).map_err(|error| SandboxError::DestroyFailed {
                container_name: String::new(),
                workspace: workspace.path().to_path_buf(),
                detail: format!("cannot remove unlaunched workspace: {error}"),
            })?;
        }
        Ok(())
    }

    fn container_name(&self) -> String {
        self.handle.as_ref().map_or_else(
            || format!("mambo-plane-a-{}-{}", self.request_id, self.stage_id),
            |handle| handle.container_name().to_owned(),
        )
    }
}

/// Real shell-free `docker exec` supervisor over `std::process`.
pub struct DockerExecSupervisor;

struct DockerExecChild {
    child: Child,
    stdout: Option<std::thread::JoinHandle<Vec<u8>>>,
    stderr: Option<std::thread::JoinHandle<Vec<u8>>>,
}

impl DockerExecChild {
    fn collect_output(&mut self) -> (Vec<u8>, Vec<u8>) {
        let stdout = self
            .stdout
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        let stderr = self
            .stderr
            .take()
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        (stdout, stderr)
    }
}

impl WorkloadChild for DockerExecChild {
    fn wait_until(&mut self, deadline: Instant) -> Result<WorkloadWait, String> {
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    let (stdout, stderr) = self.collect_output();
                    return Ok(WorkloadWait::Exited {
                        success: status.success(),
                        exit_code: status.code(),
                        stdout,
                        stderr,
                    });
                }
                Ok(None) => {
                    if Instant::now() >= deadline {
                        return Ok(WorkloadWait::DeadlineExpired);
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(format!("cannot observe workload: {error}")),
            }
        }
    }

    fn terminate(&mut self) -> Result<(), String> {
        let _ = self.child.kill();
        self.child
            .wait()
            .map(|_| ())
            .map_err(|error| format!("cannot reap workload: {error}"))
    }
}

impl WorkloadSupervisor for DockerExecSupervisor {
    fn start(
        &mut self,
        argv: &[String],
        transcript: Option<TranscriptTail>,
    ) -> Result<Box<dyn WorkloadChild>, String> {
        let (program, arguments) = argv
            .split_first()
            .ok_or_else(|| "workload argv must not be empty".to_owned())?;
        let mut child = Command::new(program)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot start workload: {error}"))?;
        // SALSA-3-42/gap #95: both pipes tee redacted line chunks into the
        // same transcript tail (shared seq, shared byte budget) while the
        // raw bytes stay untouched for the evidence path. stderr matters:
        // the Codex harness writes its activity log there, so without it
        // review-stage transcripts are empty.
        let stderr_tail = transcript.clone();
        let stdout = child
            .stdout
            .take()
            .map(|pipe| drain_with_tail(pipe, transcript));
        let stderr = child
            .stderr
            .take()
            .map(|pipe| drain_with_tail(pipe, stderr_tail));
        Ok(Box::new(DockerExecChild {
            child,
            stdout,
            stderr,
        }))
    }
}

/// Real facade access over a bound [`FacadeHandle`].
pub struct GatewayFacadeAccess<'a> {
    handle: &'a FacadeHandle,
    /// Runtime handle for bridging the synchronous [`FacadeAccess`] trait to
    /// the now-asynchronous registration (SALSA-3-04: admission consults the
    /// durable daily spend ledger). Same bridge shape as the blocking CAS.
    runtime: tokio::runtime::Handle,
}

impl<'a> GatewayFacadeAccess<'a> {
    #[must_use]
    pub fn new(handle: &'a FacadeHandle, runtime: tokio::runtime::Handle) -> Self {
        Self { handle, runtime }
    }
}

impl FacadeAccess for GatewayFacadeAccess<'_> {
    fn register(
        &mut self,
        identity: &StageIdentityValues,
        budget: StageBudget,
        remaining_request_usd: f64,
        transport_retry_max_attempts: u32,
    ) -> Result<FacadeLease, FacadeRegisterError> {
        let registration = self
            .runtime
            .block_on(self.handle.register(
                FacadeIdentity {
                    request_id: identity.request_id.clone(),
                    stage_id: identity.stage_id.clone(),
                    stage_name: identity.stage_name.clone(),
                },
                budget,
                remaining_request_usd,
                transport_retry_max_attempts,
            ))
            .map_err(|error| match error {
                GatewayError::Budget(stop) => FacadeRegisterError::Budget(stop),
                other => FacadeRegisterError::Other(other.to_string()),
            })?;
        Ok(FacadeLease {
            registration_id: registration.registration_id,
            token: registration.token,
            base_url: registration.base_url,
            pinned_model: registration.pinned_model,
        })
    }

    fn revoke(&mut self, registration_id: &str) -> Result<FacadeStop, String> {
        self.runtime
            .block_on(self.handle.revoke(registration_id))
            .map(|report| FacadeStop {
                requests_served: report.requests_served,
                budget_stop: report.budget_stop,
            })
            .ok_or_else(|| "unknown facade registration".to_owned())
    }

    fn drain_events(&mut self) -> Vec<FacadeEvent> {
        self.handle.take_events()
    }
}

#[cfg(test)]
mod harness_launch_tests {
    use super::*;

    fn lease(pinned_model: &str) -> FacadeLease {
        FacadeLease {
            registration_id: "registration-1".to_owned(),
            token: "fake-bearer-token-value".to_owned(),
            base_url: "http://host.docker.internal:43117/v1".to_owned(),
            pinned_model: pinned_model.to_owned(),
        }
    }

    fn identity() -> StageIdentityValues {
        StageIdentityValues {
            request_id: "r1".to_owned(),
            stage_id: "s1".to_owned(),
            stage_name: "code".to_owned(),
        }
    }

    #[test]
    fn mambo_agent_launch_uses_the_facade_env_contract_and_keeps_the_token_out_of_argv() {
        let lease = lease("deepseek/deepseek-v4.1-flash-1214");
        let env = harness_environment(adapters::Harness::MamboAgent, &lease, &identity());
        let expected = BTreeMap::from([
            (
                OsString::from("MAMBO_GATEWAY_BASE_URL"),
                OsString::from("http://host.docker.internal:43117"),
            ),
            (
                OsString::from("MAMBO_STAGE_TOKEN"),
                OsString::from("fake-bearer-token-value"),
            ),
            (
                OsString::from("MAMBO_MODEL"),
                OsString::from("deepseek/deepseek-v4.1-flash-1214"),
            ),
            (OsString::from("MAMBO_REQUEST_ID"), OsString::from("r1")),
            (OsString::from("MAMBO_STAGE_ID"), OsString::from("s1")),
            (OsString::from("MAMBO_STAGE_NAME"), OsString::from("code")),
        ]);
        assert_eq!(env, expected);

        let argv = harness_argv(
            adapters::Harness::MamboAgent,
            "mambo-plane-a-r1-s1",
            &lease,
            Some(40),
            "do the work",
        );
        assert!(argv.contains(&"mambo-agent".to_owned()));
        assert!(
            argv.iter()
                .all(|arg| !arg.contains("fake-bearer-token-value")),
            "the lease token must never appear in argv: {argv:?}"
        );
    }

    #[test]
    fn mambo_agent_launch_wires_workspace_turns_and_model_context_window() {
        let model = "deepseek/deepseek-v4.1-flash-1214";
        let argv = harness_argv(
            adapters::Harness::MamboAgent,
            "container",
            &lease(model),
            Some(40),
            "do the work",
        );
        let value_after = |flag: &str| {
            let index = argv
                .iter()
                .position(|arg| arg == flag)
                .unwrap_or_else(|| panic!("missing {flag}"));
            argv[index + 1].as_str()
        };
        assert_eq!(value_after("--workspace"), "/workspace");
        assert_eq!(value_after("--max-turns"), "40");
        assert_eq!(value_after("--max-context-tokens"), "128000");
        assert_eq!(
            argv.last().unwrap(),
            &"--instructions=do the work".to_owned()
        );

        let unknown = harness_argv(
            adapters::Harness::MamboAgent,
            "container",
            &lease("unknown/model"),
            Some(40),
            "do the work",
        );
        let at = unknown
            .iter()
            .position(|arg| arg == "--max-context-tokens")
            .unwrap();
        assert_eq!(unknown[at + 1], "100000");
    }

    #[test]
    fn claude_and_codex_launch_arms_are_unchanged() {
        let lease = lease("routed-model");
        let identity = identity();
        assert_eq!(
            harness_environment(adapters::Harness::Codex, &lease, &identity),
            facade_environment(&lease.token, &identity)
        );
        assert_eq!(
            harness_environment(adapters::Harness::Claude, &lease, &identity),
            adapters::claude_facade_environment(
                &lease.base_url,
                &lease.token,
                &identity,
                &lease.pinned_model,
            )
        );
        assert_eq!(
            harness_argv(
                adapters::Harness::Codex,
                "container",
                &lease,
                Some(40),
                "do the work",
            ),
            adapters::codex_exec_argv(
                "container",
                &lease.base_url,
                &lease.pinned_model,
                "do the work",
            )
        );
        assert_eq!(
            harness_argv(
                adapters::Harness::Claude,
                "container",
                &lease,
                Some(40),
                "do the work",
            ),
            adapters::claude_exec_argv("container", Some(40), "do the work")
        );
    }
}

#[cfg(test)]
mod failure_detail_tests {
    use super::*;

    #[test]
    fn agent_failure_detail_appends_stdout_result_when_stderr_is_only_model_warning() {
        let stderr = b"[claude-code:unrecognized_model] {\"model\":\"deepseek/deepseek-v4.1-flash-1214\",\"query_source\":\"sdk\"}\n";
        let stdout = concat!(
            "{\"type\":\"system\",\"subtype\":\"thinking_tokens\",\"estimated_tokens\":100}\n",
            "{\"type\":\"result\",\"subtype\":\"error_max_turns\",\"is_error\":true,\"num_turns\":244}\n",
        )
        .as_bytes();
        let detail = agent_failure_detail(None, 244, Some(1), stdout, stderr);
        assert!(detail.contains("agent exited with 1:"));
        assert!(detail.contains("error_max_turns"));
        assert!(!detail.contains("thinking_tokens"));
    }

    #[test]
    fn agent_failure_detail_preserves_normal_stderr_verbatim() {
        let stderr = b"fatal: syntax error in workspace";
        let stdout = b"{\"type\":\"assistant\",\"text\":\"hello\"}";
        let detail = agent_failure_detail(None, 3, Some(1), stdout, stderr);
        assert_eq!(
            detail,
            "agent exited with 1: fatal: syntax error in workspace"
        );
    }
}
