//! Durable workflow drivers for the planning/program/execution planes.
//!
//! The production driver is the Postgres run-state machine and resume
//! loop in [`engine`].

pub mod autonomy;
pub mod build_identity;
mod checkout;
pub mod consumption;
pub mod decomposition;
pub mod design_manifest;
pub mod engine;
pub mod execution;
mod member_lint;
pub mod plan_resume;
pub mod planning_ops;
pub mod planning_transcripts;
pub mod program;
pub mod program_authority;
pub mod program_dispatch;
pub mod workflow;

use artifact_store::ArtifactStore;
use contracts::StageContract;
use decomposition::{
    DecompositionRequest, DecompositionStageExecutionRequest, DecompositionStageExecutionResponse,
    decomposition_failed_stage, decomposition_fallback_failed_stage,
};
use evidence::telemetry::{RequestId, RequestReference, Telemetry};
use model_gateway::{
    AttributionStore, ContextArtifactUsage, ContextSegment, DailySpendLedger, DynamicSegment,
    Gateway, GatewayError, GatewayRequest, NoopSpanSink, OPENAI_COMPATIBLE_PROVIDER,
    OPENROUTER_PROVIDER, OpenAiCompatibleClient, PostgresAttributionStore,
    PostgresDailySpendLedger, PromptAssembly, ProviderError, RoutingTable, SchemaSegment, SpanSink,
    StageBudget, StaticSegment,
};
use planning_transcripts::{PlanningTranscriptTee, TranscribingGateway};
use program::{
    ProgramRequest, ProgramStageExecutionRequest, ProgramStageExecutionResponse,
    program_failed_stage, program_fallback_failed_stage,
};
use serde::{Deserialize, Serialize};
use stage_runner::{
    AccountedGatewayInvoker, GatewayAccounting, GatewayInvoker, GatewayReply, InvocationFailure,
    adapters::StageIdentityValues,
};
use std::{collections::BTreeMap, env, fs, str::FromStr, sync::Arc, time::Duration};
use workflow::{
    PlanningRequest, StageExecutionRequest, StageExecutionResponse, failed_stage,
    fallback_failed_stage,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurablePlanRequest {
    pub request: PlanningRequest,
    /// When present, this take revises the cited rejected draft instead of
    /// generating fresh (hill climbing). Default keeps every existing
    /// journaled submission deserializable.
    #[serde(default)]
    pub revision: Option<plan_resume::PlanRevisionBasis>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurableProgramRequest {
    pub request: ProgramRequest,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurableDecompositionRequest {
    pub request: DecompositionRequest,
}
/// The request that starts one program's dependency-aware dispatch.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProgramDispatchWorkflowRequest {
    pub program_id: uuid::Uuid,
}

async fn execute_landed_stage(
    request: StageExecutionRequest,
    store: ArtifactStore,
) -> StageExecutionResponse {
    let result = if is_deterministic(&request) {
        let mut gateway = NoCallGateway;
        execute_with_gateway(request.clone(), &mut gateway, &store)
            .await
            .map_err(|error| (error.to_string(), gateway.take_accounting()))
    } else {
        // B1 (hill-climbing plan): a probabilistic stage whose identity
        // (request_id, stage_name, sequence, input digests) was already
        // paid for reuses the recorded completion instead of re-buying
        // the model call. Fail-open at every step: no store, no row, or
        // divergent inputs all degrade to plain execution.
        if let Some(recorded) = recall_landed_stage(&request).await {
            return recorded;
        }
        match landed_gateway_invoker(&request).await {
            Ok(mut gateway) => execute_with_gateway(request.clone(), &mut gateway, &store)
                .await
                .map_err(|error| (error.to_string(), gateway.take_accounting())),
            Err(error) => Err((error, GatewayAccounting::default())),
        }
    };
    match result {
        Ok(result) => {
            let _ = audit_stage(&result.record);
            let response = StageExecutionResponse::Completed(result);
            if !is_deterministic(&request) {
                record_landed_stage(&request, &response).await;
            }
            response
        }
        Err((detail, accounting)) => {
            let failure = failed_stage(&request, detail.clone(), accounting)
                .unwrap_or_else(|_| fallback_failed_stage(&request, detail));
            let _ = audit_stage(&failure.record);
            // Failures are never recorded: a retry must retry.
            StageExecutionResponse::Failed(failure)
        }
    }
}

/// Connects the planning-operation store from the factory writer
/// environment, or `None` when unset (local harnesses) or unreachable —
/// the stage path never gates on it.
async fn planning_operation_store() -> Option<planning_ops::PlanningOperationStore> {
    let url = env::var("FACTORY_WRITER_DATABASE_URL").ok()?;
    let pool = sqlx::PgPool::connect(&url).await.ok()?;
    Some(planning_ops::PlanningOperationStore::new(pool))
}

async fn recall_landed_stage(request: &StageExecutionRequest) -> Option<StageExecutionResponse> {
    let store = planning_operation_store().await?;
    match store.recall(request).await {
        Ok(recorded) => recorded,
        Err(error) => {
            // Same degraded-capture posture as the transcript sinks.
            eprintln!(
                "planning-operation recall degraded to re-execution \
                 (stage {} sequence {}): {error}",
                request.name.as_str(),
                request.sequence
            );
            None
        }
    }
}

async fn record_landed_stage(request: &StageExecutionRequest, response: &StageExecutionResponse) {
    let Some(store) = planning_operation_store().await else {
        return;
    };
    if let Err(error) = store.record(request, response).await {
        eprintln!(
            "planning-operation record skipped (stage {} sequence {}): {error}",
            request.name.as_str(),
            request.sequence
        );
    }
}

/// B1 completion reuse for the program and decomposition planes: the same
/// fail-open recall/record posture as [`recall_landed_stage`], over the
/// generic keyed store API (the stage families share the one table under
/// plane-namespaced stage names).
async fn recall_recorded_completion<T: serde::de::DeserializeOwned>(
    key: &planning_ops::CompletionKey,
    inputs: &serde_json::Value,
) -> Option<T> {
    let store = planning_operation_store().await?;
    match store.recall_completion(key, inputs).await {
        Ok(recorded) => recorded,
        Err(error) => {
            // Same degraded-capture posture as the transcript sinks.
            eprintln!(
                "stage-completion recall degraded to re-execution \
                 (stage {} sequence {}): {error}",
                key.stage_name, key.sequence
            );
            None
        }
    }
}

async fn record_recorded_completion<T: serde::Serialize>(
    key: &planning_ops::CompletionKey,
    inputs: &serde_json::Value,
    response: &T,
) {
    let Some(store) = planning_operation_store().await else {
        return;
    };
    if let Err(error) = store.record_completion(key, inputs, response).await {
        eprintln!(
            "stage-completion record skipped (stage {} sequence {}): {error}",
            key.stage_name, key.sequence
        );
    }
}

fn program_completion_identity(
    request: &ProgramStageExecutionRequest,
) -> (planning_ops::CompletionKey, serde_json::Value) {
    (
        planning_ops::program_completion_key(
            request.program.id,
            request.name.as_str(),
            request.sequence,
        ),
        planning_ops::program_stage_inputs(&request.artifacts, request.rejection_note.as_deref()),
    )
}

fn decomposition_completion_identity(
    request: &DecompositionStageExecutionRequest,
) -> (planning_ops::CompletionKey, serde_json::Value) {
    let mut key = planning_ops::decomposition_completion_key(
        request.program.id,
        request.name.as_str(),
        request.sequence,
    );
    if request.mode == decomposition::DecompositionMode::Standard {
        key.stage_name = format!("decomposition-standard:{}", request.name.as_str());
    }
    (
        key,
        planning_ops::decomposition_stage_inputs(
            &request.artifacts,
            &request.prd_ref,
            request.rejection_note.as_deref(),
        ),
    )
}
async fn execute_with_gateway<G: AccountedGatewayInvoker>(
    request: StageExecutionRequest,
    gateway: &mut G,
    store: &ArtifactStore,
) -> Result<workflow::StageExecutionResult, workflow::PlanningError> {
    let request_id = RequestId::from_bytes(*request.invocation.request.request.id.as_bytes())
        .ok_or_else(|| {
            workflow::PlanningError::Validation("request id is not UUIDv7".to_owned())
        })?;
    let request_ref = RequestReference::new(request_id, request.risk_tier);
    workflow::execute_stage(request, gateway, None, None, &request_ref, store).await
}
async fn execute_landed_program_stage(
    request: ProgramStageExecutionRequest,
    store: ArtifactStore,
) -> ProgramStageExecutionResponse {
    let deterministic = matches!(
        request.name,
        contracts::ProgramStageName::IntakeClassify
            | contracts::ProgramStageName::ContextSnapshot
            | contracts::ProgramStageName::PrdLint
    );
    let result = if deterministic {
        let mut gateway = NoCallGateway;
        execute_program_with_gateway(request.clone(), &mut gateway, &store)
            .await
            .map_err(|error| (error.to_string(), gateway.take_accounting()))
    } else {
        // B1 (hill-climbing plan): same completion reuse as the member
        // planning plane — a probabilistic program stage already paid for
        // under this identity (program_id, stage, sequence, inputs)
        // replays its recorded completion instead of re-buying the model
        // call. No gateway call happens on recall, so no spend is
        // attributed twice. Fail-open at every step.
        let (key, inputs) = program_completion_identity(&request);
        if let Some(recorded) = recall_recorded_completion(&key, &inputs).await {
            return recorded;
        }
        match landed_program_gateway_invoker(&request).await {
            Ok(mut gateway) => execute_program_with_gateway(request.clone(), &mut gateway, &store)
                .await
                .map_err(|error| (error.to_string(), gateway.take_accounting())),
            Err(error) => Err((error, GatewayAccounting::default())),
        }
    };
    match result {
        Ok(result) => {
            let _ = audit_stage_name(result.record.name.as_str());
            let response = ProgramStageExecutionResponse::Completed(result);
            if !deterministic {
                let (key, inputs) = program_completion_identity(&request);
                record_recorded_completion(&key, &inputs, &response).await;
            }
            response
        }
        Err((detail, accounting)) => {
            let failure = program_failed_stage(&request, detail.clone(), accounting)
                .unwrap_or_else(|_| program_fallback_failed_stage(&request, detail));
            let _ = audit_stage_name(failure.record.name.as_str());
            ProgramStageExecutionResponse::Failed(failure)
        }
    }
}
async fn execute_program_with_gateway<G: AccountedGatewayInvoker>(
    request: ProgramStageExecutionRequest,
    gateway: &mut G,
    store: &ArtifactStore,
) -> Result<program::ProgramStageExecutionResult, workflow::PlanningError> {
    let request_id = RequestId::from_bytes(*request.program.id.as_bytes()).ok_or_else(|| {
        workflow::PlanningError::Validation("request id is not UUIDv7".to_owned())
    })?;
    let request_ref = RequestReference::new(request_id, request.risk_tier);
    program::execute_program_stage(request, gateway, None, None, &request_ref, store).await
}
async fn execute_landed_decomposition_stage(
    request: DecompositionStageExecutionRequest,
    store: ArtifactStore,
) -> Result<DecompositionStageExecutionResponse, String> {
    let deterministic = matches!(
        request.name,
        contracts::StageName::IntakeClassify | contracts::StageName::ContextSnapshot
    );
    let result = if deterministic {
        let mut gateway = NoCallGateway;
        execute_decomposition_with_gateway(request.clone(), &mut gateway, &store)
            .await
            .map_err(|error| (error.to_string(), gateway.take_accounting()))
    } else {
        // B1 (hill-climbing plan): same completion reuse as the member
        // planning plane. The recorded response is the POST-transform
        // completion, so a recall replays the Gate-D-transformed result
        // (its CAS artifacts are durable) without re-buying the model
        // call — and without re-attributing its spend.
        let (key, inputs) = decomposition_completion_identity(&request);
        if let Some(recorded) = recall_recorded_completion(&key, &inputs).await {
            return Ok(recorded);
        }
        if request.mode == decomposition::DecompositionMode::Legacy {
            return Err(format!(
                "legacy decomposition stage {} sequence {} has no recorded completion; \
                 resume it with the original engine",
                request.name.as_str(),
                request.sequence
            ));
        }
        match landed_decomposition_gateway_invoker(&request).await {
            Ok(mut gateway) => {
                execute_decomposition_with_gateway(request.clone(), &mut gateway, &store)
                    .await
                    .map_err(|error| (error.to_string(), gateway.take_accounting()))
            }
            Err(error) => Err((error, GatewayAccounting::default())),
        }
    };
    Ok(match result {
        // The shared production Gate-D transformer runs here, after a
        // successful Tickets-stage emission and before the completed
        // response is journaled or returned by the
        // `ProgramStageService::execute_decomposition` handler (this
        // function's return value is what `ctx.run` journals).
        Ok(result) => {
            match decomposition::transform_tickets_response(&request, result, &store).await {
                Ok(result) => {
                    let _ = audit_stage_name(result.record.name.as_str());
                    // Self-lint-exhausted completions are escalation-bound:
                    // like failures, a retry must retry, never reuse.
                    let reusable = !deterministic && result.self_lint_exhaustion.is_none();
                    let response = DecompositionStageExecutionResponse::Completed(Box::new(result));
                    if reusable {
                        let (key, inputs) = decomposition_completion_identity(&request);
                        record_recorded_completion(&key, &inputs, &response).await;
                    }
                    response
                }
                Err(error) => {
                    let failure = decomposition_fallback_failed_stage(&request, error.to_string());
                    let _ = audit_stage_name(failure.record.name.as_str());
                    DecompositionStageExecutionResponse::Failed(failure)
                }
            }
        }
        Err((detail, accounting)) => {
            let failure = decomposition_failed_stage(&request, detail.clone(), accounting)
                .unwrap_or_else(|_| decomposition_fallback_failed_stage(&request, detail));
            let _ = audit_stage_name(failure.record.name.as_str());
            DecompositionStageExecutionResponse::Failed(failure)
        }
    })
}
async fn execute_decomposition_with_gateway<G: AccountedGatewayInvoker>(
    request: DecompositionStageExecutionRequest,
    gateway: &mut G,
    store: &ArtifactStore,
) -> Result<decomposition::DecompositionStageExecutionResult, workflow::PlanningError> {
    let request_id = RequestId::from_bytes(*request.program.id.as_bytes()).ok_or_else(|| {
        workflow::PlanningError::Validation("request id is not UUIDv7".to_owned())
    })?;
    let request_ref = RequestReference::new(request_id, request.risk_tier);
    decomposition::execute_decomposition_stage(request, gateway, None, None, &request_ref, store)
        .await
}
/// Decomposition stages route by their frozen planning contract names
/// (`architect`, `tickets`, `critique`, `revise`); the whole run shares
/// the program request's identity for attribution.
async fn landed_decomposition_gateway_invoker(
    request: &DecompositionStageExecutionRequest,
) -> Result<TranscribingGateway<LandedGatewayInvoker>, String> {
    let contract_path = request
        .invocation
        .contract_root
        .join(format!("{}.v0.json", request.name.as_str()));
    let contract: StageContract =
        serde_json::from_slice(&fs::read(&contract_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let route = route_class(&contract)?;
    landed_invoker_with_contract(
        &request.invocation,
        &contract,
        route,
        request.sequence,
        request.prior_model_spend_usd,
        &request.artifacts,
    )
    .await
}
async fn landed_program_gateway_invoker(
    request: &ProgramStageExecutionRequest,
) -> Result<TranscribingGateway<LandedGatewayInvoker>, String> {
    let (contract, route) = match request.name {
        // The pm stage routes by its own program route class; its contract
        // is the versioned program stage contract (name-erased for the
        // frozen runner types by the loader).
        contracts::ProgramStageName::Pm => {
            let contract = program::load_pm_contract(&request.invocation.contract_root)
                .map_err(|error| error.to_string())?;
            if contract.model_route.is_none() {
                return Err("pm has no planning gateway route".to_owned());
            }
            (contract, "pm".to_owned())
        }
        other => {
            let name = program::planning_alias(other);
            let contract_path = request
                .invocation
                .contract_root
                .join(format!("{}.v0.json", name.as_str()));
            let contract: StageContract =
                serde_json::from_slice(&fs::read(&contract_path).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?;
            let route = route_class(&contract)?;
            (contract, route)
        }
    };
    landed_invoker_with_contract(
        &request.invocation,
        &contract,
        route,
        request.sequence,
        request.prior_model_spend_usd,
        &request.artifacts,
    )
    .await
}
fn is_deterministic(request: &StageExecutionRequest) -> bool {
    fs::read(
        request
            .invocation
            .contract_root
            .join(format!("{}.v0.json", request.name.as_str())),
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<StageContract>(&bytes).ok())
    .is_some_and(|contract| contract.kind == contracts::StageKind::Deterministic)
}
fn audit_stage(record: &contracts::StageRecord) -> Result<(), String> {
    audit_stage_name(record.name.as_str())
}
fn audit_stage_name(name: &str) -> Result<(), String> {
    if let Ok(path) = env::var("MAMBO_PLANNING_EFFECT_LOG") {
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        writeln!(file, "{name}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn landed_gateway_invoker(
    request: &StageExecutionRequest,
) -> Result<TranscribingGateway<LandedGatewayInvoker>, String> {
    let contract_path = request
        .invocation
        .contract_root
        .join(format!("{}.v0.json", request.name.as_str()));
    let contract: StageContract =
        serde_json::from_slice(&fs::read(&contract_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let route = route_class(&contract)?;
    landed_invoker_with_contract(
        &request.invocation,
        &contract,
        route,
        request.sequence,
        request.prior_model_spend_usd,
        &request.artifacts,
    )
    .await
}
/// Shared landed-invoker construction: routing table, provider, attribution
/// and daily-ledger connections, and per-stage budget arithmetic — used by
/// both the planning and program stage services. The returned invoker is
/// wrapped in the MAMBO-6-01 gateway tee: every request/response pair it
/// carries lands in `stage_transcripts` keyed by the same
/// `(request_id, stage_id)` the attribution rows use.
/// Builds a [`Gateway`] attaching only the upstream clients actually referenced
/// by `routing` (`openai-compatible` and/or `openrouter`), so OpenRouter-only
/// tables require only `OPENROUTER_API_KEY`.
pub(crate) fn build_gateway_for_routing(
    routing: RoutingTable,
    timeout: Duration,
    store: Arc<dyn AttributionStore>,
    spans: Arc<dyn SpanSink>,
    ledger: Arc<dyn DailySpendLedger>,
) -> Result<Gateway, String> {
    let provider = if routing.uses_provider(OPENAI_COMPATIBLE_PROVIDER) {
        Some(OpenAiCompatibleClient::from_env(timeout).map_err(|error| error.to_string())?)
    } else {
        None
    };
    let openrouter = if routing.uses_provider(OPENROUTER_PROVIDER) {
        Some(
            OpenAiCompatibleClient::openrouter_from_env(timeout)
                .map_err(|error| error.to_string())?,
        )
    } else {
        None
    };
    let gateway = match provider {
        Some(provider) => Gateway::new(routing, provider, store, spans, ledger),
        None => Gateway::new_without_default_provider(routing, store, spans, ledger),
    };
    Ok(match openrouter {
        Some(openrouter) => gateway.with_openrouter_provider(openrouter),
        None => gateway,
    })
}

async fn landed_invoker_with_contract(
    invocation: &workflow::ResolvedPlanningInvocation,
    contract: &StageContract,
    route_class: String,
    sequence: u32,
    prior_model_spend_usd: f64,
    artifacts: &BTreeMap<String, String>,
) -> Result<TranscribingGateway<LandedGatewayInvoker>, String> {
    let routing_path = RoutingTable::resolve_path_from_env(&invocation.repository_root);
    let routing =
        RoutingTable::from_str(&fs::read_to_string(routing_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    // OpenRouter calls cannot reconcile charges on ambiguous/timed-out
    // requests, so planning stages never retry OpenRouter transport errors.
    let allow_transport_retry = routing
        .route(&route_class)
        .map_err(|e| e.to_string())?
        .provider
        != OPENROUTER_PROVIDER;
    let database_url = env::var("MAMBO_ATTRIBUTION_DATABASE_URL")
        .map_err(|_| "MAMBO_ATTRIBUTION_DATABASE_URL is not set".to_owned())?;
    let (client, connection) = tokio_postgres::connect(&database_url, tokio_postgres::NoTls)
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    // SALSA-3-04: the daily spend ledger owns its own connection to the
    // same factory database; admission reservations must not serialize
    // behind attribution writes.
    let (ledger_client, ledger_connection) =
        tokio_postgres::connect(&database_url, tokio_postgres::NoTls)
            .await
            .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = ledger_connection.await;
    });
    let gateway = build_gateway_for_routing(
        routing,
        Duration::from_secs(contract.budgets.wall_time_seconds),
        Arc::new(PostgresAttributionStore::new(client)),
        Arc::new(NoopSpanSink),
        Arc::new(PostgresDailySpendLedger::new(ledger_client)),
    )?;
    let ceiling = invocation.request.request.budgets.cost_usd;
    let request_id = invocation.request.request.id.to_string();
    let stage_id = execution_stage_id(contract.stage_id, sequence).to_string();
    // MAMBO-6-01: the planning-plane transcript tee shares the factory
    // database the attribution writes target; it opens its own sink
    // lazily on the first gateway call and only ever degrades capture.
    let tee = PlanningTranscriptTee::from_process_env(
        tokio::runtime::Handle::current(),
        database_url,
        StageIdentityValues {
            request_id: request_id.clone(),
            stage_id: stage_id.clone(),
            stage_name: route_class.clone(),
        },
    );
    let invoker = LandedGatewayInvoker {
        gateway,
        handle: tokio::runtime::Handle::current(),
        request_id,
        stage_id,
        route_class,
        allow_transport_retry,
        budget: StageBudget {
            cost_usd: contract.budgets.cost_usd.unwrap_or(ceiling),
            wall_time_seconds: contract.budgets.wall_time_seconds,
            max_agent_turns: contract.budgets.max_agent_turns.unwrap_or(1),
        },
        remaining_request_usd: (ceiling - prior_model_spend_usd).max(0.0),
        // Several logical handles may alias one digest (the pm stage maps its
        // output to both prd.v1 and plan.v1), and the gateway refuses
        // duplicate artifact ids in one request, so attribute unique digests.
        input_artifacts: artifacts
            .values()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|artifact_id| ContextArtifactUsage {
                artifact_id,
                input_tokens: 0,
            })
            .collect(),
        stage_spend_usd: 0.0,
        accounting: GatewayAccounting::default(),
    };
    Ok(TranscribingGateway::new(invoker, tee))
}
// Routing v2: probabilistic stages route by contract name, one table route
// per stage. A stage name missing from the table fails closed at route
// lookup (RoutingError::UnknownRouteClass) — no tier fallback.
fn route_class(contract: &StageContract) -> Result<String, String> {
    if contract.model_route.is_some() {
        Ok(contract.name.as_str().to_owned())
    } else {
        Err(format!(
            "{} has no planning gateway route",
            contract.name.as_str()
        ))
    }
}
/// Backoff schedule between transport-class retry attempts of one
/// planning-stage gateway invocation: four attempts total, ~65s of
/// cumulative waiting, sized to ride out a provider endpoint blip
/// without stalling a stage for minutes.
const TRANSPORT_RETRY_BACKOFF: [std::time::Duration; 3] = [
    std::time::Duration::from_secs(5),
    std::time::Duration::from_secs(15),
    std::time::Duration::from_secs(45),
];
struct LandedGatewayInvoker {
    gateway: Gateway,
    handle: tokio::runtime::Handle,
    request_id: String,
    stage_id: String,
    route_class: String,
    allow_transport_retry: bool,
    budget: StageBudget,
    remaining_request_usd: f64,
    input_artifacts: Vec<ContextArtifactUsage>,
    stage_spend_usd: f64,
    accounting: GatewayAccounting,
}

fn invoke_with_optional_backoff<T>(
    allow_transport_retry: bool,
    backoffs: &[std::time::Duration],
    mut call: impl FnMut() -> Result<T, GatewayError>,
) -> Result<T, GatewayError> {
    let mut backoff = backoffs.iter();
    loop {
        match call() {
            Err(GatewayError::Provider(
                error @ (ProviderError::Transport(_) | ProviderError::Timeout),
            )) if allow_transport_retry => {
                if let Some(delay) = backoff.next() {
                    if !delay.is_zero() {
                        std::thread::sleep(*delay);
                    }
                } else {
                    break Err(GatewayError::Provider(error));
                }
            }
            other => break other,
        }
    }
}
impl GatewayInvoker for LandedGatewayInvoker {
    fn invoke(&mut self, prompt: &str) -> Result<GatewayReply, InvocationFailure> {
        let mut stage_budget = self.budget;
        stage_budget.cost_usd = (stage_budget.cost_usd - self.stage_spend_usd).max(0.0);
        let request = GatewayRequest {
            request_id: self.request_id.clone(),
            stage_id: self.stage_id.clone(),
            route_class: self.route_class.clone(),
            stage_budget,
            remaining_request_usd: (self.remaining_request_usd - self.stage_spend_usd).max(0.0),
            prompt: PromptAssembly::new(
                StaticSegment::new(""),
                SchemaSegment::new(""),
                ContextSegment::new(""),
                DynamicSegment::new(prompt),
            ),
            actual_input_tokens: u64::try_from(prompt.len().div_ceil(4)).unwrap_or(u64::MAX),
            // Sized for the largest single-stage artifact: a full
            // decomposition plan (~60KB ≈ 15K visible tokens) PLUS the
            // reasoning tokens that OpenAI bills against the same
            // completion cap — at reasoning_effort "high" the old 16_384
            // ceiling truncated plans mid-document (chain-3 retry,
            // evidence seq 668: TLA+ models cut at `"invariants`, three
            // design-verify parse failures). The budget clamp
            // (ADR-0006 mechanism 2) still bounds actual spend: the
            // gateway grants min(this, affordable_output_tokens).
            // 64_000, not 65_536: the Anthropic-path routes cap
            // max_tokens at exactly 64_000 and reject larger requests.
            max_output_tokens: 64_000,
            input_artifacts: self.input_artifacts.clone(),
        };
        // The runner's invoker trait is synchronous while the gateway is
        // async; this landed bridge parks the worker (block_in_place) before
        // re-entering the runtime so the multi-thread executor never
        // deadlocks. It exists only here, at the gateway boundary.
        //
        // Transport-class provider failures (connection refused, DNS, a
        // provider endpoint blip, timeouts) are retried with bounded
        // backoff before surfacing: a planning-stage invocation failure
        // abandons the whole decomposition dispatch (chain 8, evidence
        // seq 686 — one `error sending request` at the architect stage
        // terminated the run with zero spend). A failed attempt records
        // no spend, and each retry re-enters the gateway's own budget
        // admission, so the ADR-0006 clamp still bounds every attempt.
        // All other errors surface unchanged on first occurrence.
        let reply = tokio::task::block_in_place(|| {
            invoke_with_optional_backoff(
                self.allow_transport_retry,
                &TRANSPORT_RETRY_BACKOFF,
                || self.handle.block_on(self.gateway.invoke(request.clone())),
            )
        });
        match reply {
            Ok(response) => {
                let output = response.response().content.clone();
                self.accounting.output = Some(output.clone());
                let invocation = response.attribution().invocation.clone();
                self.stage_spend_usd += invocation.cost_usd.unwrap_or(0.0);
                self.accounting.model_invocations.push(invocation);
                Ok(GatewayReply { output })
            }
            Err(GatewayError::Budget(stop)) => Err(InvocationFailure::Budget(stop)),
            Err(error) => Err(InvocationFailure::Transport(error.to_string())),
        }
    }
}
impl AccountedGatewayInvoker for LandedGatewayInvoker {
    fn take_accounting(&mut self) -> GatewayAccounting {
        std::mem::take(&mut self.accounting)
    }
}
struct NoCallGateway;
impl GatewayInvoker for NoCallGateway {
    fn invoke(&mut self, _prompt: &str) -> Result<GatewayReply, InvocationFailure> {
        panic!("deterministic stage invoked gateway")
    }
}
impl AccountedGatewayInvoker for NoCallGateway {
    fn take_accounting(&mut self) -> GatewayAccounting {
        GatewayAccounting::default()
    }
}
fn execution_stage_id(template: uuid::Uuid, sequence: u32) -> uuid::Uuid {
    let mut bytes = *template.as_bytes();
    bytes[12..16].copy_from_slice(&sequence.to_be_bytes());
    uuid::Uuid::from_bytes(bytes)
}
fn telemetry_from_env() -> Result<Option<Telemetry>, String> {
    env::var("MAMBO_OTLP_ENDPOINT")
        .ok()
        .map(Telemetry::init_otlp)
        .transpose()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stage_contract(name: &str) -> StageContract {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace root")
            .join(format!("contracts/stages/{name}.v0.json"));
        serde_json::from_slice(&fs::read(path).expect("read stage contract"))
            .expect("parse stage contract")
    }

    #[test]
    fn route_class_is_the_contract_name_for_probabilistic_stages() {
        for name in [
            "product",
            "architect",
            "critique",
            "happy-gate",
            "revise",
            "tickets",
        ] {
            let contract = stage_contract(name);
            assert_eq!(route_class(&contract).expect("routed stage"), name);
        }
    }

    #[test]
    fn route_class_errors_for_contracts_without_a_model_route() {
        for name in ["intake-classify", "context-snapshot"] {
            let contract = stage_contract(name);
            assert_eq!(
                route_class(&contract),
                Err(format!("{name} has no planning gateway route"))
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
    async fn landed_deterministic_stage_executes_against_a_disposable_store() {
        use sqlx::postgres::PgConnectOptions;
        use std::str::FromStr as _;
        use workflow::{PlanningRequest, ResolvedPlanningInvocation};

        fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
            let url = env::var(environment).expect("explicit disposable test database URL");
            PgConnectOptions::from_str(&url).unwrap().database(database)
        }
        let suffix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let database = format!("mambo_landed_test_{}_{}", std::process::id(), suffix);
        let maintenance = sqlx::PgPool::connect_with(isolated_options(
            "MAMBO_TEST_ADMIN_DATABASE_URL",
            "postgres",
        ))
        .await
        .unwrap();
        sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
            .execute(&maintenance)
            .await
            .unwrap();
        let migrator = sqlx::PgPool::connect_with(isolated_options(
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
        migrator.close().await;
        let writer = sqlx::PgPool::connect_with(isolated_options(
            "MAMBO_TEST_WRITER_DATABASE_URL",
            &database,
        ))
        .await
        .unwrap();
        let store = ArtifactStore::new(writer.clone());

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let request_envelope: contracts::RequestEnvelope = serde_json::from_value(serde_json::json!({
            "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-000000000222",
            "created_at":"2026-11-17T12:00:00Z", "type":"plan", "requester":{"principal":"operator","kind":"human"},
            "purpose":"Landed stage fixture", "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],
            "outcome":"Planning package", "risk":{"tier":"T0","reversibility":"reversible"},
            "authority":{"max_credential_ttl_seconds":300}, "budgets":{"wall_time_seconds":3600,"cost_usd":20.0},
            "execution_profile":{"plane_requirements":["linux-container"]}, "rollout_profile":"plan-only"
        }))
        .unwrap();
        let request = StageExecutionRequest {
            invocation: ResolvedPlanningInvocation {
                request: PlanningRequest {
                    request: request_envelope,
                    target_refs: vec!["fixture/repo@0123456789abcdef".to_owned()],
                    checkout_ref: "fixture".to_owned(),
                    context_budget_bytes: 1_000_000,
                    operator_guidance: None,
                },
                pinned_checkout: root.join("fixture"),
                repository_root: root.clone(),
                contract_root: root.join("contracts/stages"),
            },
            name: contracts::StageName::IntakeClassify,
            sequence: 0,
            artifacts: std::collections::BTreeMap::new(),
            risk_tier: None,
            prior_model_spend_usd: 0.0,
        };
        // The stage call payload must stay pure serialized data: exactly the
        // request content and trusted paths, never a pool, store, or URL.
        let serialized = serde_json::to_value(&request).unwrap();
        let mut invocation_keys: Vec<&str> = serialized["invocation"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        invocation_keys.sort_unstable();
        assert_eq!(
            invocation_keys,
            [
                "contract_root",
                "pinned_checkout",
                "repository_root",
                "request"
            ]
        );
        let request: StageExecutionRequest = serde_json::from_value(serialized).unwrap();

        let response = execute_landed_stage(request, store.clone()).await;
        let StageExecutionResponse::Completed(result) = response else {
            panic!("deterministic landed stage must complete");
        };
        assert_eq!(result.record.verdict, contracts::StageVerdict::Pass);
        let risk_ref = result
            .artifacts
            .get("risk-tier.v0")
            .expect("risk tier recorded");
        let artifact = store
            .get(risk_ref)
            .await
            .expect("store read")
            .expect("risk tier persisted");
        assert_eq!(artifact.content, b"\"T2\"");

        drop(store);
        writer.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
            .execute(&maintenance)
            .await
            .unwrap();
        maintenance.close().await;
    }

    #[test]
    fn planning_transport_retry_is_skipped_when_disabled_for_openrouter() {
        let mut attempts = 0usize;
        let zero_backoffs = [Duration::ZERO, Duration::ZERO, Duration::ZERO];
        let err = invoke_with_optional_backoff(false, &zero_backoffs, || -> Result<(), _> {
            attempts += 1;
            Err(GatewayError::Provider(ProviderError::Timeout))
        })
        .expect_err("must fail without retry");
        assert!(matches!(
            err,
            GatewayError::Provider(ProviderError::Timeout)
        ));
        assert_eq!(attempts, 1);

        let mut retried_attempts = 0usize;
        let err = invoke_with_optional_backoff(true, &zero_backoffs, || -> Result<(), _> {
            retried_attempts += 1;
            Err(GatewayError::Provider(ProviderError::Transport(
                "reset".to_owned(),
            )))
        })
        .expect_err("must exhaust retry schedule");
        assert!(matches!(
            err,
            GatewayError::Provider(ProviderError::Transport(_))
        ));
        assert_eq!(retried_attempts, 4);
    }
}
