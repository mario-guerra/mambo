//! Restate adapters for the durable planning workflow.

pub mod workflow;

use contracts::{EvidenceEnvelope, StageContract};
use evidence::{
    EvidenceStore,
    telemetry::{RequestId, RequestReference, StageId, StageReference, Telemetry},
};
use model_gateway::{
    ContextArtifactUsage, ContextSegment, DynamicSegment, Gateway, GatewayError, GatewayRequest,
    NoopSpanSink, OpenAiCompatibleClient, PostgresAttributionStore, PromptAssembly, RoutingTable,
    SchemaSegment, StageBudget, StaticSegment,
};
use restate_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use stage_runner::{
    AccountedGatewayInvoker, GatewayAccounting, GatewayInvoker, GatewayReply, InvocationFailure,
};
use std::{env, fs, str::FromStr, sync::Arc, time::Duration};
use workflow::{
    PlanningMachine, PlanningRequest, StageExecutionRequest, StageExecutionResponse,
    TrustedRuntimeConfig, failed_stage, fallback_failed_stage, validate_terminal_envelope,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurablePlanRequest {
    pub request: PlanningRequest,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurablePlanResponse {
    pub envelope: EvidenceEnvelope,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
struct EvidenceAppendRequest {
    envelope: Vec<u8>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
struct EvidenceAppendResponse {
    seq: i64,
    hash: String,
}

struct PlanningStageService;
#[service(name = "PlanningStageService")]
impl PlanningStageService {
    #[handler(name = "execute")]
    async fn execute(
        &self,
        ctx: Context<'_>,
        Json(request): Json<StageExecutionRequest>,
    ) -> HandlerResult<Json<StageExecutionResponse>> {
        let name = request.name.as_str().to_owned();
        ctx.run(move || async move { Ok(Json(execute_landed_stage(request).await)) })
            .name(format!("stage:{name}"))
            .await
            .map_err(Into::into)
    }
}

struct EvidenceAppendService;
#[service(name = "EvidenceAppendService")]
impl EvidenceAppendService {
    #[handler(name = "append")]
    async fn append(
        &self,
        ctx: Context<'_>,
        Json(request): Json<EvidenceAppendRequest>,
    ) -> HandlerResult<Json<EvidenceAppendResponse>> {
        ctx.run(move || async move {
            let url = env::var("FACTORY_WRITER_DATABASE_URL")
                .map_err(|_| TerminalError::new("FACTORY_WRITER_DATABASE_URL is not set"))?;
            let pool = sqlx::PgPool::connect(&url).await.map_err(|error| {
                TerminalError::new(format!("evidence database connect failed: {error}"))
            })?;
            let result = EvidenceStore::new(pool.clone())
                .append_idempotent(&request.envelope)
                .await
                .map_err(|error| TerminalError::new(error.to_string()));
            pool.close().await;
            let (seq, hash) = result?;
            if let Ok(path) = env::var("SALSA_EVIDENCE_COMMIT_FAILPOINT") {
                fs::write(path, b"committed")
                    .map_err(|error| TerminalError::new(error.to_string()))?;
                tokio::time::sleep(Duration::from_secs(8)).await;
            }
            Ok(Json(EvidenceAppendResponse { seq, hash }))
        })
        .name("terminal-evidence-append")
        .await
        .map_err(Into::into)
    }
}

struct PlanWorkflow {
    runtime: Arc<TrustedRuntimeConfig>,
    telemetry: Arc<Option<Telemetry>>,
}
#[workflow(name = "PlanWorkflow")]
impl PlanWorkflow {
    #[handler(name = "plan")]
    async fn plan(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<DurablePlanRequest>,
    ) -> HandlerResult<Json<DurablePlanResponse>> {
        let request_id = RequestId::from_bytes(*request.request.request.id.as_bytes())
            .ok_or_else(|| TerminalError::new("request id is not UUIDv7"))?;
        let request_ref = RequestReference::new(request_id, None);
        let telemetry = self.telemetry.as_ref().as_ref();
        let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
        let mut machine = PlanningMachine::new(request.request, &self.runtime)
            .map_err(|error| TerminalError::new(error.to_string()))?;
        while let Some(stage_request) = machine.stage_request() {
            let Json(response) = ctx
                .service_client::<PlanningStageServiceClient>()
                .execute(Json(stage_request))
                .call()
                .await?;
            let record = match &response {
                StageExecutionResponse::Completed(result) => &result.record,
                StageExecutionResponse::Failed(failure) => &failure.record,
            };
            if let (Some(telemetry), Some(parent), Some(stage_id)) = (
                telemetry.as_ref(),
                workflow_span.as_ref(),
                StageId::from_bytes(*record.stage_id.as_bytes()),
            ) {
                let _stage_span = telemetry.stage_span(
                    parent,
                    &request_ref,
                    &StageReference::new(stage_id, record.name),
                );
            }
            machine
                .apply_response(response)
                .map_err(|error| TerminalError::new(error.to_string()))?;
        }
        let envelope = machine
            .finish()
            .map_err(|error| TerminalError::new(error.to_string()))?;
        let bytes = validate_terminal_envelope(&envelope)
            .map_err(|error| TerminalError::new(error.to_string()))?;
        let Json(appended) = ctx
            .service_client::<EvidenceAppendServiceClient>()
            .append(Json(EvidenceAppendRequest { envelope: bytes }))
            .call()
            .await?;
        Ok(Json(DurablePlanResponse {
            envelope,
            evidence_seq: appended.seq,
            evidence_hash: appended.hash,
        }))
    }
}

async fn execute_landed_stage(request: StageExecutionRequest) -> StageExecutionResponse {
    let result = if is_deterministic(&request) {
        let mut gateway = NoCallGateway;
        execute_with_gateway(request.clone(), &mut gateway)
            .map_err(|error| (error.to_string(), gateway.take_accounting()))
    } else {
        match landed_gateway_invoker(&request).await {
            Ok(mut gateway) => execute_with_gateway(request.clone(), &mut gateway)
                .map_err(|error| (error.to_string(), gateway.take_accounting())),
            Err(error) => Err((error, GatewayAccounting::default())),
        }
    };
    match result {
        Ok(result) => {
            let _ = audit_stage(&result.record);
            StageExecutionResponse::Completed(result)
        }
        Err((detail, accounting)) => {
            let failure = failed_stage(&request, detail.clone(), accounting)
                .unwrap_or_else(|_| fallback_failed_stage(&request, detail));
            let _ = audit_stage(&failure.record);
            StageExecutionResponse::Failed(failure)
        }
    }
}
fn execute_with_gateway<G: AccountedGatewayInvoker>(
    request: StageExecutionRequest,
    gateway: &mut G,
) -> Result<workflow::StageExecutionResult, workflow::PlanningError> {
    let request_id = RequestId::from_bytes(*request.invocation.request.request.id.as_bytes())
        .ok_or_else(|| {
            workflow::PlanningError::Validation("request id is not UUIDv7".to_owned())
        })?;
    let request_ref = RequestReference::new(request_id, request.risk_tier);
    tokio::task::block_in_place(|| {
        workflow::execute_stage(request, gateway, None, None, &request_ref)
    })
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
    if let Ok(path) = env::var("SALSA_PLANNING_EFFECT_LOG") {
        use std::io::Write as _;
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        writeln!(file, "{}", record.name.as_str()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn landed_gateway_invoker(
    request: &StageExecutionRequest,
) -> Result<LandedGatewayInvoker, String> {
    let contract_path = request
        .invocation
        .contract_root
        .join(format!("{}.v0.json", request.name.as_str()));
    let contract: StageContract =
        serde_json::from_slice(&fs::read(&contract_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let routing_path = env::var("SALSA_ROUTING_TABLE_PATH").map_or_else(
        |_| {
            request
                .invocation
                .repository_root
                .join("config/routing.v2.toml")
        },
        Into::into,
    );
    let routing =
        RoutingTable::from_str(&fs::read_to_string(routing_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let provider =
        OpenAiCompatibleClient::from_env(Duration::from_secs(contract.budgets.wall_time_seconds))
            .map_err(|e| e.to_string())?;
    let database_url = env::var("SALSA_ATTRIBUTION_DATABASE_URL")
        .map_err(|_| "SALSA_ATTRIBUTION_DATABASE_URL is not set".to_owned())?;
    let (client, connection) = tokio_postgres::connect(&database_url, tokio_postgres::NoTls)
        .await
        .map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let gateway = Gateway::new(
        routing,
        provider,
        Arc::new(PostgresAttributionStore::new(client)),
        Arc::new(NoopSpanSink),
    );
    let ceiling = request.invocation.request.request.budgets.cost_usd;
    Ok(LandedGatewayInvoker {
        gateway,
        handle: tokio::runtime::Handle::current(),
        request_id: request.invocation.request.request.id.to_string(),
        stage_id: execution_stage_id(contract.stage_id, request.sequence).to_string(),
        route_class: route_class(&contract)?,
        budget: StageBudget {
            cost_usd: contract.budgets.cost_usd.unwrap_or(ceiling),
            wall_time_seconds: contract.budgets.wall_time_seconds,
            max_agent_turns: contract.budgets.max_agent_turns.unwrap_or(1),
        },
        remaining_request_usd: (ceiling - request.prior_model_spend_usd).max(0.0),
        input_artifacts: request
            .artifacts
            .values()
            .cloned()
            .map(|artifact_id| ContextArtifactUsage {
                artifact_id,
                input_tokens: 0,
            })
            .collect(),
        stage_spend_usd: 0.0,
        accounting: GatewayAccounting::default(),
    })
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
struct LandedGatewayInvoker {
    gateway: Gateway,
    handle: tokio::runtime::Handle,
    request_id: String,
    stage_id: String,
    route_class: String,
    budget: StageBudget,
    remaining_request_usd: f64,
    input_artifacts: Vec<ContextArtifactUsage>,
    stage_spend_usd: f64,
    accounting: GatewayAccounting,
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
            max_output_tokens: 16_384,
            input_artifacts: self.input_artifacts.clone(),
        };
        match self.handle.block_on(self.gateway.invoke(request)) {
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
    env::var("SALSA_OTLP_ENDPOINT")
        .ok()
        .map(Telemetry::init_otlp)
        .transpose()
        .map_err(|e| e.to_string())
}

pub async fn serve(address: std::net::SocketAddr, runtime: TrustedRuntimeConfig) {
    let telemetry = Arc::new(
        telemetry_from_env()
            .unwrap_or_else(|error| panic!("telemetry initialization failed: {error}")),
    );
    HttpServer::new(
        Endpoint::builder()
            .bind(PlanWorkflow {
                runtime: Arc::new(runtime),
                telemetry,
            })
            .bind(PlanningStageService)
            .bind(EvidenceAppendService)
            .build(),
    )
    .listen_and_serve(address)
    .await;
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
        for name in ["architect", "critique", "happy-gate", "revise", "tickets"] {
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
}
