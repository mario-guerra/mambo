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
use model_gateway::{
    FacadeHandle, Gateway, NoopSpanSink, OpenAiCompatibleClient, PostgresAttributionStore,
    RoutingTable,
};
use sandbox::load_config;
use stage_runner::execution::{
    DockerExecSupervisor, EventSink, ExecutionCas, ExecutionDeps, ExecutionError, ExecutionEvent,
    ExecutionRequest as RunnerStageRequest, FacadeAccess, FacadeLease, FacadeRegisterError,
    GatewayFacadeAccess, PlaneAStageSandbox, run_execution_stage,
};
use uuid::Uuid;

use super::ExecutionRequest;
use super::admission::{AdmissionError, admit};
use super::engine::{
    DriverFailure, DriverStageOutcome, EngineConfig, StageAccounting, StageDriver,
    admission_failure_envelope, run_execution,
};
use super::machine::{ExecStage, LoopLimits, NamedDigest, StageDispatch, TerminalOutcome};
use super::persistence::ExecutionStateRepo;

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
        let repository_root = PathBuf::from(required("SALSA_REPOSITORY_ROOT")?);
        let checkout_root = PathBuf::from(required("SALSA_CHECKOUT_ROOT")?);
        let routing_table_path = std::env::var("SALSA_ROUTING_TABLE_PATH").map_or_else(
            |_| repository_root.join("config/routing.v2.toml"),
            Into::into,
        );
        let test_commands_path = std::env::var("SALSA_TEST_COMMANDS_PATH").map_or_else(
            |_| repository_root.join("config/test-commands.v1.toml"),
            Into::into,
        );
        let plane_a_config_path = std::env::var("SALSA_PLANE_A_CONFIG_PATH")
            .map_or_else(|_| repository_root.join("config/plane-a.toml"), Into::into);
        let workspace_root = std::env::var("SALSA_EXECUTION_WORKSPACE_ROOT")
            .map_or_else(|_| checkout_root.join(".execution-workspaces"), Into::into);
        let facade_bind = std::env::var("SALSA_EXECUTION_FACADE_BIND")
            .unwrap_or_else(|_| "127.0.0.1:0".to_owned())
            .parse()
            .map_err(|error| format!("SALSA_EXECUTION_FACADE_BIND is invalid: {error}"))?;
        Ok(Self {
            contract_root: PathBuf::from(required("SALSA_STAGE_CONTRACT_ROOT")?),
            repository_root,
            checkout_root,
            routing_table_path,
            test_commands_path,
            plane_a_config_path,
            workspace_root,
            facade_bind,
            artifact_database_url: required("SALSA_ARTIFACT_DATABASE_URL")?,
            factory_writer_database_url: required("FACTORY_WRITER_DATABASE_URL")?,
            attribution_database_url: required("SALSA_ATTRIBUTION_DATABASE_URL")?,
        })
    }

    fn load_contract(&self, stage: &str) -> Result<StageContract, String> {
        let path = self.contract_root.join(format!("{stage}.v0.json"));
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("cannot read stage contract {}: {error}", path.display()))?;
        serde_json::from_slice(&bytes)
            .map_err(|error| format!("stage contract {} is invalid: {error}", path.display()))
    }

    /// Engine configuration from durable sources only: loop limits from the
    /// frozen review/test contracts, budget from the committed routing
    /// table's `request_budget_defaults.execution_usd`.
    pub fn engine_config(&self) -> Result<EngineConfig, String> {
        let review = self.load_contract("review")?;
        let test = self.load_contract("test")?;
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

/// Discarding event sink: runner lifecycle events are advisory here; every
/// evidential fact is re-derived from durable rows.
struct DiscardEvents;

impl EventSink for DiscardEvents {
    fn record(&mut self, _event: ExecutionEvent) {}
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
}

impl RunnerStageDriver {
    #[must_use]
    pub fn new(
        runtime: ExecutionRuntime,
        store: ArtifactStore,
        request_id: Uuid,
        pinned_base: String,
        repository: String,
        budget_usd: f64,
    ) -> Self {
        Self {
            runtime,
            store,
            request_id,
            pinned_base,
            repository,
            budget_usd,
            spent_usd: 0.0,
        }
    }

    async fn probabilistic_facade(
        &self,
        wall_time_seconds: u64,
    ) -> Result<FacadeHandle, DriverFailure> {
        let tooling = |detail: String| DriverFailure {
            taxonomy: "tooling".to_owned(),
            detail,
        };
        let routing_text = std::fs::read_to_string(&self.runtime.routing_table_path)
            .map_err(|error| tooling(format!("cannot read routing table: {error}")))?;
        let routing =
            RoutingTable::from_str(&routing_text).map_err(|error| tooling(error.to_string()))?;
        let provider =
            OpenAiCompatibleClient::from_env(std::time::Duration::from_secs(wall_time_seconds))
                .map_err(|error| tooling(error.to_string()))?;
        let (client, connection) = tokio_postgres::connect(
            &self.runtime.attribution_database_url,
            tokio_postgres::NoTls,
        )
        .await
        .map_err(|error| tooling(format!("attribution connect failed: {error}")))?;
        tokio::spawn(async move {
            let _ = connection.await;
        });
        let gateway = Gateway::new(
            routing,
            provider,
            std::sync::Arc::new(PostgresAttributionStore::new(client)),
            std::sync::Arc::new(NoopSpanSink),
        );
        FacadeHandle::bind(gateway, self.runtime.facade_bind)
            .await
            .map_err(|error| tooling(format!("facade bind failed: {error}")))
    }

    fn run_blocking(
        &self,
        contract: &StageContract,
        inputs: BTreeMap<String, String>,
        facade: &mut dyn FacadeAccess,
        workspace_root: &Path,
        stage_id: Uuid,
        stage_name: &str,
    ) -> Result<DriverStageOutcome, DriverFailure> {
        let tooling = |detail: String| DriverFailure {
            taxonomy: "tooling".to_owned(),
            detail,
        };
        let sandbox_config = load_config(&self.runtime.plane_a_config_path)
            .map_err(|error| tooling(format!("plane-a config failed: {error}")))?;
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
        let mut events = DiscardEvents;
        let request = RunnerStageRequest {
            contract,
            pinned_base: self.pinned_base.clone(),
            inputs,
            remaining_request_usd: (self.budget_usd - self.spent_usd).max(0.0),
        };
        let mut deps = ExecutionDeps {
            repository_root: &self.runtime.repository_root,
            cas: &mut cas,
            facade,
            sandbox: &mut sandbox,
            supervisor: &mut supervisor,
            events: &mut events,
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
            }),
            Err(ExecutionError::CleanupFailed { report, .. }) => Ok(DriverStageOutcome {
                verdict: report.verdict,
                artifacts: report
                    .artifacts
                    .into_iter()
                    .map(|artifact| NamedDigest::new(&artifact.name, &artifact.digest))
                    .collect(),
                cleanup_failed: true,
            }),
            Err(ExecutionError::Failure(failure)) => Err(DriverFailure {
                taxonomy: format!("{:?}", failure.taxonomy),
                detail: failure.detail,
            }),
        }
    }
}

impl StageDriver for RunnerStageDriver {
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
        if dispatch.stage == ExecStage::Test {
            let mut facade = NoFacade;
            self.run_blocking(
                &contract,
                inputs,
                &mut facade,
                &workspace_root,
                stage_id,
                stage_name,
            )
        } else {
            let handle = self
                .probabilistic_facade(contract.budgets.wall_time_seconds)
                .await?;
            let result = {
                let mut facade = GatewayFacadeAccess::new(&handle);
                self.run_blocking(
                    &contract,
                    inputs,
                    &mut facade,
                    &workspace_root,
                    stage_id,
                    stage_name,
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
        if stage == ExecStage::Test {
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
) -> Result<ExecutionDispatchResponse, String> {
    let runtime = ExecutionRuntime::from_env()?;
    let config = runtime.engine_config()?;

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

    let registry_toml = std::fs::read(&runtime.test_commands_path).map_err(|error| {
        format!(
            "cannot read test-command registry {}: {error}",
            runtime.test_commands_path.display()
        )
    })?;

    let outcome = match admit(request, &approvals, &store, &evidence_store, &registry_toml).await {
        Err(error) => {
            let refusal = admission_refusal(request, &config, &evidence_store, &error).await;
            close_pools(artifact_pool, factory_pool).await;
            return refusal;
        }
        Ok((admission, consumption)) => {
            let mut driver = RunnerStageDriver::new(
                runtime,
                store.clone(),
                request.request_id,
                admission.target.pinned_ref.clone(),
                admission.target.repository.clone(),
                config.budget_usd,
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
