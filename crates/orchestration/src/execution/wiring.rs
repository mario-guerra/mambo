//! Production wiring for the execution workflow: trusted environment
//! resolution, the merged-runner [`StageDriver`] implementation, and the
//! single `drive_execution` entry the Restate handler invokes.
//!
//! Everything configurable comes from trusted runtime configuration
//! (environment + committed config files), never from request payloads.
//! The driver composes only existing public stage-runner adapters:
//! `PlaneAStageSandbox`, `DockerExecSupervisor`, `GatewayFacadeAccess`,
//! and the `ArtifactStore`-backed CAS bridge.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr as _;

use approvals::Approvals;
use artifact_store::ArtifactStore;
use contracts::{Accounting, ModelInvocation, StageContract};
use evidence::EvidenceStore;
use evidence::telemetry::{
    AttributeValue, ComponentName, ModelCallReference, RequestId, RequestReference, SpanScope,
    StageId, StageReference, Telemetry,
};
use model_gateway::{
    ANTHROPIC_API_KEY_ENV, ANTHROPIC_BASE_URL_ENV, ANTHROPIC_MESSAGES_PROVIDER,
    AnthropicMessagesClient, FacadeHandle, GatewaySpanEvent, InvocationSpan, OPENROUTER_PROVIDER,
    PostgresAttributionStore, PostgresDailySpendLedger, RoutingTable, SpanFuture, SpanSink,
};
use sandbox::load_config;
use stage_runner::execution::{
    DockerExecSupervisor, EventSink, ExecutionCas, ExecutionDeps, ExecutionError, ExecutionEvent,
    ExecutionRequest as RunnerStageRequest, FacadeAccess, FacadeLease, FacadeRegisterError,
    GatewayFacadeAccess, PlaneAStageSandbox, run_execution_stage,
};
use uuid::Uuid;

use super::admission::{AdmissionError, admit};
use super::engine::{
    DriverFailure, DriverStageOutcome, EngineConfig, StageAccounting, StageDriver, TestBarInputs,
    admission_failure_envelope, run_execution,
};
use super::machine::{ExecStage, LoopLimits, NamedDigest, StageDispatch, TerminalOutcome};
use super::persistence::ExecutionStateRepo;
use super::resume::{
    ExecutionResumeRequest, FixResumeFacts, ResumeFacts, ReviewBudgetResumeFacts,
    admitted_ticket_digest, dead_rearm_generations, extended_review_cap, fix_resume_priors,
    grantable_review_budget_exhaustion, grantable_review_exhaustion, latest_held_review_attempt,
    latest_passing_verify_report, never_exercised_grant_terminal, recorded_review_loop_grant,
    resumable_gate, review_budget_grant_spent, review_loop_grant_spent, run_fix_resume,
    run_review_budget_resume, run_test_resume, validate_granted_review_loops,
};
use super::transcripts::PostgresTranscripts;
use super::{ExecutionRequest, rearm_prior_take_findings, rearm_resume_checkpoint};

/// Provenance version of the execution composition recorded in evidence.
pub const EXECUTION_WORKFLOW_VERSION: &str = "execution-workflow.v1";
/// Policy version mirrored from the planning workflow (same policy root).
pub const EXECUTION_POLICY_VERSION: &str = "policy.v1";

/// Trusted execution runtime configuration, resolved once per dispatch
/// from the environment and the committed config tree.
#[derive(Debug, Clone)]
pub struct ExecutionRuntime {
    pub contract_root: PathBuf,
    pub repository_root: PathBuf,
    pub checkout_root: PathBuf,
    pub routing_table_path: PathBuf,
    pub test_commands_path: PathBuf,
    pub verification_profiles_path: PathBuf,
    pub harness_path: PathBuf,
    pub plane_a_config_path: PathBuf,
    pub workspace_root: PathBuf,
    pub facade_bind: std::net::SocketAddr,
    pub artifact_database_url: String,
    pub factory_writer_database_url: String,
    pub attribution_database_url: String,
}

impl ExecutionRuntime {
    /// Resolves the trusted configuration. Required variables mirror the
    /// planning endpoint; execution-only paths default into the committed
    /// repository config tree.
    pub fn from_env() -> Result<Self, String> {
        fn required(name: &str) -> Result<String, String> {
            std::env::var(name).map_err(|_| format!("{name} is not set"))
        }
        let repository_root = PathBuf::from(required("MAMBO_REPOSITORY_ROOT")?);
        let checkout_root = PathBuf::from(required("MAMBO_CHECKOUT_ROOT")?);
        let routing_table_path = RoutingTable::resolve_path_from_env(&repository_root);
        let test_commands_path = std::env::var("MAMBO_TEST_COMMANDS_PATH").map_or_else(
            |_| repository_root.join("config/test-commands.v2.toml"),
            Into::into,
        );
        let verification_profiles_path = std::env::var("MAMBO_VERIFICATION_PROFILES_PATH")
            .map_or_else(
                |_| repository_root.join("config/verification-profiles.v1.toml"),
                Into::into,
            );
        let harness_path = std::env::var("MAMBO_HARNESS_PATH")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .map_or_else(
                || repository_root.join("config/harness.v1.toml"),
                |path| {
                    if path.is_relative() {
                        repository_root.join(path)
                    } else {
                        path
                    }
                },
            );
        let plane_a_config_path = std::env::var("MAMBO_PLANE_A_CONFIG_PATH")
            .map_or_else(|_| repository_root.join("config/plane-a.toml"), Into::into);
        let workspace_root = std::env::var("MAMBO_EXECUTION_WORKSPACE_ROOT")
            .map_or_else(|_| checkout_root.join(".execution-workspaces"), Into::into);
        let facade_bind = std::env::var("MAMBO_EXECUTION_FACADE_BIND")
            .unwrap_or_else(|_| "127.0.0.1:0".to_owned())
            .parse()
            .map_err(|error| format!("MAMBO_EXECUTION_FACADE_BIND is invalid: {error}"))?;
        Ok(Self {
            contract_root: PathBuf::from(required("MAMBO_STAGE_CONTRACT_ROOT")?),
            repository_root,
            checkout_root,
            routing_table_path,
            test_commands_path,
            verification_profiles_path,
            harness_path,
            plane_a_config_path,
            workspace_root,
            facade_bind,
            artifact_database_url: required("MAMBO_ARTIFACT_DATABASE_URL")?,
            factory_writer_database_url: required("FACTORY_WRITER_DATABASE_URL")?,
            attribution_database_url: required("MAMBO_ATTRIBUTION_DATABASE_URL")?,
        })
    }

    /// The committed per-stage harness registry (SALSA-3-32), fail closed:
    /// a malformed or unknown declaration refuses the stage before any
    /// provisioning. An absent file is the empty registry — every stage
    /// launches Codex, bit-compatible with pre-harness configurations.
    pub fn harness_registry(&self) -> Result<super::harness::HarnessRegistry, String> {
        match std::fs::read(&self.harness_path) {
            Ok(bytes) => super::harness::HarnessRegistry::load(&bytes).map_err(|error| {
                format!(
                    "harness registry {} failed to load: {error}",
                    self.harness_path.display()
                )
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(super::harness::HarnessRegistry::default())
            }
            Err(error) => Err(format!(
                "cannot read harness registry {}: {error}",
                self.harness_path.display()
            )),
        }
    }

    fn load_contract(&self, stage: &str) -> Result<StageContract, String> {
        let path = self.contract_root.join(format!("{stage}.v0.json"));
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("cannot read stage contract {}: {error}", path.display()))?;
        serde_json::from_slice(&bytes)
            .map_err(|error| format!("stage contract {} is invalid: {error}", path.display()))
    }

    /// Engine configuration from durable sources only: loop limits from the
    /// review/test/verify contracts, budget from the committed routing
    /// table's `request_budget_defaults.execution_usd`.
    pub fn engine_config(&self) -> Result<EngineConfig, String> {
        let review = self.load_contract("review")?;
        let test = self.load_contract("test")?;
        let verify = self.load_contract("verify")?;
        let limits = LoopLimits {
            review_max_loops: u32::from(
                review
                    .verdict_spec
                    .max_loops
                    .ok_or_else(|| "review contract carries no max_loops".to_owned())?,
            ),
            test_max_loops: u32::from(
                test.verdict_spec
                    .max_loops
                    .ok_or_else(|| "test contract carries no max_loops".to_owned())?,
            ),
            verify_max_loops: u32::from(
                verify
                    .verdict_spec
                    .max_loops
                    .ok_or_else(|| "verify contract carries no max_loops".to_owned())?,
            ),
        };
        let routing_text = std::fs::read_to_string(&self.routing_table_path).map_err(|error| {
            format!(
                "cannot read routing table {}: {error}",
                self.routing_table_path.display()
            )
        })?;
        let routing = RoutingTable::from_str(&routing_text).map_err(|error| error.to_string())?;
        Ok(EngineConfig {
            limits,
            workflow_version: EXECUTION_WORKFLOW_VERSION.to_owned(),
            policy_version: EXECUTION_POLICY_VERSION.to_owned(),
            budget_usd: routing.execution_budget_default_usd(),
            harness_measures: self.harness_registry()?.measures(),
        })
    }

    /// The local checkout of the admitted target repository: the repository
    /// key's path components under the trusted checkout root.
    fn target_repository_path(&self, repository: &str) -> PathBuf {
        let mut path = self.checkout_root.clone();
        for part in repository.split('/') {
            path.push(part);
        }
        path
    }
}

// ---------------------------------------------------------------------------
// Runner adapters.
// ---------------------------------------------------------------------------

/// Blocking CAS bridge: the runner's synchronous trait over the async
/// `ArtifactStore` (block_in_place before re-entering the runtime, the
/// same bridge the landed planning gateway uses).
struct BlockingCas {
    handle: tokio::runtime::Handle,
    store: ArtifactStore,
}

impl ExecutionCas for BlockingCas {
    fn get(&mut self, digest: &str) -> Result<Vec<u8>, String> {
        let artifact = tokio::task::block_in_place(|| self.handle.block_on(self.store.get(digest)))
            .map_err(|error| error.to_string())?
            .ok_or_else(|| format!("unknown digest {digest}"))?;
        Ok(artifact.content)
    }

    fn put(&mut self, content: &[u8], media_type: &str) -> Result<String, String> {
        tokio::task::block_in_place(|| {
            self.handle.block_on(self.store.put(
                content,
                media_type,
                artifact_store::Provenance::Factory,
            ))
        })
        .map_err(|error| error.to_string())
    }
}

/// The deterministic test stage constructs no facade; this guard makes any
/// accidental registration a typed failure instead of a silent model call.
struct NoFacade;

impl FacadeAccess for NoFacade {
    fn register(
        &mut self,
        _identity: &stage_runner::adapters::StageIdentityValues,
        _budget: model_gateway::StageBudget,
        _remaining_request_usd: f64,
        _transport_retry_max_attempts: u32,
    ) -> Result<FacadeLease, FacadeRegisterError> {
        Err(FacadeRegisterError::Other(
            "deterministic stage must not register a facade".to_owned(),
        ))
    }

    fn revoke(
        &mut self,
        _registration_id: &str,
    ) -> Result<stage_runner::execution::FacadeStop, String> {
        Ok(stage_runner::execution::FacadeStop {
            requests_served: 0,
            budget_stop: None,
        })
    }
}

/// The live telemetry context of one execution dispatch (SALSA-2-21): the
/// configured pipeline, the request reference, and the open workflow root
/// span every stage span parents to. Dropped last, after every stage.
pub struct ExecutionSpans {
    telemetry: Telemetry,
    request_ref: RequestReference,
    workflow: SpanScope,
}

/// Agent-lifecycle event sink (SALSA-2-21): every runner lifecycle event
/// becomes a named event on the live stage span. Identifiers, counts, and
/// statuses only — never prompt, artifact, or response content.
struct ExecutionEventSink {
    span: Option<std::sync::Arc<SpanScope>>,
}

impl EventSink for ExecutionEventSink {
    fn record(&mut self, event: ExecutionEvent) {
        if let Some(span) = self.span.as_ref() {
            span.add_event(event.name(), event_attributes(&event));
        }
    }
}

/// The non-sensitive attribute payload of one lifecycle event.
fn event_attributes(event: &ExecutionEvent) -> Vec<(&'static str, AttributeValue)> {
    match event {
        ExecutionEvent::PatchMaterialized { head } => {
            vec![("head", AttributeValue::Text(head.clone()))]
        }
        ExecutionEvent::AgentCompleted { success }
        | ExecutionEvent::TestCompleted { success }
        | ExecutionEvent::VerifyCompleted { success } => {
            vec![("success", AttributeValue::Flag(*success))]
        }
        ExecutionEvent::SandboxQuiesced { timed_out } => {
            vec![("timed_out", AttributeValue::Flag(*timed_out))]
        }
        // Review citation grounding (hallucinated-finding hardening):
        // counts and the verdict decision only — the demoted findings stay
        // (marked) in the persisted `review-findings.v1` artifact.
        ExecutionEvent::ReviewFindingsUngrounded {
            blocking,
            ungrounded,
            verdict_demoted,
        } => vec![
            (
                "blocking",
                AttributeValue::Integer(i64::try_from(*blocking).unwrap_or(i64::MAX)),
            ),
            (
                "ungrounded",
                AttributeValue::Integer(i64::try_from(*ungrounded).unwrap_or(i64::MAX)),
            ),
            ("verdict_demoted", AttributeValue::Flag(*verdict_demoted)),
        ],
        ExecutionEvent::ArtifactExported { name } => {
            vec![("name", AttributeValue::Text(name.clone()))]
        }
        ExecutionEvent::CasPersisted { name, digest } => vec![
            ("name", AttributeValue::Text(name.clone())),
            ("digest", AttributeValue::Text(digest.clone())),
        ],
        ExecutionEvent::HarnessSelected { harness } => {
            vec![("harness", AttributeValue::Text(harness.clone()))]
        }
        ExecutionEvent::FacadeWireProfileSelected { profile } => {
            vec![("profile", AttributeValue::Text(profile.clone()))]
        }
        ExecutionEvent::FacadeTokenizerCounted {
            actual_input_tokens,
        } => vec![(
            "actual_input_tokens",
            AttributeValue::Integer(i64::try_from(*actual_input_tokens).unwrap_or(i64::MAX)),
        )],
        ExecutionEvent::FacadeTransportRetry { attempt } => {
            vec![("attempt", AttributeValue::Integer(i64::from(*attempt)))]
        }
        // MAMBO-3-53: routing-config identifiers only — never content.
        ExecutionEvent::FacadeModelPinMismatch {
            route_class,
            requested_model,
            pinned_model,
        } => vec![
            ("route_class", AttributeValue::Text(route_class.clone())),
            (
                "requested_model",
                AttributeValue::Text(requested_model.clone()),
            ),
            ("pinned_model", AttributeValue::Text(pinned_model.clone())),
        ],
        ExecutionEvent::FacadeRevoked {
            requests_served,
            budget_stop,
        } => {
            let mut attributes = vec![(
                "requests_served",
                AttributeValue::Integer(i64::try_from(*requests_served).unwrap_or(i64::MAX)),
            )];
            if let Some(stop) = budget_stop {
                attributes.push(("budget_stop", AttributeValue::Text(stop.clone())));
            }
            attributes
        }
        // SALSA-3-42: a persistence diagnostic, never transcript content.
        ExecutionEvent::TranscriptWriteDegraded { detail } => {
            vec![("detail", AttributeValue::Text(detail.clone()))]
        }
        // MAMBO-6-04: checkpoint identifiers and the operator-visible
        // fresh-base fallback diagnostic — never workspace content.
        ExecutionEvent::CheckpointCommitted { sha, branch } => vec![
            ("sha", AttributeValue::Text(sha.clone())),
            ("branch", AttributeValue::Text(branch.clone())),
        ],
        ExecutionEvent::CheckpointResumed { head } => {
            vec![("head", AttributeValue::Text(head.clone()))]
        }
        ExecutionEvent::CheckpointResumeFallback { detail } => {
            vec![("detail", AttributeValue::Text(detail.clone()))]
        }
        // MAMBO-3-55: the harness-spec paths the code stage materialized —
        // file names only, never their content.
        ExecutionEvent::HarnessSpecMaterialized { files } => {
            vec![("files", AttributeValue::Text(files.join(",")))]
        }
        // MAMBO-3-58: the skeleton paths the code stage materialized —
        // file names only, never their content.
        ExecutionEvent::SkeletonMaterialized { files } => {
            vec![("files", AttributeValue::Text(files.join(",")))]
        }
        _ => Vec::new(),
    }
}

/// Gateway span sink (SALSA-2-21): each gateway invocation becomes a
/// GenAI-semconv model-call span beneath the live stage span, via the
/// evidence crate's existing helpers. Recording never fails an invocation:
/// malformed metadata is dropped, not surfaced as a gateway error.
struct TelemetrySpanSink {
    telemetry: Telemetry,
    request_ref: RequestReference,
    stage_ref: StageReference,
    parent: std::sync::Arc<SpanScope>,
}

impl SpanSink for TelemetrySpanSink {
    fn record<'a>(&'a self, span: &'a InvocationSpan) -> SpanFuture<'a> {
        let model_call = ComponentName::new(span.provider.clone())
            .and_then(|provider| {
                ComponentName::new(span.model.clone()).map(|model| (provider, model))
            })
            .ok()
            .and_then(|(provider, model)| {
                ModelCallReference::new(
                    provider,
                    model,
                    span.input_tokens,
                    span.output_tokens,
                    span.cached_input_tokens,
                )
                .ok()
            });
        if let Some(model_call) = model_call {
            let scope = self.telemetry.model_call_span(
                &self.parent,
                &self.request_ref,
                &self.stage_ref,
                &model_call,
            );
            match &span.event {
                Some(GatewaySpanEvent::BudgetClampTruncation) => {
                    scope.add_event("budget_clamp_truncation", Vec::new());
                }
                // SALSA-3-04: daily ceiling refusals surface as a span event
                // carrying the exhausted UTC day, mirroring the
                // budget_clamp_truncation convention.
                Some(GatewaySpanEvent::DailyCeilingRefusal { utc_day }) => {
                    scope.add_event(
                        "daily_ceiling_refusal",
                        vec![("utc_day", AttributeValue::Text(utc_day.clone()))],
                    );
                }
                None => {}
            }
        }
        Box::pin(async { Ok(()) })
    }
}

/// Production [`StageDriver`] over the merged runner and Plane A adapters.
pub struct RunnerStageDriver {
    runtime: ExecutionRuntime,
    store: ArtifactStore,
    request_id: Uuid,
    pinned_base: String,
    repository: String,
    budget_usd: f64,
    spent_usd: f64,
    spans: Option<ExecutionSpans>,
    /// MAMBO-6-04: the dead take's budget-stop checkpoint commit a budget
    /// re-arm retry resumes its code stage over. `None` everywhere else.
    resume_checkpoint: Option<String>,
    /// MAMBO-3-52: the rejected take's review-findings artifact digests a
    /// re-arm retry forwards into its code stage. Empty everywhere else.
    prior_take_findings: Vec<String>,
    /// SALSA-3-45: armed only by a review-budget resume (gap #88). When
    /// set, the REVIEW stage's loaded contract budgets are extended by the
    /// fixed grant factor for this drive; every other stage, and every
    /// other drive, runs the frozen contract unchanged.
    extend_review_caps: bool,
    /// MAMBO-V2-08: the machine-derived QA-bar inputs the engine prepared
    /// for the next test dispatch, consumed by exactly that dispatch.
    /// `None` outside a prepared test round — then the runner receives the
    /// fail-closed default bar context.
    pending_bar: Option<TestBarInputs>,
}

impl RunnerStageDriver {
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "construction over already-validated dispatch state"
    )]
    pub fn new(
        runtime: ExecutionRuntime,
        store: ArtifactStore,
        request_id: Uuid,
        pinned_base: String,
        repository: String,
        budget_usd: f64,
        spans: Option<ExecutionSpans>,
        resume_checkpoint: Option<String>,
        prior_take_findings: Vec<String>,
    ) -> Self {
        Self {
            runtime,
            store,
            request_id,
            pinned_base,
            repository,
            budget_usd,
            spent_usd: 0.0,
            spans,
            resume_checkpoint,
            prior_take_findings,
            extend_review_caps: false,
            pending_bar: None,
        }
    }

    /// SALSA-3-45: arm the fixed review-budget extension for this drive.
    ///
    /// The factor is not configurable and does not stack: the driver
    /// extends the REVIEW stage's `max_agent_turns` and
    /// `wall_time_seconds` on the loaded copy of the contract only. The
    /// contract file on disk, the loop budgets, and every other stage are
    /// untouched.
    #[must_use]
    pub const fn with_extended_review_caps(mut self) -> Self {
        self.extend_review_caps = true;
        self
    }

    async fn probabilistic_facade(
        &self,
        stage_name: &str,
        wall_time_seconds: u64,
        span_sink: std::sync::Arc<dyn SpanSink>,
    ) -> Result<FacadeHandle, DriverFailure> {
        let tooling = |detail: String| DriverFailure {
            taxonomy: "tooling".to_owned(),
            detail,
        };
        let routing_text = std::fs::read_to_string(&self.runtime.routing_table_path)
            .map_err(|error| tooling(format!("cannot read routing table: {error}")))?;
        let routing =
            RoutingTable::from_str(&routing_text).map_err(|error| tooling(error.to_string()))?;
        let harness = self
            .runtime
            .harness_registry()
            .map_err(tooling)?
            .resolve(stage_name);
        validate_harness_provider_compatibility(stage_name, harness, &routing).map_err(tooling)?;
        let (client, connection) = tokio_postgres::connect(
            &self.runtime.attribution_database_url,
            tokio_postgres::NoTls,
        )
        .await
        .map_err(|error| tooling(format!("attribution connect failed: {error}")))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        // SALSA-3-04: the daily spend ledger owns its own connection to
        // the same factory database; admission reservations must not
        // serialize behind attribution writes.
        let (ledger_client, ledger_connection) = tokio_postgres::connect(
            &self.runtime.attribution_database_url,
            tokio_postgres::NoTls,
        )
        .await
        .map_err(|error| tooling(format!("daily spend ledger connect failed: {error}")))?;
        tokio::spawn(async move {
            let _ = ledger_connection.await;
        });
        let uses_anthropic = routing.uses_provider(ANTHROPIC_MESSAGES_PROVIDER);
        let gateway = crate::build_gateway_for_routing(
            routing,
            std::time::Duration::from_secs(wall_time_seconds),
            std::sync::Arc::new(PostgresAttributionStore::new(client)),
            span_sink,
            std::sync::Arc::new(PostgresDailySpendLedger::new(ledger_client)),
        )
        .map_err(tooling)?;
        // SALSA-3-32: attach the Anthropic Messages provider only when the
        // routing table uses `anthropic-messages` and both env vars are
        // non-empty (blank compose pass-throughs count as unset so they never
        // abort OpenRouter or OpenAI-only execution stages).
        let has_nonempty_env = |name: &str| {
            std::env::var(name)
                .ok()
                .is_some_and(|value| !value.trim().is_empty())
        };
        let gateway = if uses_anthropic
            && has_nonempty_env(ANTHROPIC_BASE_URL_ENV)
            && has_nonempty_env(ANTHROPIC_API_KEY_ENV)
        {
            let anthropic = AnthropicMessagesClient::from_env(std::time::Duration::from_secs(
                wall_time_seconds,
            ))
            .map_err(|error| tooling(error.to_string()))?;
            gateway.with_anthropic_provider(anthropic)
        } else {
            gateway
        };
        FacadeHandle::bind(gateway, self.runtime.facade_bind)
            .await
            .map_err(|error| tooling(format!("facade bind failed: {error}")))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal composition over already-validated dispatch state"
    )]
    fn run_blocking(
        &self,
        contract: &StageContract,
        inputs: BTreeMap<String, String>,
        facade: &mut dyn FacadeAccess,
        workspace_root: &Path,
        stage_id: Uuid,
        stage_name: &str,
        stage_span: Option<std::sync::Arc<SpanScope>>,
        bar: Option<TestBarInputs>,
    ) -> Result<DriverStageOutcome, DriverFailure> {
        let tooling = |detail: String| DriverFailure {
            taxonomy: "tooling".to_owned(),
            detail,
        };
        let sandbox_config = load_config(&self.runtime.plane_a_config_path)
            .map_err(|error| tooling(format!("plane-a config failed: {error}")))?;
        // SALSA-3-32: the committed registry selects the headless harness
        // for this stage; a malformed declaration fails closed here,
        // before any provisioning. Re-read per dispatch like the routing
        // table — both are trusted committed configuration.
        let harness = self
            .runtime
            .harness_registry()
            .map_err(tooling)?
            .resolve(stage_name);
        // SALSA-2-21: the container-visible gateway hostname rides the
        // request; a probabilistic stage without one fails closed inside
        // the runner before any provisioning.
        let gateway_sandbox_host = sandbox_config.gateway_sandbox_host().map(str::to_owned);
        let mut sandbox = PlaneAStageSandbox::new(
            sandbox_config,
            workspace_root.to_path_buf(),
            self.runtime.target_repository_path(&self.repository),
            self.pinned_base.clone(),
            self.request_id.to_string(),
            stage_id.to_string(),
            stage_name.to_owned(),
        );
        let mut cas = BlockingCas {
            handle: tokio::runtime::Handle::current(),
            store: self.store.clone(),
        };
        let mut supervisor = DockerExecSupervisor;
        // SALSA-3-42: the live transcript store (probabilistic stages
        // open a per-stage sink; the deterministic test stage never
        // does). Same factory database as attribution; capture failures
        // only ever degrade to the pre-transcript behavior.
        let mut transcripts = PostgresTranscripts::new(
            tokio::runtime::Handle::current(),
            self.runtime.attribution_database_url.clone(),
        );
        let mut events = ExecutionEventSink { span: stage_span };
        let request = RunnerStageRequest {
            contract,
            pinned_base: self.pinned_base.clone(),
            inputs,
            remaining_request_usd: (self.budget_usd - self.spent_usd).max(0.0),
            gateway_sandbox_host,
            harness,
            // MAMBO-6-04: only the code stage of a budget re-arm retry
            // resumes over the dead take's checkpoint; every other stage
            // of the retried take materializes its inputs exactly as a
            // fresh take would.
            resume_checkpoint: self
                .resume_checkpoint
                .clone()
                .filter(|_| stage_name == "code"),
            // MAMBO-3-52: only the re-armed take's code stage receives the
            // rejected take's forwarded review findings; every other stage
            // sees exactly the inputs a fresh take's would.
            prior_take_findings: if stage_name == "code" {
                self.prior_take_findings.clone()
            } else {
                Vec::new()
            },
            // MAMBO-V2-08: the engine-prepared machine state (verify
            // receipts, QA attempt, prior clause outcomes, publication
            // branch) feeds the runner's bar assessment. A genuinely
            // absent preparation falls back to the default context, which
            // stays inert for legacy clause-less test commands and
            // fail-closed for a v2 QA bar.
            bar: bar_context(bar),
        };
        let mut deps = ExecutionDeps {
            repository_root: &self.runtime.repository_root,
            cas: &mut cas,
            facade,
            sandbox: &mut sandbox,
            supervisor: &mut supervisor,
            events: &mut events,
            transcripts: &mut transcripts,
        };
        let result = tokio::task::block_in_place(|| run_execution_stage(&request, &mut deps));
        match result {
            Ok(report) => Ok(DriverStageOutcome {
                verdict: report.verdict,
                artifacts: report
                    .artifacts
                    .into_iter()
                    .map(|artifact| NamedDigest::new(&artifact.name, &artifact.digest))
                    .collect(),
                cleanup_failed: false,
                // MAMBO-V2-08: the runner's flat envelope measures ride
                // the outcome verbatim toward `outcome.measures`.
                measures: report.measures,
            }),
            Err(ExecutionError::CleanupFailed { report, .. }) => Ok(DriverStageOutcome {
                verdict: report.verdict,
                artifacts: report
                    .artifacts
                    .into_iter()
                    .map(|artifact| NamedDigest::new(&artifact.name, &artifact.digest))
                    .collect(),
                cleanup_failed: true,
                measures: report.measures,
            }),
            Err(ExecutionError::Failure(failure)) => Err(DriverFailure {
                taxonomy: format!("{:?}", failure.taxonomy),
                detail: failure.detail,
            }),
        }
    }
}

/// Converts the engine's machine-derived QA-bar inputs into the runner's
/// bar context (MAMBO-V2-08). `None` — a genuinely absent preparation —
/// yields the default context, whose verify-receipt conjunct refuses
/// bar-met (fail-closed, MAMBO-V2-03).
pub(crate) fn bar_context(inputs: Option<TestBarInputs>) -> stage_runner::bar::BarContext {
    let Some(inputs) = inputs else {
        return stage_runner::bar::BarContext::default();
    };
    stage_runner::bar::BarContext {
        test_attempt: inputs.test_attempt,
        verify_checks: inputs
            .verify_checks
            .into_iter()
            .map(|check| stage_runner::bar::VerifyCheck {
                name: check.name,
                passed: check.passed,
                detail: check.detail,
            })
            .collect(),
        prior_clause_outcomes: inputs.prior_clause_outcomes,
        publication_branch: inputs.publication_branch,
    }
}

impl StageDriver for RunnerStageDriver {
    fn prepare_test_bar(&mut self, inputs: TestBarInputs) {
        self.pending_bar = Some(inputs);
    }

    async fn run_stage(
        &mut self,
        dispatch: &StageDispatch,
        stage_id: Uuid,
    ) -> Result<DriverStageOutcome, DriverFailure> {
        let stage_name = dispatch.stage.as_str();
        let mut contract =
            self.runtime
                .load_contract(stage_name)
                .map_err(|detail| DriverFailure {
                    taxonomy: "tooling".to_owned(),
                    detail,
                })?;
        // The runner derives facade identity from the contract; overwrite
        // the template ids with this execution's durable identity.
        contract.request_id = self.request_id;
        contract.stage_id = stage_id;
        // SALSA-3-45: a review-budget grant extends ONLY the review
        // stage's own turn and wall-time caps, by the fixed grant factor,
        // on this loaded copy. The loop budgets are the machine's
        // concern and stay exactly as they were.
        if self.extend_review_caps && matches!(dispatch.stage, ExecStage::Review) {
            contract.budgets.max_agent_turns =
                contract.budgets.max_agent_turns.map(extended_review_cap);
            contract.budgets.wall_time_seconds =
                extended_review_cap(contract.budgets.wall_time_seconds);
        }
        let inputs: BTreeMap<String, String> = dispatch
            .inputs
            .iter()
            .map(|input| (input.name.clone(), input.digest.clone()))
            .collect();
        std::fs::create_dir_all(&self.runtime.workspace_root).map_err(|error| DriverFailure {
            taxonomy: "tooling".to_owned(),
            detail: format!("cannot create workspace root: {error}"),
        })?;
        let workspace_root = self.runtime.workspace_root.clone();
        // SALSA-2-21: one stage span per dispatch, beneath the workflow
        // span; lifecycle events and model-call spans attach to it. Held
        // until after facade shutdown so every gateway span lands first.
        let stage_telemetry = self.spans.as_ref().and_then(|spans| {
            let stage_ref =
                StageReference::new(StageId::from_bytes(*stage_id.as_bytes())?, contract.name);
            let scope = std::sync::Arc::new(spans.telemetry.stage_span(
                &spans.workflow,
                &spans.request_ref,
                &stage_ref,
            ));
            Some((spans, stage_ref, scope))
        });
        let stage_span = stage_telemetry.as_ref().map(|(_, _, scope)| scope.clone());
        // MAMBO-V2-08: exactly the prepared test dispatch consumes the
        // machine-derived bar inputs; every other stage (and an unprepared
        // test) runs the fail-closed default context.
        let bar = if dispatch.stage == ExecStage::Test {
            self.pending_bar.take()
        } else {
            None
        };
        // Deterministic stages (test, verify) construct no facade and run
        // no model (ADR-0003).
        if matches!(dispatch.stage, ExecStage::Test | ExecStage::Verify) {
            let mut facade = NoFacade;
            self.run_blocking(
                &contract,
                inputs,
                &mut facade,
                &workspace_root,
                stage_id,
                stage_name,
                stage_span,
                bar,
            )
        } else {
            let span_sink: std::sync::Arc<dyn SpanSink> = match stage_telemetry.as_ref() {
                Some((spans, stage_ref, scope)) => std::sync::Arc::new(TelemetrySpanSink {
                    telemetry: spans.telemetry.clone(),
                    request_ref: spans.request_ref,
                    stage_ref: stage_ref.clone(),
                    parent: scope.clone(),
                }),
                None => std::sync::Arc::new(model_gateway::NoopSpanSink),
            };
            let handle = self
                .probabilistic_facade(stage_name, contract.budgets.wall_time_seconds, span_sink)
                .await?;
            let result = {
                let mut facade =
                    GatewayFacadeAccess::new(&handle, tokio::runtime::Handle::current());
                self.run_blocking(
                    &contract,
                    inputs,
                    &mut facade,
                    &workspace_root,
                    stage_id,
                    stage_name,
                    stage_span,
                    bar,
                )
            };
            handle.shutdown().await;
            result
        }
    }

    async fn stage_accounting(
        &mut self,
        stage: ExecStage,
        stage_id: Uuid,
    ) -> Result<StageAccounting, DriverFailure> {
        if matches!(stage, ExecStage::Test | ExecStage::Verify) {
            return Ok(StageAccounting::default());
        }
        let accounting = query_stage_attribution(
            &self.runtime.attribution_database_url,
            self.request_id,
            stage_id,
        )
        .await?;
        self.spent_usd += accounting
            .invocations
            .iter()
            .filter_map(|invocation| invocation.cost_usd)
            .sum::<f64>();
        Ok(accounting)
    }
}

/// Replay-stable attribution read for one `(request_id, stage_id)`:
/// invocation order is the gateway's own `invocation_id` sequence.
async fn query_stage_attribution(
    database_url: &str,
    request_id: Uuid,
    stage_id: Uuid,
) -> Result<StageAccounting, DriverFailure> {
    let failure = |detail: String| DriverFailure {
        taxonomy: "tooling".to_owned(),
        detail,
    };
    let (client, connection) = tokio_postgres::connect(database_url, tokio_postgres::NoTls)
        .await
        .map_err(|error| failure(format!("attribution connect failed: {error}")))?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let rows = client
        .query(
            "SELECT provider, model, input_tokens, cached_input_tokens, output_tokens, \
             cost_usd, accounting_class FROM model_gateway_attribution \
             WHERE request_id = $1 AND stage_id = $2 ORDER BY invocation_id",
            &[&request_id.to_string(), &stage_id.to_string()],
        )
        .await
        .map_err(|error| failure(format!("attribution query failed: {error}")))?;
    let mut invocations = Vec::with_capacity(rows.len());
    for row in rows {
        let accounting_class: String = row.get("accounting_class");
        let accounting = match accounting_class.as_str() {
            "gateway-metered" => Accounting::GatewayMetered,
            "agent-reconciled" => Accounting::AgentReconciled,
            "subscription-imputed" => Accounting::SubscriptionImputed,
            other => {
                return Err(failure(format!(
                    "unknown attribution accounting class: {other}"
                )));
            }
        };
        let to_u64 = |value: i64, field: &str| {
            u64::try_from(value).map_err(|_| failure(format!("{field} is negative")))
        };
        invocations.push(ModelInvocation {
            provider: row.get("provider"),
            model: row.get("model"),
            input_tokens: to_u64(row.get("input_tokens"), "input_tokens")?,
            cached_input_tokens: row
                .get::<_, Option<i64>>("cached_input_tokens")
                .map(|value| to_u64(value, "cached_input_tokens"))
                .transpose()?,
            output_tokens: to_u64(row.get("output_tokens"), "output_tokens")?,
            cost_usd: Some(row.get("cost_usd")),
            accounting,
            imputation_method: None,
        });
    }
    let performer = invocations
        .first()
        .map(|invocation| invocation.model.clone());
    Ok(StageAccounting {
        performer,
        invocations,
    })
}

// ---------------------------------------------------------------------------
// Dispatch entry.
// ---------------------------------------------------------------------------

/// Terminal response of one execution dispatch, as serialized data.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ExecutionDispatchResponse {
    /// `converged`, `escalated`, or `refused` (admission).
    pub status: String,
    /// The appended terminal envelope, parsed for callers.
    pub envelope: serde_json::Value,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}

/// Drives one execution request end to end against production
/// collaborators. Safe to replay: admission consumption, operation rows,
/// claims, and the terminal append are all idempotent under the durable
/// request identity.
pub async fn drive_execution(
    request: &ExecutionRequest,
    telemetry: Option<&Telemetry>,
) -> Result<ExecutionDispatchResponse, String> {
    let runtime = ExecutionRuntime::from_env()?;
    let config = runtime.engine_config()?;

    // SALSA-2-21: one workflow root span per dispatch when telemetry is
    // configured; stage spans parent to it inside the driver.
    let spans = telemetry.and_then(|telemetry| {
        let request_id = RequestId::from_bytes(*request.request_id.as_bytes())?;
        let request_ref = RequestReference::new(request_id, None);
        let workflow = telemetry.workflow_span(&request_ref);
        Some(ExecutionSpans {
            telemetry: telemetry.clone(),
            request_ref,
            workflow,
        })
    });

    let artifact_pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let factory_pool = sqlx::PgPool::connect(&runtime.factory_writer_database_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    let store = ArtifactStore::new(artifact_pool.clone());
    let approvals = Approvals::new(factory_pool.clone());
    let evidence_store = EvidenceStore::new(factory_pool.clone());
    let state = ExecutionStateRepo::new(factory_pool.clone());

    // SALSA-3-33: dispatch-time runs-index visibility, before admission and
    // before any evidence exists. Idempotent under the durable request id
    // (the CLI usually wrote the row at submission already); fail closed —
    // a run that cannot be made visible is not driven.
    if let Err(error) = crate::execution::dispatch::record_dispatch(
        &factory_pool,
        request.request_id,
        request.planning_request_id,
    )
    .await
    {
        close_pools(artifact_pool, factory_pool).await;
        return Err(format!(
            "execution dispatch-visibility write failed: {error}"
        ));
    }

    let registry_toml = std::fs::read(&runtime.test_commands_path).map_err(|error| {
        format!(
            "cannot read test-command registry {}: {error}",
            runtime.test_commands_path.display()
        )
    })?;
    let verify_registry_toml =
        std::fs::read(&runtime.verification_profiles_path).map_err(|error| {
            format!(
                "cannot read verification-profile registry {}: {error}",
                runtime.verification_profiles_path.display()
            )
        })?;

    let outcome = match admit(
        request,
        &approvals,
        &store,
        &evidence_store,
        &registry_toml,
        &verify_registry_toml,
    )
    .await
    {
        Err(error) => {
            let refusal = admission_refusal(request, &config, &evidence_store, &error).await;
            close_pools(artifact_pool, factory_pool).await;
            return refusal;
        }
        Ok((admission, consumption)) => {
            // MAMBO-6-04: a budget re-arm retry carries the dead take's
            // checkpoint in its free-form retry measures; the driver
            // resumes the code stage over it.
            let resume_checkpoint = rearm_resume_checkpoint(&request.retry_measures);
            // MAMBO-3-52: a re-arm retry carries the rejected take's
            // review-findings digests in its free-form retry measures; the
            // driver forwards them into the code stage as advisory input.
            let prior_take_findings = rearm_prior_take_findings(&request.retry_measures);
            let mut driver = RunnerStageDriver::new(
                runtime,
                store.clone(),
                request.request_id,
                admission.target.pinned_ref.clone(),
                admission.target.repository.clone(),
                config.budget_usd,
                spans,
                resume_checkpoint,
                prior_take_findings,
            );
            run_execution(
                request,
                &admission,
                Some(consumption),
                &config,
                &mut driver,
                &state,
                &store,
                &evidence_store,
            )
            .await
        }
    };
    let result = match outcome {
        Ok(terminal) => {
            let status = match &terminal.outcome {
                TerminalOutcome::Converged { .. } => "converged",
                TerminalOutcome::Escalated { .. } => "escalated",
            };
            serde_json::from_slice(&terminal.envelope)
                .map_err(|error| format!("terminal envelope is not JSON: {error}"))
                .map(|envelope| ExecutionDispatchResponse {
                    status: status.to_owned(),
                    envelope,
                    evidence_seq: terminal.evidence_seq,
                    evidence_hash: terminal.evidence_hash,
                })
        }
        Err(error) => Err(error.to_string()),
    };
    close_pools(artifact_pool, factory_pool).await;
    result
}

async fn close_pools(artifact_pool: sqlx::PgPool, factory_pool: sqlx::PgPool) {
    artifact_pool.close().await;
    factory_pool.close().await;
}

/// Drives one test-stage resume (SALSA-3-39) against production
/// collaborators: locates the accepted disposition and the escalated
/// terminal it resolves, recovers every dispatch input from durable
/// sources, and runs the resumed test through the merged runner. Safe to
/// replay: the narration append, the operation row, the claims, and the
/// terminal append are all idempotent under the durable request identity —
/// a replay after the resumed terminal landed returns it unchanged.
pub async fn drive_test_resume(
    request: &ExecutionResumeRequest,
    telemetry: Option<&Telemetry>,
) -> Result<ExecutionDispatchResponse, String> {
    let runtime = ExecutionRuntime::from_env()?;
    let config = runtime.engine_config()?;

    let spans = telemetry.and_then(|telemetry| {
        let request_id = RequestId::from_bytes(*request.request_id.as_bytes())?;
        let request_ref = RequestReference::new(request_id, None);
        let workflow = telemetry.workflow_span(&request_ref);
        Some(ExecutionSpans {
            telemetry: telemetry.clone(),
            request_ref,
            workflow,
        })
    });

    let artifact_pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let factory_pool = sqlx::PgPool::connect(&runtime.factory_writer_database_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    let store = ArtifactStore::new(artifact_pool.clone());
    let evidence_store = EvidenceStore::new(factory_pool.clone());
    let state = ExecutionStateRepo::new(factory_pool.clone());

    let outcome = match resume_facts(request, &runtime, &store, &evidence_store, &state).await {
        Ok((facts, target)) => {
            let mut driver = RunnerStageDriver::new(
                runtime,
                store.clone(),
                request.request_id,
                target.pinned_ref,
                target.repository,
                config.budget_usd,
                spans,
                None,
                Vec::new(),
            );
            run_test_resume(&facts, &mut driver, &state, &store, &evidence_store)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error),
    };
    let result = match outcome {
        Ok(terminal) => {
            let status = match &terminal.outcome {
                TerminalOutcome::Converged { .. } => "converged",
                TerminalOutcome::Escalated { .. } => "escalated",
            };
            serde_json::from_slice(&terminal.envelope)
                .map_err(|error| format!("terminal envelope is not JSON: {error}"))
                .map(|envelope| ExecutionDispatchResponse {
                    status: status.to_owned(),
                    envelope,
                    evidence_seq: terminal.evidence_seq,
                    evidence_hash: terminal.evidence_hash,
                })
        }
        Err(error) => Err(error),
    };
    close_pools(artifact_pool, factory_pool).await;
    result
}

/// Assembles the durable resume facts, fail-closed at every step: the
/// chain must carry an accepted disposition citing exactly the submitted
/// digest, that disposition must resolve an escalated execute terminal at
/// a resumable (pre-test) gate, a completed operation must have recorded a
/// patch, and the test command re-derives deterministically from the
/// committed registry exactly like admission (E-04) — the CAS put is
/// insert-only, so a replay converges on the same digest.
async fn resume_facts(
    request: &ExecutionResumeRequest,
    runtime: &ExecutionRuntime,
    store: &ArtifactStore,
    evidence_store: &EvidenceStore,
    state: &ExecutionStateRepo,
) -> Result<(ResumeFacts, super::admission::TargetBinding), String> {
    let (_, escalated) = accepted_resolution_target(request, evidence_store).await?;
    let Some(gate) = resumable_gate(&escalated) else {
        return Err(format!(
            "the accepted escalation of request {} is not resumable: resume applies only \
             to escalated execute terminals at a pre-test gate (code, review, fix)",
            request.request_id
        ));
    };
    let patch_digest = state
        .latest_completed_patch(request.request_id)
        .await
        .map_err(|error| format!("patch recovery failed: {error}"))?
        .ok_or_else(|| {
            format!(
                "request {} escalated at gate {gate} with no completed operation recording \
                 a patch; there is no candidate to test",
                request.request_id
            )
        })?;
    let registry_toml = std::fs::read(&runtime.test_commands_path).map_err(|error| {
        format!(
            "cannot read test-command registry {}: {error}",
            runtime.test_commands_path.display()
        )
    })?;
    let target_refs = escalated.provenance.target_refs.clone().unwrap_or_default();
    let target = super::admission::parse_sole_target(&target_refs)
        .map_err(|error| format!("target binding: {error:?}"))?;
    let test_command_bytes =
        super::test_commands::resolve_test_command(&registry_toml, &target.repository)
            .map_err(|error| format!("test-command resolution failed: {error}"))?;
    let test_command_digest = store
        .put(
            &test_command_bytes,
            "application/json",
            artifact_store::Provenance::Factory,
        )
        .await
        .map_err(|error| format!("test-command persistence failed: {error}"))?;
    let attempt = super::resume::next_test_attempt(&escalated);
    Ok((
        ResumeFacts {
            escalated,
            disposition_digest: request.disposition_digest.clone(),
            patch_digest,
            test_command_digest,
            attempt,
        },
        target,
    ))
}

/// Locates the accepted disposition citing exactly the submitted digest
/// and the escalated v2 execute terminal it resolves — the shared
/// fail-closed chain walk both resume flavors start from. Returns the full
/// parsed chain (for guards that scan every record) and the escalated
/// terminal.
async fn accepted_resolution_target(
    request: &ExecutionResumeRequest,
    evidence_store: &EvidenceStore,
) -> Result<
    (
        Vec<Option<contracts::EvidenceEnvelopeV2>>,
        contracts::EvidenceEnvelopeV2,
    ),
    String,
> {
    let records = evidence_store
        .get_by_request_id(&request.request_id.to_string())
        .await
        .map_err(|error| format!("evidence read failed: {error}"))?;
    // Declared-version parse only (never shape inference): records that do
    // not declare v2 cannot be the disposition or the escalated terminal.
    let parsed: Vec<Option<contracts::EvidenceEnvelopeV2>> = records
        .iter()
        .map(|record| {
            serde_json::from_slice::<contracts::EvidenceEnvelopeV2>(&record.envelope)
                .ok()
                .filter(|envelope| contracts::declares_v2_shape(&envelope.schema_version))
        })
        .collect();
    let disposition_position = parsed
        .iter()
        .position(|envelope| {
            envelope.as_ref().is_some_and(|envelope| {
                envelope.outcome.status == contracts::OutcomeStatus::Accepted
                    && envelope
                        .outcome
                        .disposition
                        .as_ref()
                        .is_some_and(|disposition| {
                            disposition.artifact_digest == request.disposition_digest
                        })
            })
        })
        .ok_or_else(|| {
            format!(
                "no accepted disposition citing {} exists for request {}",
                request.disposition_digest, request.request_id
            )
        })?;
    let disposition = parsed[disposition_position]
        .as_ref()
        .expect("position matched a parsed envelope");
    let resolves_seq = disposition
        .outcome
        .disposition
        .as_ref()
        .expect("position matched a disposition record")
        .resolves_evidence_seq;
    let resolved_position = records
        .iter()
        .position(|record| u64::try_from(record.seq) == Ok(resolves_seq))
        .ok_or_else(|| {
            format!("disposition resolves evidence seq {resolves_seq}, which is not in the chain")
        })?;
    let escalated = parsed[resolved_position].clone().ok_or_else(|| {
        format!(
            "the escalated record at seq {resolves_seq} is not a declared v2 envelope; \
             only v2 execute escalations are resumable"
        )
    })?;
    Ok((parsed, escalated))
}

/// Assembles the durable fix-resume facts (gap #73), fail-closed at every
/// step beyond the shared chain walk: the escalated terminal must be a
/// grantable review-hold exhaustion — or, for a re-arm (gap #79), a
/// resumable terminal carrying a NEVER-EXERCISED grant whose recorded N
/// equals the submitted one — the grant must be in bounds, the
/// exercised-aware one-grant rule must hold (a grant is spent once any
/// granted loop ran or its fate is uncertain; a replay of this resume's
/// own records cites the same disposition and passes), the latest held
/// review's completed operation row must record the findings artifact, a
/// completed operation must record a patch, and the ticket digest and
/// test command recover exactly like the admitted run. A re-arm bumps the
/// fix attempt numbering past each dead generation's dispatched-but-never-
/// completed row so the fresh dispatch never reads as in-doubt.
async fn fix_resume_facts(
    request: &ExecutionResumeRequest,
    runtime: &ExecutionRuntime,
    config: &EngineConfig,
    store: &ArtifactStore,
    evidence_store: &EvidenceStore,
    state: &ExecutionStateRepo,
) -> Result<(FixResumeFacts, super::admission::TargetBinding), String> {
    let granted = request
        .granted_review_loops
        .ok_or_else(|| "fix resume requires a granted review-loop extension".to_owned())?;
    validate_granted_review_loops(granted)?;
    let (parsed, escalated) = accepted_resolution_target(request, evidence_store).await?;
    // A re-arm (gap #79) resumes from the DEAD terminal of a prior resume
    // whose grant was never exercised; its recorded grant is the only
    // grant there is, so the submitted one must equal it exactly.
    if never_exercised_grant_terminal(&escalated) {
        let recorded = recorded_review_loop_grant(&escalated).ok_or_else(|| {
            format!(
                "request {} carries a never-exercised grant terminal whose recorded grant \
                 does not parse",
                request.request_id
            )
        })?;
        if granted != recorded {
            return Err(format!(
                "request {} re-arms its recorded, never-exercised review-loop grant of \
                 {recorded}; the resume request carries {granted} — a re-arm never changes \
                 the grant",
                request.request_id
            ));
        }
    } else if !grantable_review_exhaustion(&escalated) {
        return Err(format!(
            "the accepted escalation of request {} is not grantable: a review-loop grant \
             applies only to escalated execute terminals at the review gate carrying a \
             review-hold-exhaustion defect",
            request.request_id
        ));
    }
    // One grant per request, consumed by USE (gap #79): the grant is spent
    // once any grant-carrying terminal citing a different disposition
    // exercised a loop (or its exercise is uncertain — no measure, no
    // terminal yet). Records from this resume's own replay cite the same
    // disposition and pass through — the appends below are idempotent.
    if review_loop_grant_spent(parsed.iter().flatten(), Some(&request.disposition_digest)) {
        return Err(format!(
            "request {} already consumed its one-time review-loop grant; a further \
             exhaustion is not grantable again",
            request.request_id
        ));
    }
    let ticket_digest = admitted_ticket_digest(&escalated)?;
    let mut priors = fix_resume_priors(&escalated)?;
    // Each dead (never-exercised) generation's sole fix dispatch left a
    // dispatched-without-completion row at its attempt number; start the
    // re-armed numbering past them so the fresh dispatch is not in-doubt.
    priors.fix_attempts = priors.fix_attempts.saturating_add(dead_rearm_generations(
        parsed.iter().flatten(),
        &request.disposition_digest,
    ));
    let review_attempt = latest_held_review_attempt(&escalated)?;
    let review_attempt_i32 = i32::try_from(review_attempt)
        .map_err(|_| format!("review attempt {review_attempt} is out of range"))?;
    let findings_digest = state
        .completed_operation(request.request_id, "review", review_attempt_i32)
        .await
        .map_err(|error| format!("findings recovery failed: {error}"))?
        .and_then(|operation| {
            operation
                .outputs
                .iter()
                .find(|output| output.name == stage_runner::execution::REVIEW_FINDINGS_ARTIFACT)
                .map(|output| output.digest.clone())
        })
        .ok_or_else(|| {
            format!(
                "request {} records no completed review attempt {review_attempt} with a \
                 findings artifact; there is nothing for the resumed fix to consume",
                request.request_id
            )
        })?;
    let patch_digest = state
        .latest_completed_patch(request.request_id)
        .await
        .map_err(|error| format!("patch recovery failed: {error}"))?
        .ok_or_else(|| {
            format!(
                "request {} escalated at gate review with no completed operation recording \
                 a patch; there is no candidate to fix",
                request.request_id
            )
        })?;
    let registry_toml = std::fs::read(&runtime.test_commands_path).map_err(|error| {
        format!(
            "cannot read test-command registry {}: {error}",
            runtime.test_commands_path.display()
        )
    })?;
    let target_refs = escalated.provenance.target_refs.clone().unwrap_or_default();
    let target = super::admission::parse_sole_target(&target_refs)
        .map_err(|error| format!("target binding: {error:?}"))?;
    let test_command_bytes =
        super::test_commands::resolve_test_command(&registry_toml, &target.repository)
            .map_err(|error| format!("test-command resolution failed: {error}"))?;
    let test_command_digest = store
        .put(
            &test_command_bytes,
            "application/json",
            artifact_store::Provenance::Factory,
        )
        .await
        .map_err(|error| format!("test-command persistence failed: {error}"))?;
    // MAMBO-3-49: the resumed fix→verify loop needs the verify command,
    // re-derived from the committed registry exactly like admission does
    // (CAS puts are insert-only by digest, so replays converge).
    let verify_registry_toml =
        std::fs::read(&runtime.verification_profiles_path).map_err(|error| {
            format!(
                "cannot read verification-profile registry {}: {error}",
                runtime.verification_profiles_path.display()
            )
        })?;
    let verify_command_bytes = super::verification_profiles::resolve_verify_command(
        &verify_registry_toml,
        &target.repository,
    )
    .map_err(|error| format!("verify-command resolution failed: {error}"))?;
    let verify_command_digest = store
        .put(
            &verify_command_bytes,
            "application/json",
            artifact_store::Provenance::Factory,
        )
        .await
        .map_err(|error| format!("verify-command persistence failed: {error}"))?;
    Ok((
        FixResumeFacts {
            escalated,
            disposition_digest: request.disposition_digest.clone(),
            granted_review_loops: granted,
            limits: config.limits,
            budget_usd: config.budget_usd,
            ticket_digest,
            test_command_digest,
            verify_command_digest,
            patch_digest,
            findings_digest,
            priors,
        },
        target,
    ))
}

/// Drives one fix-stage resume (gap #73) against production collaborators:
/// locates the accepted disposition and the grantable review-hold
/// exhaustion it resolves, recovers every dispatch input from durable
/// sources, and drives the resumed loop (fix → review → … → test) under
/// the extended review budget. Safe to replay: the narration append, the
/// operation rows, the claims, and the latest-keyed terminal append are
/// all idempotent under the durable request identity.
pub async fn drive_fix_resume(
    request: &ExecutionResumeRequest,
    telemetry: Option<&Telemetry>,
) -> Result<ExecutionDispatchResponse, String> {
    let runtime = ExecutionRuntime::from_env()?;
    let config = runtime.engine_config()?;

    let spans = telemetry.and_then(|telemetry| {
        let request_id = RequestId::from_bytes(*request.request_id.as_bytes())?;
        let request_ref = RequestReference::new(request_id, None);
        let workflow = telemetry.workflow_span(&request_ref);
        Some(ExecutionSpans {
            telemetry: telemetry.clone(),
            request_ref,
            workflow,
        })
    });

    let artifact_pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let factory_pool = sqlx::PgPool::connect(&runtime.factory_writer_database_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    let store = ArtifactStore::new(artifact_pool.clone());
    let evidence_store = EvidenceStore::new(factory_pool.clone());
    let state = ExecutionStateRepo::new(factory_pool.clone());

    let outcome =
        match fix_resume_facts(request, &runtime, &config, &store, &evidence_store, &state).await {
            Ok((facts, target)) => {
                let mut driver = RunnerStageDriver::new(
                    runtime,
                    store.clone(),
                    request.request_id,
                    target.pinned_ref,
                    target.repository,
                    config.budget_usd,
                    spans,
                    None,
                    Vec::new(),
                );
                run_fix_resume(&facts, &mut driver, &state, &store, &evidence_store)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error),
        };
    let result = match outcome {
        Ok(terminal) => {
            let status = match &terminal.outcome {
                TerminalOutcome::Converged { .. } => "converged",
                TerminalOutcome::Escalated { .. } => "escalated",
            };
            serde_json::from_slice(&terminal.envelope)
                .map_err(|error| format!("terminal envelope is not JSON: {error}"))
                .map(|envelope| ExecutionDispatchResponse {
                    status: status.to_owned(),
                    envelope,
                    evidence_seq: terminal.evidence_seq,
                    evidence_hash: terminal.evidence_hash,
                })
        }
        Err(error) => Err(error),
    };
    close_pools(artifact_pool, factory_pool).await;
    result
}

/// Recovers every fact a review-budget resume (gap #88) needs, and the
/// target binding its driver runs against.
///
/// The shared chain walk establishes the accepted disposition and the
/// escalated terminal it resolves; this adds the gap-#88 boundaries: the
/// terminal must be a grantable review-stage budget exhaustion (review
/// gate, review-stage budget-stop defect, no review-hold-exhaustion
/// marker), the one-grant rule must hold (consumed by ARMING — a replay
/// of this resume's own records cites the same disposition and passes),
/// a completed operation must record the patch the dead review was
/// judging, and the passing verify report that review consumed must be
/// recoverable from the escalated terminal's own checks ledger. The
/// ticket digest, test command and verify command recover exactly like
/// the admitted run, so the resumed review re-reads the SAME pinned
/// inputs.
async fn review_budget_resume_facts(
    request: &ExecutionResumeRequest,
    runtime: &ExecutionRuntime,
    config: &EngineConfig,
    store: &ArtifactStore,
    evidence_store: &EvidenceStore,
    state: &ExecutionStateRepo,
) -> Result<(ReviewBudgetResumeFacts, super::admission::TargetBinding), String> {
    if request.granted_review_loops.is_some() {
        return Err(format!(
            "request {} carries both a review-budget grant and a review-loop grant; the \
             two grants are independent and are never armed together",
            request.request_id
        ));
    }
    let (parsed, escalated) = accepted_resolution_target(request, evidence_store).await?;
    if !grantable_review_budget_exhaustion(&escalated) {
        return Err(format!(
            "the accepted escalation of request {} is not grantable: a review-budget grant \
             applies only to escalated execute terminals at the review gate whose defect is \
             a review-stage budget stop",
            request.request_id
        ));
    }
    // One budget grant per request, consumed by ARMING (gap #88): any
    // record carrying the measure under a DIFFERENT disposition spends
    // it, so an extended review that dies on budget again is never
    // grantable again. This resume's own replay cites the same
    // disposition and passes — the appends below are idempotent.
    if review_budget_grant_spent(parsed.iter().flatten(), Some(&request.disposition_digest)) {
        return Err(format!(
            "request {} already consumed its one-time review-budget grant; a further \
             budget-terminal review is not grantable again",
            request.request_id
        ));
    }
    let ticket_digest = admitted_ticket_digest(&escalated)?;
    let priors = fix_resume_priors(&escalated)?;
    let verify_report_digest = latest_passing_verify_report(&escalated)?;
    let patch_digest = state
        .latest_completed_patch(request.request_id)
        .await
        .map_err(|error| format!("patch recovery failed: {error}"))?
        .ok_or_else(|| {
            format!(
                "request {} escalated at gate review with no completed operation recording \
                 a patch; there is no candidate for the resumed review to judge",
                request.request_id
            )
        })?;
    let registry_toml = std::fs::read(&runtime.test_commands_path).map_err(|error| {
        format!(
            "cannot read test-command registry {}: {error}",
            runtime.test_commands_path.display()
        )
    })?;
    let target_refs = escalated.provenance.target_refs.clone().unwrap_or_default();
    let target = super::admission::parse_sole_target(&target_refs)
        .map_err(|error| format!("target binding: {error:?}"))?;
    let test_command_bytes =
        super::test_commands::resolve_test_command(&registry_toml, &target.repository)
            .map_err(|error| format!("test-command resolution failed: {error}"))?;
    let test_command_digest = store
        .put(
            &test_command_bytes,
            "application/json",
            artifact_store::Provenance::Factory,
        )
        .await
        .map_err(|error| format!("test-command persistence failed: {error}"))?;
    let verify_registry_toml =
        std::fs::read(&runtime.verification_profiles_path).map_err(|error| {
            format!(
                "cannot read verification-profile registry {}: {error}",
                runtime.verification_profiles_path.display()
            )
        })?;
    let verify_command_bytes = super::verification_profiles::resolve_verify_command(
        &verify_registry_toml,
        &target.repository,
    )
    .map_err(|error| format!("verify-command resolution failed: {error}"))?;
    let verify_command_digest = store
        .put(
            &verify_command_bytes,
            "application/json",
            artifact_store::Provenance::Factory,
        )
        .await
        .map_err(|error| format!("verify-command persistence failed: {error}"))?;
    Ok((
        ReviewBudgetResumeFacts {
            escalated,
            disposition_digest: request.disposition_digest.clone(),
            limits: config.limits,
            budget_usd: config.budget_usd,
            ticket_digest,
            test_command_digest,
            verify_command_digest,
            patch_digest,
            verify_report_digest,
            priors,
        },
        target,
    ))
}

/// Drives one review-budget resume (gap #88) against production
/// collaborators: locates the accepted disposition and the grantable
/// review-stage budget exhaustion it resolves, recovers every dispatch
/// input from durable sources, and re-runs the REVIEW stage over the same
/// pinned artifacts under a driver armed with the fixed extended caps.
/// Safe to replay: the narration append, the operation rows, the claims,
/// and the latest-keyed terminal append are all idempotent under the
/// durable request identity.
pub async fn drive_review_budget_resume(
    request: &ExecutionResumeRequest,
    telemetry: Option<&Telemetry>,
) -> Result<ExecutionDispatchResponse, String> {
    let runtime = ExecutionRuntime::from_env()?;
    let config = runtime.engine_config()?;

    let spans = telemetry.and_then(|telemetry| {
        let request_id = RequestId::from_bytes(*request.request_id.as_bytes())?;
        let request_ref = RequestReference::new(request_id, None);
        let workflow = telemetry.workflow_span(&request_ref);
        Some(ExecutionSpans {
            telemetry: telemetry.clone(),
            request_ref,
            workflow,
        })
    });

    let artifact_pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .map_err(|error| format!("artifact database connect failed: {error}"))?;
    let factory_pool = sqlx::PgPool::connect(&runtime.factory_writer_database_url)
        .await
        .map_err(|error| format!("factory database connect failed: {error}"))?;
    let store = ArtifactStore::new(artifact_pool.clone());
    let evidence_store = EvidenceStore::new(factory_pool.clone());
    let state = ExecutionStateRepo::new(factory_pool.clone());

    let outcome = match review_budget_resume_facts(
        request,
        &runtime,
        &config,
        &store,
        &evidence_store,
        &state,
    )
    .await
    {
        Ok((facts, target)) => {
            // SALSA-3-45: the ONLY place the extended review caps are
            // armed. Every other drive constructs the driver unarmed.
            let mut driver = RunnerStageDriver::new(
                runtime,
                store.clone(),
                request.request_id,
                target.pinned_ref,
                target.repository,
                config.budget_usd,
                spans,
                None,
                Vec::new(),
            )
            .with_extended_review_caps();
            run_review_budget_resume(&facts, &mut driver, &state, &store, &evidence_store)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error),
    };
    let result = match outcome {
        Ok(terminal) => {
            let status = match &terminal.outcome {
                TerminalOutcome::Converged { .. } => "converged",
                TerminalOutcome::Escalated { .. } => "escalated",
            };
            serde_json::from_slice(&terminal.envelope)
                .map_err(|error| format!("terminal envelope is not JSON: {error}"))
                .map(|envelope| ExecutionDispatchResponse {
                    status: status.to_owned(),
                    envelope,
                    evidence_seq: terminal.evidence_seq,
                    evidence_hash: terminal.evidence_hash,
                })
        }
        Err(error) => Err(error),
    };
    close_pools(artifact_pool, factory_pool).await;
    result
}

/// Appends the fail-closed admission-refusal terminal envelope and shapes
/// the refused response. Idempotent: the envelope is a pure function of the
/// request and the refusal reason.
async fn admission_refusal(
    request: &ExecutionRequest,
    config: &EngineConfig,
    evidence_store: &EvidenceStore,
    error: &AdmissionError,
) -> Result<ExecutionDispatchResponse, String> {
    let envelope = admission_failure_envelope(request, config, &error.to_string());
    let (seq, hash) =
        evidence_store
            .append_idempotent(&envelope)
            .await
            .map_err(|append_error| {
                format!("admission refused ({error}) and refusal append failed: {append_error}")
            })?;
    let envelope_json = serde_json::from_slice(&envelope)
        .map_err(|parse_error| format!("refusal envelope is not JSON: {parse_error}"))?;
    Ok(ExecutionDispatchResponse {
        status: "refused".to_owned(),
        envelope: envelope_json,
        evidence_seq: seq,
        evidence_hash: hash,
    })
}

/// Fails closed before provisioning or reserving daily spend if an execution
/// stage pairs the pinned Codex CLI harness with an OpenRouter route (pinned
/// Codex `rust-v0.171.0` emits `additional_tools` inside `/v1/responses`,
/// which OpenRouter rejects with HTTP 400).
fn validate_harness_provider_compatibility(
    stage_name: &str,
    harness: stage_runner::adapters::Harness,
    routing: &RoutingTable,
) -> Result<(), String> {
    let route = routing
        .route(stage_name)
        .map_err(|error| error.to_string())?;
    if harness == stage_runner::adapters::Harness::Codex && route.provider == OPENROUTER_PROVIDER {
        return Err(format!(
            "stage {stage_name:?} routes to provider {OPENROUTER_PROVIDER:?} with harness \"codex\", \
             which OpenRouter /v1/responses rejects (additional_tools); set \
             MAMBO_HARNESS_PATH=config/harness.openrouter.toml to run OpenRouter execution stages on \"claude\""
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::StageName;
    use evidence::telemetry::{
        GEN_AI_PROVIDER_NAME_ATTRIBUTE, GEN_AI_REQUEST_MODEL_ATTRIBUTE,
        GEN_AI_USAGE_CACHED_INPUT_TOKENS_ATTRIBUTE, GEN_AI_USAGE_INPUT_TOKENS_ATTRIBUTE,
        GEN_AI_USAGE_OUTPUT_TOKENS_ATTRIBUTE, REQUEST_ID_ATTRIBUTE, STAGE_ID_ATTRIBUTE,
        STAGE_NAME_ATTRIBUTE,
    };
    use std::sync::Arc;

    fn references() -> (RequestReference, StageReference, Uuid, Uuid) {
        let request_uuid = Uuid::now_v7();
        let stage_uuid = Uuid::now_v7();
        let request_id = RequestId::from_bytes(*request_uuid.as_bytes()).expect("v7");
        let stage_id = StageId::from_bytes(*stage_uuid.as_bytes()).expect("v7");
        (
            RequestReference::new(request_id, None),
            StageReference::new(stage_id, StageName::Code),
            request_uuid,
            stage_uuid,
        )
    }

    fn attribute<'a>(attributes: &'a [(String, String)], key: &str) -> Option<&'a str> {
        attributes
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    /// Every lifecycle event variant lands on the stage span as a named
    /// span event, and the stage span itself carries the correlation
    /// attributes. Payloads stay identifiers, counts, and statuses.
    #[test]
    fn event_sink_records_every_execution_event_variant_on_the_stage_span() {
        let (telemetry, capture) = Telemetry::capturing();
        let (request_ref, stage_ref, request_uuid, stage_uuid) = references();
        let workflow = telemetry.workflow_span(&request_ref);
        let stage = Arc::new(telemetry.stage_span(&workflow, &request_ref, &stage_ref));
        let events = vec![
            ExecutionEvent::WorkspaceProvisioned,
            ExecutionEvent::PatchMaterialized {
                head: "0123abcd".to_owned(),
            },
            ExecutionEvent::FacadeRegistered,
            ExecutionEvent::SandboxLaunchStarted,
            ExecutionEvent::SandboxLaunched,
            ExecutionEvent::SandboxLaunchTimeout,
            ExecutionEvent::SandboxLaunchCleanupCompleted,
            ExecutionEvent::WorkloadExecStarted,
            ExecutionEvent::HarnessSelected {
                harness: "claude".to_owned(),
            },
            ExecutionEvent::AgentCompleted { success: true },
            ExecutionEvent::TestCompleted { success: false },
            ExecutionEvent::VerifyCompleted { success: true },
            ExecutionEvent::WorkloadExecTimeout,
            ExecutionEvent::WorkloadExecTerminated,
            ExecutionEvent::SandboxQuiesced { timed_out: true },
            ExecutionEvent::ArtifactExported {
                name: "patch.diff".to_owned(),
            },
            ExecutionEvent::CasPersisted {
                name: "patch.diff".to_owned(),
                digest: "sha256:00".to_owned(),
            },
            ExecutionEvent::FacadeWireProfileSelected {
                profile: "responses-sse".to_owned(),
            },
            ExecutionEvent::FacadeTokenizerCounted {
                actual_input_tokens: 321,
            },
            ExecutionEvent::FacadeTransportRetry { attempt: 2 },
            ExecutionEvent::FacadeRevoked {
                requests_served: 4,
                budget_stop: Some("TurnCapExceeded".to_owned()),
            },
            ExecutionEvent::CheckpointCommitted {
                sha: "0123456789abcdef0123456789abcdef01234567".to_owned(),
                branch: "checkpoint/0199c0de".to_owned(),
            },
            ExecutionEvent::CheckpointResumed {
                head: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            },
            ExecutionEvent::CheckpointResumeFallback {
                detail: "checkpoint unavailable".to_owned(),
            },
            ExecutionEvent::SandboxDestroyed,
        ];
        let expected: Vec<&'static str> = events.iter().map(ExecutionEvent::name).collect();
        let mut sink = ExecutionEventSink {
            span: Some(Arc::clone(&stage)),
        };
        for event in events {
            sink.record(event);
        }
        drop(sink);
        drop(stage);
        drop(workflow);
        telemetry.flush().expect("flush");

        let spans = capture.spans();
        let stage_span = spans
            .iter()
            .find(|span| span.name == "factory.stage")
            .expect("stage span exported");
        assert_eq!(
            attribute(&stage_span.attributes, REQUEST_ID_ATTRIBUTE),
            Some(request_uuid.to_string().as_str())
        );
        assert_eq!(
            attribute(&stage_span.attributes, STAGE_ID_ATTRIBUTE),
            Some(stage_uuid.to_string().as_str())
        );
        assert_eq!(
            attribute(&stage_span.attributes, STAGE_NAME_ATTRIBUTE),
            Some("code")
        );
        let recorded: Vec<&str> = stage_span
            .events
            .iter()
            .map(|event| event.name.as_str())
            .collect();
        assert_eq!(recorded, expected);
        let revoked = stage_span
            .events
            .iter()
            .find(|event| event.name == "facade_revoked")
            .expect("facade_revoked event");
        assert_eq!(attribute(&revoked.attributes, "requests_served"), Some("4"));
        assert_eq!(
            attribute(&revoked.attributes, "budget_stop"),
            Some("TurnCapExceeded")
        );
        let counted = stage_span
            .events
            .iter()
            .find(|event| event.name == "tokenizer_counted")
            .expect("tokenizer_counted event");
        assert_eq!(
            attribute(&counted.attributes, "actual_input_tokens"),
            Some("321")
        );
    }

    /// A sink with no stage span is a silent no-op (telemetry absent).
    #[test]
    fn event_sink_without_a_span_discards_events() {
        let mut sink = ExecutionEventSink { span: None };
        sink.record(ExecutionEvent::WorkspaceProvisioned);
    }

    /// The gateway span sink turns an `InvocationSpan` into a GenAI
    /// model-call span under the stage span, with usage attributes and the
    /// budget-clamp event; recording never returns an error.
    #[tokio::test]
    async fn span_sink_records_invocation_spans_with_gen_ai_usage_attributes() {
        let (telemetry, capture) = Telemetry::capturing();
        let (request_ref, stage_ref, request_uuid, stage_uuid) = references();
        let workflow = telemetry.workflow_span(&request_ref);
        let stage = Arc::new(telemetry.stage_span(&workflow, &request_ref, &stage_ref));
        let sink = TelemetrySpanSink {
            telemetry: telemetry.clone(),
            request_ref,
            stage_ref,
            parent: Arc::clone(&stage),
        };
        let invocation = InvocationSpan {
            request_id: request_uuid.to_string(),
            stage_id: stage_uuid.to_string(),
            operation_name: "chat",
            provider: "stub-provider".to_owned(),
            model: "stub-model".to_owned(),
            input_tokens: 200,
            output_tokens: 12,
            cached_input_tokens: Some(8),
            cache_hit_rate: 0.04,
            routing_table_version: "v2".to_owned(),
            event: Some(GatewaySpanEvent::BudgetClampTruncation),
        };
        sink.record(&invocation).await.expect("record is total");
        drop(sink);
        drop(stage);
        drop(workflow);
        telemetry.flush().expect("flush");

        let spans = capture.spans();
        let call = spans
            .iter()
            .find(|span| span.name == "gen_ai.client.operation")
            .expect("model-call span exported");
        assert_eq!(
            attribute(&call.attributes, REQUEST_ID_ATTRIBUTE),
            Some(request_uuid.to_string().as_str())
        );
        assert_eq!(
            attribute(&call.attributes, STAGE_ID_ATTRIBUTE),
            Some(stage_uuid.to_string().as_str())
        );
        assert_eq!(
            attribute(&call.attributes, GEN_AI_PROVIDER_NAME_ATTRIBUTE),
            Some("stub-provider")
        );
        assert_eq!(
            attribute(&call.attributes, GEN_AI_REQUEST_MODEL_ATTRIBUTE),
            Some("stub-model")
        );
        assert_eq!(
            attribute(&call.attributes, GEN_AI_USAGE_INPUT_TOKENS_ATTRIBUTE),
            Some("200")
        );
        assert_eq!(
            attribute(&call.attributes, GEN_AI_USAGE_OUTPUT_TOKENS_ATTRIBUTE),
            Some("12")
        );
        assert_eq!(
            attribute(&call.attributes, GEN_AI_USAGE_CACHED_INPUT_TOKENS_ATTRIBUTE),
            Some("8")
        );
        assert_eq!(call.events.len(), 1);
        assert_eq!(call.events[0].name, "budget_clamp_truncation");
    }

    /// SALSA-3-04: a daily-ceiling refusal span surfaces as a
    /// `daily_ceiling_refusal` event carrying the exhausted UTC day.
    #[tokio::test]
    async fn span_sink_records_the_daily_ceiling_refusal_event_with_its_utc_day() {
        let (telemetry, capture) = Telemetry::capturing();
        let (request_ref, stage_ref, request_uuid, stage_uuid) = references();
        let workflow = telemetry.workflow_span(&request_ref);
        let stage = Arc::new(telemetry.stage_span(&workflow, &request_ref, &stage_ref));
        let sink = TelemetrySpanSink {
            telemetry: telemetry.clone(),
            request_ref,
            stage_ref,
            parent: Arc::clone(&stage),
        };
        let invocation = InvocationSpan {
            request_id: request_uuid.to_string(),
            stage_id: stage_uuid.to_string(),
            operation_name: "admission",
            provider: "stub-provider".to_owned(),
            model: "stub-model".to_owned(),
            input_tokens: 0,
            output_tokens: 0,
            cached_input_tokens: None,
            cache_hit_rate: 0.0,
            routing_table_version: "v2".to_owned(),
            event: Some(GatewaySpanEvent::DailyCeilingRefusal {
                utc_day: "2026-11-29".to_owned(),
            }),
        };
        sink.record(&invocation).await.expect("record is total");
        drop(sink);
        drop(stage);
        drop(workflow);
        telemetry.flush().expect("flush");

        let spans = capture.spans();
        let call = spans
            .iter()
            .find(|span| span.name == "gen_ai.client.operation")
            .expect("model-call span exported");
        assert_eq!(call.events.len(), 1);
        assert_eq!(call.events[0].name, "daily_ceiling_refusal");
        assert_eq!(
            attribute(&call.events[0].attributes, "utc_day"),
            Some("2026-11-29")
        );
    }

    /// Invalid provider/model metadata is dropped rather than surfaced as
    /// a gateway error: recording stays total.
    #[tokio::test]
    async fn span_sink_drops_invalid_metadata_without_failing_the_invocation() {
        let (telemetry, capture) = Telemetry::capturing();
        let (request_ref, stage_ref, request_uuid, stage_uuid) = references();
        let workflow = telemetry.workflow_span(&request_ref);
        let stage = Arc::new(telemetry.stage_span(&workflow, &request_ref, &stage_ref));
        let sink = TelemetrySpanSink {
            telemetry: telemetry.clone(),
            request_ref,
            stage_ref,
            parent: Arc::clone(&stage),
        };
        let invocation = InvocationSpan {
            request_id: request_uuid.to_string(),
            stage_id: stage_uuid.to_string(),
            operation_name: "chat",
            provider: "has spaces \u{7}".to_owned(),
            model: "stub-model".to_owned(),
            input_tokens: 1,
            output_tokens: 1,
            cached_input_tokens: None,
            cache_hit_rate: 0.0,
            routing_table_version: "v2".to_owned(),
            event: None,
        };
        sink.record(&invocation).await.expect("record is total");
        drop(sink);
        drop(stage);
        drop(workflow);
        telemetry.flush().expect("flush");
        assert!(
            capture
                .spans()
                .iter()
                .all(|span| span.name != "gen_ai.client.operation")
        );
    }

    #[test]
    fn codex_harness_with_openrouter_route_fails_closed_before_provisioning() {
        let openrouter_routing: RoutingTable =
            include_str!("../../../../config/routing.openrouter.toml")
                .parse()
                .expect("openrouter routing");
        let err = validate_harness_provider_compatibility(
            "review",
            stage_runner::adapters::Harness::Codex,
            &openrouter_routing,
        )
        .expect_err("Codex + OpenRouter must be refused");
        assert!(err.contains("MAMBO_HARNESS_PATH=config/harness.openrouter.toml"));
        assert!(
            validate_harness_provider_compatibility(
                "review",
                stage_runner::adapters::Harness::Claude,
                &openrouter_routing,
            )
            .is_ok()
        );

        let shipped_routing: RoutingTable = include_str!("../../../../config/routing.v2.toml")
            .parse()
            .expect("shipped routing");
        assert!(
            validate_harness_provider_compatibility(
                "review",
                stage_runner::adapters::Harness::Codex,
                &shipped_routing,
            )
            .is_ok()
        );
    }
}
