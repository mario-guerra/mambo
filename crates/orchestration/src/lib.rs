//! Durable workflow drivers for the planning/program/execution planes.
//!
//! ADR-0014 §S2: the production driver is the Postgres run-state machine
//! plus resume loop in [`engine`]. The retired Restate adapters stay
//! compiling behind the default `restate-endpoint` feature until the
//! cutover lane removes the Restate service from the stack; the stage
//! logic both drivers share is engine-idiom-free by ADR-0001 convention.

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
use contracts::{EvidenceEnvelope, StageContract};
#[cfg(feature = "restate-endpoint")]
use decomposition::{DecompositionMachine, validate_terminal_decomposition_envelope_for_mode};
use decomposition::{
    DecompositionRequest, DecompositionStageExecutionRequest, DecompositionStageExecutionResponse,
    decomposition_failed_stage, decomposition_fallback_failed_stage,
};
use evidence::telemetry::{RequestId, RequestReference, Telemetry};
#[cfg(feature = "restate-endpoint")]
use evidence::{
    EvidenceStore,
    telemetry::{StageId, StageReference},
};
use model_gateway::{
    ContextArtifactUsage, ContextSegment, DynamicSegment, Gateway, GatewayError, GatewayRequest,
    NoopSpanSink, OpenAiCompatibleClient, PostgresAttributionStore, PostgresDailySpendLedger,
    PromptAssembly, ProviderError, RoutingTable, SchemaSegment, StageBudget, StaticSegment,
};
use planning_transcripts::{PlanningTranscriptTee, TranscribingGateway};
#[cfg(feature = "restate-endpoint")]
use program::{ProgramMachine, validate_terminal_program_envelope};
use program::{
    ProgramRequest, ProgramStageExecutionRequest, ProgramStageExecutionResponse,
    program_failed_stage, program_fallback_failed_stage,
};
#[cfg(feature = "restate-endpoint")]
use restate_sdk::prelude::*;
use serde::{Deserialize, Serialize};
use stage_runner::{
    AccountedGatewayInvoker, GatewayAccounting, GatewayInvoker, GatewayReply, InvocationFailure,
    adapters::StageIdentityValues,
};
use std::{collections::BTreeMap, env, fs, str::FromStr, sync::Arc, time::Duration};
#[cfg(feature = "restate-endpoint")]
use workflow::{PlanningMachine, TrustedRuntimeConfig, validate_terminal_envelope};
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
pub struct DurablePlanResponse {
    pub envelope: EvidenceEnvelope,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurableProgramRequest {
    pub request: ProgramRequest,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurableProgramResponse {
    pub envelope: contracts::ProgramEvidenceEnvelope,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurableDecompositionRequest {
    pub request: DecompositionRequest,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct DurableDecompositionResponse {
    pub envelope: EvidenceEnvelope,
    pub evidence_seq: i64,
    pub evidence_hash: String,
}
#[cfg(feature = "restate-endpoint")]
#[derive(Debug, Clone, Deserialize, Serialize)]
struct EvidenceAppendRequest {
    envelope: Vec<u8>,
}
#[cfg(feature = "restate-endpoint")]
#[derive(Debug, Clone, Deserialize, Serialize)]
struct EvidenceAppendResponse {
    seq: i64,
    hash: String,
}

/// Runs a long-lived handler body on its own spawned task. The SDK polls
/// the handler future from the same task that drives the h2 connection, so
/// a body that blocks the thread (the sync model-call bridge, the pinned
/// design checker) starves PING acks and window updates until the control
/// plane kills the connection and retries already-paid work. Spawning
/// detaches the body from the connection driver: the handler's await
/// yields while the body makes progress on another worker.
#[cfg(feature = "restate-endpoint")]
async fn run_detached<T, F>(body: F) -> Result<T, TerminalError>
where
    F: std::future::Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    tokio::spawn(body)
        .await
        .map_err(|error| TerminalError::new(format!("detached stage body failed: {error}")))
}

/// Owns the process-wide artifact store handle (one pool, created in
/// [`serve`]); stage requests stay pure serialized data.
#[cfg(feature = "restate-endpoint")]
struct PlanningStageService {
    store: ArtifactStore,
}
#[cfg(feature = "restate-endpoint")]
#[service(name = "PlanningStageService")]
impl PlanningStageService {
    #[handler(name = "execute")]
    async fn execute(
        &self,
        ctx: Context<'_>,
        Json(request): Json<StageExecutionRequest>,
    ) -> HandlerResult<Json<StageExecutionResponse>> {
        let name = request.name.as_str().to_owned();
        let store = self.store.clone();
        ctx.run(move || async move {
            Ok(Json(
                run_detached(execute_landed_stage(request, store)).await?,
            ))
        })
        .name(format!("stage:{name}"))
        .await
        .map_err(Into::into)
    }
}

/// Program-stage twin of [`PlanningStageService`]: one handler invocation
/// per program stage, sharing the process-wide artifact store.
#[cfg(feature = "restate-endpoint")]
struct ProgramStageService {
    store: ArtifactStore,
}
#[cfg(feature = "restate-endpoint")]
#[service(name = "ProgramStageService")]
impl ProgramStageService {
    #[handler(name = "execute")]
    async fn execute(
        &self,
        ctx: Context<'_>,
        Json(request): Json<ProgramStageExecutionRequest>,
    ) -> HandlerResult<Json<ProgramStageExecutionResponse>> {
        let name = request.name.as_str().to_owned();
        let store = self.store.clone();
        ctx.run(move || async move {
            Ok(Json(
                run_detached(execute_landed_program_stage(request, store)).await?,
            ))
        })
        .name(format!("stage:{name}"))
        .await
        .map_err(Into::into)
    }

    /// Decomposition-run twin (SALSA-3-35): one handler invocation per
    /// decomposition stage, sharing the process-wide artifact store.
    #[handler(name = "execute_decomposition")]
    async fn execute_decomposition(
        &self,
        ctx: Context<'_>,
        Json(request): Json<DecompositionStageExecutionRequest>,
    ) -> HandlerResult<Json<DecompositionStageExecutionResponse>> {
        let name = request.name.as_str().to_owned();
        let store = self.store.clone();
        ctx.run(move || async move {
            let response = run_detached(execute_landed_decomposition_stage(request, store))
                .await?
                .map_err(TerminalError::new)?;
            Ok(Json(response))
        })
        .name(format!("stage:{name}"))
        .await
        .map_err(Into::into)
    }
}

#[cfg(feature = "restate-endpoint")]
struct EvidenceAppendService;
#[cfg(feature = "restate-endpoint")]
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
            if let Ok(path) = env::var("MAMBO_EVIDENCE_COMMIT_FAILPOINT") {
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

    /// Program chains legitimately accrue one run-terminal envelope per run
    /// (first run, then the bounded Gate P rework run), so the program
    /// append is idempotent against the chain's *latest* record rather
    /// than its first.
    #[handler(name = "append_program")]
    async fn append_program(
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
                .append_latest_idempotent(&request.envelope)
                .await
                .map_err(|error| TerminalError::new(error.to_string()));
            pool.close().await;
            let (seq, hash) = result?;
            Ok(Json(EvidenceAppendResponse { seq, hash }))
        })
        .name("terminal-program-evidence-append")
        .await
        .map_err(Into::into)
    }

    /// A plan-gate clarification resume (gap #74) appends its resumed
    /// terminal to a chain that by construction already holds the original
    /// escalated terminal and the answer disposition, so `append`'s
    /// first-record idempotency rule can never admit it. Like the program
    /// append, the resumed terminal is idempotent against the chain's
    /// *latest* record: a replay converges on the byte-identical envelope,
    /// preserving crash recovery.
    #[handler(name = "append_resume")]
    async fn append_resume(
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
                .append_latest_idempotent(&request.envelope)
                .await
                .map_err(|error| TerminalError::new(error.to_string()));
            pool.close().await;
            let (seq, hash) = result?;
            Ok(Json(EvidenceAppendResponse { seq, hash }))
        })
        .name("terminal-resume-evidence-append")
        .await
        .map_err(Into::into)
    }
}

/// The durable execution workflow (SALSA-2-11): one handler invocation per
/// execution request, keyed by the caller-minted UUIDv7 `request_id`. The
/// whole composition runs as one durable step because every effect behind
/// it is idempotent under the durable request identity: approval
/// consumption replays by consumer key, operation rows replay completed
/// stages (or escalate in-doubt ones), claims are immutable, and the
/// terminal envelope is a pure function of durable rows appended
/// idempotently — a retry converges on byte-identical evidence instead of
/// re-running verified work.
#[cfg(feature = "restate-endpoint")]
struct ExecutionWorkflow {
    telemetry: Arc<Option<Telemetry>>,
}
#[cfg(feature = "restate-endpoint")]
#[workflow(name = "ExecutionWorkflow")]
impl ExecutionWorkflow {
    #[handler(name = "execute")]
    async fn execute(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<execution::ExecutionRequest>,
    ) -> HandlerResult<Json<execution::wiring::ExecutionDispatchResponse>> {
        if ctx.key() != request.request_id.to_string() {
            return Err(
                TerminalError::new("workflow key must equal the execution request_id").into(),
            );
        }
        let telemetry = Arc::clone(&self.telemetry);
        ctx.run(move || async move {
            run_detached(async move {
                execution::wiring::drive_execution(&request, telemetry.as_ref().as_ref()).await
            })
            .await?
            .map(Json)
            .map_err(TerminalError::new)
            .map_err(Into::into)
        })
        .name("execution")
        .await
        .map_err(Into::into)
    }
}

/// The durable resume workflow: one invocation per HumanVerdict accept of
/// a resumable execution escalation, keyed by the request's UUIDv7 so at
/// most one resume exists per request. A plain accept re-dispatches the
/// test stage (SALSA-3-39); an accept carrying a review-loop grant resumes
/// the take at the fix stage under the extended review budget (gap #73).
/// An accept carrying a review-budget grant (gap #88) resumes the take at
/// the REVIEW stage over the same pinned artifacts, under review-stage
/// turn and wall-time caps extended by the fixed grant factor; because the
/// original instance already completed with the budget-dead terminal, it
/// keys its own instance from the request id plus the accepted disposition
/// digest ([`execution::resume::review_budget_resume_workflow_key`]).
/// One exception to the one-instance rule (gap #79): re-arming a recorded,
/// NEVER-EXERCISED grant keys a fresh instance deterministically derived
/// from the request id plus the new accepted disposition digest
/// ([`execution::resume::rearm_resume_workflow_key`]) — the original
/// instance already completed with the dead terminal, so a send under the
/// bare key would attach and never run.
/// The whole resume runs as one durable step for the same reason as the
/// execution workflow: every effect behind it (narration append, operation
/// rows, claims, terminal append) is idempotent under the durable request
/// identity, so a retry converges on byte-identical evidence.
#[cfg(feature = "restate-endpoint")]
struct ExecutionResumeWorkflow {
    telemetry: Arc<Option<Telemetry>>,
}
#[cfg(feature = "restate-endpoint")]
#[workflow(name = "ExecutionResumeWorkflow")]
impl ExecutionResumeWorkflow {
    #[handler(name = "resume")]
    async fn resume(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<execution::resume::ExecutionResumeRequest>,
    ) -> HandlerResult<Json<execution::wiring::ExecutionDispatchResponse>> {
        if ctx.key() != request.request_id.to_string()
            && ctx.key()
                != execution::resume::rearm_resume_workflow_key(
                    request.request_id,
                    &request.disposition_digest,
                )
            && ctx.key()
                != execution::resume::review_budget_resume_workflow_key(
                    request.request_id,
                    &request.disposition_digest,
                )
        {
            return Err(TerminalError::new(
                "workflow key must equal the execution request_id, its re-arm resume key, \
                 or its review-budget resume key",
            )
            .into());
        }
        let telemetry = Arc::clone(&self.telemetry);
        ctx.run(move || async move {
            run_detached(async move {
                if request.granted_review_budget {
                    execution::wiring::drive_review_budget_resume(
                        &request,
                        telemetry.as_ref().as_ref(),
                    )
                    .await
                } else if request.granted_review_loops.is_some() {
                    execution::wiring::drive_fix_resume(&request, telemetry.as_ref().as_ref()).await
                } else {
                    execution::wiring::drive_test_resume(&request, telemetry.as_ref().as_ref())
                        .await
                }
            })
            .await?
            .map(Json)
            .map_err(TerminalError::new)
            .map_err(Into::into)
        })
        .name("execution-resume")
        .await
        .map_err(Into::into)
    }
}

#[cfg(feature = "restate-endpoint")]
struct PlanWorkflow {
    runtime: Arc<TrustedRuntimeConfig>,
    telemetry: Arc<Option<Telemetry>>,
}
#[cfg(feature = "restate-endpoint")]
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
        // A revision take (hill climbing) resumes the planning machine at
        // the Revise phase against the rejected draft and its rulings; a
        // fresh take starts the machine from Product. Facts assembly is
        // one durable step, exactly like PlanResumeWorkflow's.
        let mut machine = if let Some(basis) = request.revision.clone() {
            let runtime = Arc::clone(&self.runtime);
            let planning_request = request.request.clone();
            let Json(facts) = ctx
                .run(move || async move {
                    plan_resume::plan_revision_facts_from_env(planning_request, &basis, &runtime)
                        .await
                        .map(Json)
                        .map_err(TerminalError::new)
                        .map_err(Into::into)
                })
                .name("plan-revision-facts")
                .await?;
            PlanningMachine::resume(facts.request, &self.runtime, facts.seed)
                .map_err(|error| TerminalError::new(error.to_string()))?
        } else {
            PlanningMachine::new(request.request, &self.runtime)
                .map_err(|error| TerminalError::new(error.to_string()))?
        };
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
        // MAMBO-5-03 (gap #75): a converged (pending) plan reaches
        // execution-dispatched with no client attached — the factory itself
        // applies the risk-tiers.v0 plan-approval decision here, through
        // the same shared machinery the CLI verbs use. T3 parks awaiting a
        // human; a concurrently attached CLI or a manual verb converges on
        // the same deterministic dispatch (advisory lock + deterministic
        // request id + consumer-key CAS make duplicates no-ops).
        if envelope.outcome.status == contracts::OutcomeStatus::Pending {
            let repository_root = self.runtime.repository_root.clone();
            let planning_id = envelope.request_id.to_string();
            let Json(dispatch) = ctx
                .run(move || async move {
                    autonomy::drive_pending_terminal(&repository_root, &planning_id)
                        .await
                        .map(Json)
                        .map_err(TerminalError::new)
                        .map_err(Into::into)
                })
                .name("plan-autonomy")
                .await?;
            if let Some(request) = dispatch {
                // One-way durable submission: the ExecutionWorkflow is
                // keyed by the deterministic request id, so resubmission
                // attaches to the running workflow instead of double-
                // dispatching.
                let key = request.request_id.to_string();
                ctx.workflow_client::<ExecutionWorkflowClient>(key)
                    .execute(Json(request))
                    .send();
            }
        }
        Ok(Json(DurablePlanResponse {
            envelope,
            evidence_seq: appended.seq,
            evidence_hash: appended.hash,
        }))
    }
}

/// The durable plan-resume workflow (gap #74): one invocation per
/// HumanVerdict accept that answers a batched clarification escalation,
/// keyed by the planning request's UUIDv7 so at most one resume exists per
/// request. Facts assembly (chain walk, CAS recovery, answered-findings
/// persistence, fresh pin) runs as one durable step; the resumed machine
/// then drives the standard stage service from the revise phase and
/// appends the terminal through the same evidence service as a first run.
#[cfg(feature = "restate-endpoint")]
struct PlanResumeWorkflow {
    runtime: Arc<TrustedRuntimeConfig>,
    telemetry: Arc<Option<Telemetry>>,
}
#[cfg(feature = "restate-endpoint")]
#[workflow(name = "PlanResumeWorkflow")]
impl PlanResumeWorkflow {
    #[handler(name = "resume")]
    async fn resume(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<plan_resume::PlanResumeRequest>,
    ) -> HandlerResult<Json<DurablePlanResponse>> {
        if ctx.key() != request.request_id.to_string() {
            return Err(
                TerminalError::new("workflow key must equal the planning request_id").into(),
            );
        }
        let request_id = RequestId::from_bytes(*request.request_id.as_bytes())
            .ok_or_else(|| TerminalError::new("request id is not UUIDv7"))?;
        let request_ref = RequestReference::new(request_id, None);
        let telemetry = self.telemetry.as_ref().as_ref();
        let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
        let runtime = Arc::clone(&self.runtime);
        let Json(facts) = ctx
            .run(move || async move {
                plan_resume::plan_resume_facts_from_env(&request, &runtime)
                    .await
                    .map(Json)
                    .map_err(TerminalError::new)
                    .map_err(Into::into)
            })
            .name("plan-resume-facts")
            .await?;
        let mut machine = PlanningMachine::resume(facts.request, &self.runtime, facts.seed)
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
        // Gap #74: the resume chain by construction already holds the
        // original escalated terminal (and the answer disposition), so the
        // first-record idempotency of `append` can never admit the resumed
        // terminal — it must go through latest-record semantics.
        let Json(appended) = ctx
            .service_client::<EvidenceAppendServiceClient>()
            .append_resume(Json(EvidenceAppendRequest { envelope: bytes }))
            .call()
            .await?;
        // MAMBO-5-03 (gap #75): a resumed plan that converges is a pending
        // terminal like any other — the factory applies the plan-approval
        // decision through the same shared machinery as a first run.
        if envelope.outcome.status == contracts::OutcomeStatus::Pending {
            let repository_root = self.runtime.repository_root.clone();
            let planning_id = envelope.request_id.to_string();
            let Json(dispatch) = ctx
                .run(move || async move {
                    autonomy::drive_pending_terminal(&repository_root, &planning_id)
                        .await
                        .map(Json)
                        .map_err(TerminalError::new)
                        .map_err(Into::into)
                })
                .name("plan-autonomy")
                .await?;
            if let Some(request) = dispatch {
                let key = request.request_id.to_string();
                ctx.workflow_client::<ExecutionWorkflowClient>(key)
                    .execute(Json(request))
                    .send();
            }
        }
        Ok(Json(DurablePlanResponse {
            envelope,
            evidence_seq: appended.seq,
            evidence_hash: appended.hash,
        }))
    }
}

/// The durable program workflow (SALSA-3-34): keyed by the program
/// `request_id`, optionally suffixed for the single bounded rework run Gate
/// P dispatches after a rejection (`{id}--prd-retry-1`), so both runs stay
/// durable under distinct workflow identities while sharing one evidence
/// chain.
#[cfg(feature = "restate-endpoint")]
struct ProgramWorkflow {
    runtime: Arc<TrustedRuntimeConfig>,
    telemetry: Arc<Option<Telemetry>>,
}
#[cfg(feature = "restate-endpoint")]
#[workflow(name = "ProgramWorkflow")]
impl ProgramWorkflow {
    #[handler(name = "run")]
    async fn run(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<DurableProgramRequest>,
    ) -> HandlerResult<Json<DurableProgramResponse>> {
        let request_id = RequestId::from_bytes(*request.request.request.id.as_bytes())
            .ok_or_else(|| TerminalError::new("request id is not UUIDv7"))?;
        if !ctx
            .key()
            .starts_with(&request.request.request.id.to_string())
        {
            return Err(
                TerminalError::new("workflow key must begin with the program request_id").into(),
            );
        }
        let request_ref = RequestReference::new(request_id, None);
        let telemetry = self.telemetry.as_ref().as_ref();
        let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
        let mut machine = ProgramMachine::new(request.request, &self.runtime)
            .map_err(|error| TerminalError::new(error.to_string()))?;
        while let Some(stage_request) = machine.stage_request() {
            let Json(response) = ctx
                .service_client::<ProgramStageServiceClient>()
                .execute(Json(stage_request))
                .call()
                .await?;
            let record = match &response {
                ProgramStageExecutionResponse::Completed(result) => &result.record,
                ProgramStageExecutionResponse::Failed(failure) => &failure.record,
            };
            if let (Some(telemetry), Some(parent), Some(stage_id)) = (
                telemetry.as_ref(),
                workflow_span.as_ref(),
                StageId::from_bytes(*record.stage_id.as_bytes()),
            ) {
                let _stage_span = telemetry.stage_span(
                    parent,
                    &request_ref,
                    &StageReference::new(stage_id, program::planning_alias(record.name)),
                );
            }
            machine
                .apply_response(response)
                .map_err(|error| TerminalError::new(error.to_string()))?;
        }
        let envelope = machine
            .finish()
            .map_err(|error| TerminalError::new(error.to_string()))?;
        let bytes = validate_terminal_program_envelope(&envelope)
            .map_err(|error| TerminalError::new(error.to_string()))?;
        let Json(appended) = ctx
            .service_client::<EvidenceAppendServiceClient>()
            .append_program(Json(EvidenceAppendRequest { envelope: bytes }))
            .call()
            .await?;
        Ok(Json(DurableProgramResponse {
            envelope,
            evidence_seq: appended.seq,
            evidence_hash: appended.hash,
        }))
    }
}

/// The durable decomposition workflow (SALSA-3-35): keyed by the program
/// `request_id` suffixed for the single post-ratification run Gate P
/// dispatches (`{id}--decomposition-1`), appending its terminal envelope
/// to the same program evidence chain through the latest-idempotent
/// program append.
#[cfg(feature = "restate-endpoint")]
struct ProgramDecompositionWorkflow {
    runtime: Arc<TrustedRuntimeConfig>,
    telemetry: Arc<Option<Telemetry>>,
}
#[cfg(feature = "restate-endpoint")]
#[workflow(name = "ProgramDecompositionWorkflow")]
impl ProgramDecompositionWorkflow {
    #[handler(name = "run")]
    async fn run(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<DurableDecompositionRequest>,
    ) -> HandlerResult<Json<DurableDecompositionResponse>> {
        let request_id = RequestId::from_bytes(*request.request.request.id.as_bytes())
            .ok_or_else(|| TerminalError::new("request id is not UUIDv7"))?;
        if !ctx
            .key()
            .starts_with(&request.request.request.id.to_string())
        {
            return Err(
                TerminalError::new("workflow key must begin with the program request_id").into(),
            );
        }
        let request_ref = RequestReference::new(request_id, None);
        let telemetry = self.telemetry.as_ref().as_ref();
        let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
        let mode = request.request.mode;
        let mut machine = DecompositionMachine::new(request.request, &self.runtime)
            .map_err(|error| TerminalError::new(error.to_string()))?;
        while let Some(stage_request) = machine.stage_request() {
            let Json(response) = ctx
                .service_client::<ProgramStageServiceClient>()
                .execute_decomposition(Json(stage_request))
                .call()
                .await?;
            let record = match &response {
                DecompositionStageExecutionResponse::Completed(result) => &result.record,
                DecompositionStageExecutionResponse::Failed(failure) => &failure.record,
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
        let bytes = validate_terminal_decomposition_envelope_for_mode(&envelope, mode)
            .map_err(|error| TerminalError::new(error.to_string()))?;
        let Json(appended) = ctx
            .service_client::<EvidenceAppendServiceClient>()
            .append_program(Json(EvidenceAppendRequest { envelope: bytes }))
            .call()
            .await?;
        Ok(Json(DurableDecompositionResponse {
            envelope,
            evidence_seq: appended.seq,
            evidence_hash: appended.hash,
        }))
    }
}

/// The request that starts one program's dependency-aware dispatch.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProgramDispatchWorkflowRequest {
    pub program_id: uuid::Uuid,
}

/// The terminal summary of one dispatch run.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ProgramDispatchWorkflowResponse {
    pub state: program_dispatch::driver::DispatchState,
    pub steps: u32,
    pub detail: String,
}

/// The durable program-dispatch workflow (SALSA-3-37): one invocation per
/// program, keyed by the program id, that walks the ratified DAG to
/// completion.
///
/// Every iteration is a fresh derivation from durable evidence — the
/// workflow keeps no queue of its own — so a crash and restart resumes at
/// the same place the records put it rather than replaying a plan. The
/// loop is bounded: the dispatch is a long-lived driver, not an immortal
/// one, and an exhausted poll budget returns for an operator to re-run
/// rather than growing the journal without limit.
#[cfg(feature = "restate-endpoint")]
struct ProgramDispatchWorkflow {
    runtime: Arc<TrustedRuntimeConfig>,
}

/// Interval between derivations while a member is in flight.
#[cfg(feature = "restate-endpoint")]
const DISPATCH_POLL_INTERVAL: Duration = Duration::from_secs(30);
/// Bounded poll budget (~16h at the interval above).
#[cfg(feature = "restate-endpoint")]
const DISPATCH_POLL_BUDGET: u32 = 2_000;

#[cfg(feature = "restate-endpoint")]
#[workflow(name = "ProgramDispatchWorkflow")]
impl ProgramDispatchWorkflow {
    #[handler(name = "run")]
    async fn run(
        &self,
        ctx: WorkflowContext<'_>,
        Json(request): Json<ProgramDispatchWorkflowRequest>,
    ) -> HandlerResult<Json<ProgramDispatchWorkflowResponse>> {
        if ctx.key() != request.program_id.to_string() {
            return Err(
                TerminalError::new("workflow key must equal the program request_id").into(),
            );
        }
        let artifact_database_url = self.runtime.artifact_database_url.clone();
        let program_id = request.program_id;
        let mut steps = 0u32;
        loop {
            let artifact_url = artifact_database_url.clone();
            let repository_root = self.runtime.repository_root.clone();
            let local_publish_repository = self.runtime.local_publish_repository.clone();
            let Json(step) = ctx
                .run(move || {
                    let artifact_url = artifact_url.clone();
                    let repository_root = repository_root.clone();
                    let local_publish_repository = local_publish_repository.clone();
                    async move {
                        let writer_url =
                            std::env::var("FACTORY_WRITER_DATABASE_URL").map_err(|_| {
                                TerminalError::new("FACTORY_WRITER_DATABASE_URL is not set")
                            })?;
                        program_dispatch::driver::dispatch_once(
                            &writer_url,
                            &artifact_url,
                            program_id,
                            Some(&repository_root),
                            local_publish_repository.as_deref(),
                        )
                        .await
                        .map(Json)
                        .map_err(TerminalError::new)
                        .map_err(Into::into)
                    }
                })
                .name("program-dispatch-step")
                .await?;
            steps += 1;

            // One-way durable submission under the member's derived
            // planning id: a repeat attaches to the running plan workflow
            // instead of double-planning the ticket.
            if let Some(submission) = step.submission {
                let key = submission.request.request.id.to_string();
                ctx.workflow_client::<PlanWorkflowClient>(key)
                    .plan(Json(submission))
                    .send();
            }
            // Intra-member progression: the await step prepared the
            // in-flight member's next ticket (its predecessors are
            // accepted and merged, and policy permitted the approval).
            // The ExecutionWorkflow is keyed by the deterministic request
            // id, so a replayed or repeated submission attaches to the
            // running execution instead of double-dispatching — the same
            // one-way shape the plan-convergence hook uses.
            if let Some(request) = step.execution_submission {
                let key = request.request_id.to_string();
                ctx.workflow_client::<ExecutionWorkflowClient>(key)
                    .execute(Json(request))
                    .send();
            }
            if step.state.is_terminal() {
                return Ok(Json(ProgramDispatchWorkflowResponse {
                    state: step.state,
                    steps,
                    detail: step.detail,
                }));
            }
            if steps >= DISPATCH_POLL_BUDGET {
                return Ok(Json(ProgramDispatchWorkflowResponse {
                    state: step.state,
                    steps,
                    detail: format!(
                        "program {program_id} exhausted its {DISPATCH_POLL_BUDGET}-step poll \
                         budget while {}; re-run `mambo program dispatch {program_id}` to \
                         continue",
                        step.state.as_str()
                    ),
                }));
            }
            ctx.sleep(DISPATCH_POLL_INTERVAL).await?;
        }
    }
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
async fn landed_invoker_with_contract(
    invocation: &workflow::ResolvedPlanningInvocation,
    contract: &StageContract,
    route_class: String,
    sequence: u32,
    prior_model_spend_usd: f64,
    artifacts: &BTreeMap<String, String>,
) -> Result<TranscribingGateway<LandedGatewayInvoker>, String> {
    let routing_path = env::var("MAMBO_ROUTING_TABLE_PATH").map_or_else(
        |_| invocation.repository_root.join("config/routing.v2.toml"),
        Into::into,
    );
    let routing =
        RoutingTable::from_str(&fs::read_to_string(routing_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let provider =
        OpenAiCompatibleClient::from_env(Duration::from_secs(contract.budgets.wall_time_seconds))
            .map_err(|e| e.to_string())?;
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
    let gateway = Gateway::new(
        routing,
        provider,
        Arc::new(PostgresAttributionStore::new(client)),
        Arc::new(NoopSpanSink),
        Arc::new(PostgresDailySpendLedger::new(ledger_client)),
    );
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
        // re-entering the runtime so the multi-thread Restate executor never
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
            let mut backoff = TRANSPORT_RETRY_BACKOFF.iter();
            loop {
                let outcome = self.handle.block_on(self.gateway.invoke(request.clone()));
                match outcome {
                    Err(GatewayError::Provider(
                        error @ (ProviderError::Transport(_) | ProviderError::Timeout),
                    )) => {
                        if let Some(delay) = backoff.next() {
                            std::thread::sleep(*delay);
                        } else {
                            break Err(GatewayError::Provider(error));
                        }
                    }
                    other => break other,
                }
            }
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

/// Stage handlers block for the full stage wall budget (up to 1h), far
/// beyond Restate's default 1m inactivity / 10m abort timeouts, which would
/// sever the invocation mid-stage, strand the dispatched agent, and leave
/// the operation in-doubt. Declared on every binding so the timeouts are
/// part of the deployment manifest itself and survive re-registration —
/// admin-API patches proved mutable state that a revision bump silently
/// reset to defaults (the MAMBO-10-02 fix-stage in-doubt escalation,
/// 2026-12-03).
#[cfg(feature = "restate-endpoint")]
const SERVICE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(75 * 60);

#[cfg(feature = "restate-endpoint")]
fn long_running(
    definition: impl restate_sdk::service::IntoServiceDefinition,
) -> restate_sdk::service::ServiceDefinition {
    definition.into_service_definition().options(
        restate_sdk::endpoint::ServiceOptions::new()
            .inactivity_timeout(SERVICE_TIMEOUT)
            .abort_timeout(SERVICE_TIMEOUT),
    )
}

#[cfg(feature = "restate-endpoint")]
pub async fn serve(address: std::net::SocketAddr, runtime: TrustedRuntimeConfig) {
    let telemetry = Arc::new(
        telemetry_from_env()
            .unwrap_or_else(|error| panic!("telemetry initialization failed: {error}")),
    );
    // One artifact pool per process; the cloneable store is shared by every
    // stage execution. The URL itself is never logged.
    let pool = sqlx::PgPool::connect(&runtime.artifact_database_url)
        .await
        .unwrap_or_else(|error| panic!("artifact database connect failed: {error}"));
    let store = ArtifactStore::new(pool);
    HttpServer::new(
        Endpoint::builder()
            .bind(long_running(PlanWorkflow {
                runtime: Arc::new(runtime.clone()),
                telemetry: Arc::clone(&telemetry),
            }))
            .bind(long_running(PlanResumeWorkflow {
                runtime: Arc::new(runtime.clone()),
                telemetry: Arc::clone(&telemetry),
            }))
            .bind(long_running(ProgramWorkflow {
                runtime: Arc::new(runtime.clone()),
                telemetry: Arc::clone(&telemetry),
            }))
            .bind(long_running(ProgramDecompositionWorkflow {
                runtime: Arc::new(runtime.clone()),
                telemetry: Arc::clone(&telemetry),
            }))
            // SALSA-3-37: the dependency-aware program dispatch driver.
            .bind(long_running(ProgramDispatchWorkflow {
                runtime: Arc::new(runtime),
            }))
            .bind(long_running(PlanningStageService {
                store: store.clone(),
            }))
            .bind(long_running(ProgramStageService { store }))
            .bind(EvidenceAppendService)
            .bind(long_running(ExecutionWorkflow {
                telemetry: Arc::clone(&telemetry),
            }))
            .bind(long_running(ExecutionResumeWorkflow { telemetry }))
            // MAMBO-5-05 (gap #76): the read-only build-identity handler.
            // Registered with the same deployment as every workflow above,
            // so the serving build is interrogable, never inferred.
            .bind(build_identity::EndpointIdentity)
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
}
