//! Authenticated HTTP intake for versioned MAMBO request envelopes.

use std::{
    collections::HashMap,
    env, fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path as AxumPath, Request, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use contracts::{
    ExecutionPlane, PROGRAM_REQUEST_SCHEMA_VERSION, PolicyDecisionValue, ProgramRequestEnvelope,
    REQUEST_SCHEMA_VERSION, RequestEnvelope, RequestTarget, RequestType, RiskTier, ticket_lint,
};
use jsonschema::Validator;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use utoipa::{OpenApi, ToSchema};

mod store;

pub use store::{IntakeRecord, IntakeStore, MemoryStore, RunEnqueue, StoreError};

const REQUEST_SCHEMA: &str =
    include_str!("../../../contracts/schemas/request-envelope.v0.schema.json");
const PROGRAM_REQUEST_SCHEMA: &str =
    include_str!("../../../contracts/schemas/program-request.v0.schema.json");

/// Harness-derived default for the pinned checkout reference (N1).
pub const DEFAULT_CHECKOUT_REF: &str = "mambo";
/// Harness-derived default for the planning context map budget (N1).
pub const DEFAULT_CONTEXT_BUDGET_BYTES: usize = 524_288;

/// How an admitted request's plan workflow is initiated (SALSA-2-12 N1).
#[derive(Clone)]
pub enum WorkflowInitiator {
    /// Test-only: admits without dispatching anywhere and reports a fixed
    /// invocation id. Production configuration never constructs this.
    Stub,
    /// Direct run-state enqueue (ADR-0014 §S2): admission writes the run
    /// row in the same transaction as the admission record, and the
    /// engine's resume loop drives it. The production initiator.
    Engine(EngineInitiator),
    /// Durable async send to the retired Restate ingress; admission fails
    /// closed when the send is not accepted. Kept compiling until the
    /// cutover lane removes the Restate service.
    Restate(RestateInitiator),
}

/// Configuration for the direct run-state enqueue (ADR-0014 §S2).
#[derive(Clone)]
pub struct EngineInitiator {
    pub checkout_ref: String,
    pub context_budget_bytes: usize,
}

/// Configuration for the durable async send to the Restate ingress.
#[derive(Clone)]
pub struct RestateInitiator {
    pub ingress_url: String,
    pub checkout_ref: String,
    pub context_budget_bytes: usize,
}

#[derive(Clone)]
pub struct IntakeState(Arc<IntakeInner>);

struct IntakeInner {
    operator_token: String,
    validator: Validator,
    program_validator: Validator,
    locked_globs: Vec<String>,
    local_repositories: HashMap<String, PathBuf>,
    initiator: WorkflowInitiator,
    http: reqwest::Client,
    /// Durable admission records (SALSA-3-12, E3-01): the sole authority
    /// for request → invocation → ticket correlation. Restarting intake
    /// loses nothing.
    store: IntakeStore,
}

#[derive(Clone, Copy, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum WorkflowStatus {
    Pending,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub tier: RiskTier,
    pub rule: String,
}

#[derive(Debug)]
pub enum IntakeError {
    EmptyOperatorToken,
    Schema(String),
    LockedFiles(String),
    Environment(String),
}

impl std::fmt::Display for IntakeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyOperatorToken => formatter.write_str("operator token must not be empty"),
            Self::Schema(error) => write!(formatter, "request schema could not be loaded: {error}"),
            Self::LockedFiles(error) => write!(formatter, "could not load .lockedfiles: {error}"),
            Self::Environment(error) => formatter.write_str(error),
        }
    }
}

impl std::error::Error for IntakeError {}

#[derive(Debug)]
enum ApiError {
    InvalidSchema(Vec<String>),
    InvalidEnvelope(String),
    UnresolvableTarget(String),
    /// The declared ticket path cannot be read at the pinned commit
    /// (missing path, non-blob object, or invalid UTF-8): client-
    /// addressable, refused before admission (SALSA-3-11).
    TicketUnreadable(String),
    /// The declared plan ticket failed the normative template lint
    /// (SALSA-3-11): refused fail-closed before any record, dispatch,
    /// spend, or model invocation, carrying every violation.
    TicketLint {
        path: String,
        violations: Vec<ticket_lint::Violation>,
    },
    /// The Restate send was not accepted: the request is NOT admitted (N1,
    /// fail-closed) and the body names the initiation failure.
    Initiation(String),
    /// A request id was re-submitted with a materially different payload:
    /// the admitted record is immutable, so the conflicting envelope is
    /// refused (SALSA-3-12).
    DuplicateConflict(String),
    Internal(String),
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        match self {
            Self::InvalidSchema(errors) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "errors": errors })),
            )
                .into_response(),
            Self::InvalidEnvelope(error) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": error })),
            )
                .into_response(),
            Self::UnresolvableTarget(error) | Self::TicketUnreadable(error) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": error })),
            )
                .into_response(),
            Self::TicketLint { path, violations } => {
                let violations: Vec<Value> = violations
                    .iter()
                    .map(|violation| {
                        json!({
                            "path": path,
                            "line": violation.line,
                            "column": violation.column,
                            "rule": violation.rule,
                            "message": violation.message,
                            "remedy": violation.remedy,
                        })
                    })
                    .collect();
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Json(json!({ "kind": "ticket_lint", "violations": violations })),
                )
                    .into_response()
            }
            Self::Initiation(error) => (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("workflow initiation failed: {error}") })),
            )
                .into_response(),
            Self::DuplicateConflict(error) => {
                (StatusCode::CONFLICT, Json(json!({ "error": error }))).into_response()
            }
            Self::Internal(error) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "error": error })),
            )
                .into_response(),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SubmissionResponse {
    pub id: String,
    pub status: String,
    pub risk_tier: String,
    pub target_refs: Vec<String>,
    /// Restate invocation id of the plan workflow started at admission (N1).
    pub invocation_id: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RequestStatusResponse {
    pub id: String,
    pub status: String,
    pub risk_tier: String,
    pub target_refs: Vec<String>,
    #[schema(nullable)]
    pub evidence_ref: Option<String>,
}

#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct SchemaErrors {
    pub errors: Vec<String>,
}

impl IntakeState {
    /// Loads the canonical schema and the repository's normative locked-file globs.
    pub fn new(
        operator_token: impl Into<String>,
        local_repositories: HashMap<String, PathBuf>,
        initiator: WorkflowInitiator,
        store: IntakeStore,
    ) -> Result<Self, IntakeError> {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        Self::with_trusted_root(
            operator_token,
            local_repositories,
            initiator,
            store,
            &repo_root,
        )
    }

    /// Loads `.lockedfiles` from an explicit trusted repository/config root
    /// (required where the compile-time workspace path does not exist, such
    /// as inside the composed container).
    pub fn with_trusted_root(
        operator_token: impl Into<String>,
        local_repositories: HashMap<String, PathBuf>,
        initiator: WorkflowInitiator,
        store: IntakeStore,
        trusted_root: &Path,
    ) -> Result<Self, IntakeError> {
        let operator_token = operator_token.into();
        if operator_token.is_empty() {
            return Err(IntakeError::EmptyOperatorToken);
        }

        let schema: Value = serde_json::from_str(REQUEST_SCHEMA)
            .map_err(|error| IntakeError::Schema(error.to_string()))?;
        let validator = jsonschema::validator_for(&schema)
            .map_err(|error| IntakeError::Schema(error.to_string()))?;
        let program_schema: Value = serde_json::from_str(PROGRAM_REQUEST_SCHEMA)
            .map_err(|error| IntakeError::Schema(error.to_string()))?;
        let program_validator = jsonschema::validator_for(&program_schema)
            .map_err(|error| IntakeError::Schema(error.to_string()))?;
        let locked_globs = load_locked_globs(trusted_root)
            .map_err(|error| IntakeError::LockedFiles(error.to_string()))?;
        let http = reqwest::Client::builder()
            .build()
            .map_err(|error| IntakeError::Environment(error.to_string()))?;

        Ok(Self(Arc::new(IntakeInner {
            operator_token,
            validator,
            program_validator,
            locked_globs,
            local_repositories,
            initiator,
            http,
            store,
        })))
    }

    /// Builds the production state from the environment: bearer token from
    /// `MAMBO_OPERATOR_TOKEN`, the durable record store (which also carries
    /// the run-state enqueue; ADR-0014 §S2) from
    /// `FACTORY_WRITER_DATABASE_URL` (required, fail-closed; SALSA-3-12),
    /// workflow inputs from `MAMBO_CHECKOUT_REF` and
    /// `MAMBO_CONTEXT_BUDGET_BYTES` (harness-value defaults), and the trusted
    /// `.lockedfiles` root from `MAMBO_CONFIG_ROOT` when set.
    pub fn from_env(local_repositories: HashMap<String, PathBuf>) -> Result<Self, IntakeError> {
        let token = env::var("MAMBO_OPERATOR_TOKEN")
            .map_err(|_| IntakeError::Environment("MAMBO_OPERATOR_TOKEN must be set".to_owned()))?;
        let database_url = env::var("FACTORY_WRITER_DATABASE_URL").map_err(|_| {
            IntakeError::Environment("FACTORY_WRITER_DATABASE_URL must be set".to_owned())
        })?;
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy(&database_url)
            .map_err(|error| {
                IntakeError::Environment(format!("invalid FACTORY_WRITER_DATABASE_URL: {error}"))
            })?;
        let store = IntakeStore::Postgres(pool);
        let checkout_ref =
            env::var("MAMBO_CHECKOUT_REF").unwrap_or_else(|_| DEFAULT_CHECKOUT_REF.to_owned());
        let context_budget_bytes = match env::var("MAMBO_CONTEXT_BUDGET_BYTES") {
            Ok(value) => value.parse().map_err(|_| {
                IntakeError::Environment(
                    "MAMBO_CONTEXT_BUDGET_BYTES must be a positive integer".to_owned(),
                )
            })?,
            Err(_) => DEFAULT_CONTEXT_BUDGET_BYTES,
        };
        let initiator = WorkflowInitiator::Engine(EngineInitiator {
            checkout_ref,
            context_budget_bytes,
        });
        match env::var("MAMBO_CONFIG_ROOT") {
            Ok(root) => Self::with_trusted_root(
                token,
                local_repositories,
                initiator,
                store,
                Path::new(&root),
            ),
            Err(_) => Self::new(token, local_repositories, initiator, store),
        }
    }

    async fn submit(&self, value: Value) -> Result<SubmissionResponse, ApiError> {
        // SALSA-3-34: program (epic) requests share the submission endpoint;
        // the declared schema version routes them to the program admission
        // path with its own canonical schema and classifier kind label.
        if value.get("schema_version").and_then(Value::as_str)
            == Some(PROGRAM_REQUEST_SCHEMA_VERSION)
        {
            return self.submit_program(value).await;
        }
        let errors: Vec<String> = self
            .0
            .validator
            .iter_errors(&value)
            .map(|error| error.to_string())
            .collect();
        if !errors.is_empty() {
            return Err(ApiError::InvalidSchema(errors));
        }

        let mut request: RequestEnvelope = serde_json::from_value(value)
            .map_err(|error| ApiError::InvalidEnvelope(error.to_string()))?;
        let id = request.id.to_string();
        // The payload identity is the canonical serialization of the parsed
        // envelope as submitted, before intake's tier/plane overrides.
        let ticket_digest = ticket_digest(&request)?;

        // Durable idempotency (SALSA-3-12): the record store — not process
        // memory — decides whether this request id was already admitted, so
        // restarts change nothing.
        if let Some(existing) = self.0.store.find_record(&id).await.map_err(store_error)? {
            return self
                .resolve_resubmission(existing, &ticket_digest, &mut request)
                .await;
        }

        let classification =
            classify_request(request.request_type, &request.targets, &self.0.locked_globs);
        let tier = classification.tier;
        request.risk.tier = tier;

        // P1 schedules stages on linux-container; keep the requester envelope typed
        // while applying the scheduler-owned plane decision at intake.
        request.execution_profile.plane_requirements = vec![ExecutionPlane::LinuxContainer];

        let policy_decision = if tier == RiskTier::T3 {
            PolicyDecisionValue::HumanApprovalRequired
        } else {
            PolicyDecisionValue::AutoProceed
        };
        let target_refs = pin_targets(&request.targets, &self.0.local_repositories)?;
        // SALSA-3-11: fail-closed ticket lint for plan admission — after
        // target pinning (the content source), before the durable record
        // and everything downstream of it. A refusal leaves no record, no
        // dispatch, no spend reservation, and no model invocation.
        // SALSA-3-21: the lint's canonical ticket path becomes part of the
        // durable record; non-plan requests are never linted and store NULL.
        let declared_ticket_path = if matches!(request.request_type, RequestType::Plan) {
            Some(lint_plan_ticket(
                &request.targets,
                &target_refs,
                &self.0.local_repositories,
            )?)
        } else {
            None
        };
        let record = IntakeRecord {
            request_id: id.clone(),
            ticket_digest: ticket_digest.clone(),
            requester_principal: request.requester.principal.clone(),
            submitted_at: request.created_at,
            risk_tier: tier,
            target_refs,
            policy_rule: format!("{}@{}", classification.rule, policy::POLICY_VERSION),
            policy_decision,
            declared_ticket_path,
        };
        // Fail-closed (E3-01): the admission record must be durable BEFORE
        // any dispatch. A write failure refuses the request outright, so no
        // invocation can ever exist without a record. With the engine
        // initiator the run-state enqueue rides in the SAME transaction
        // (ADR-0014 §S2): exactly-once is this write's uniqueness.
        let run = self.plan_run_enqueue(&id, &request, &record.target_refs);
        self.0
            .store
            .insert_record_with_run(&record, run.as_ref())
            .await
            .map_err(store_error)?;
        // A concurrent duplicate may have inserted first (the insert is
        // conflict-tolerant); the durable row is the authority for the
        // pins, tier, and digest everybody must agree on.
        let authoritative = self
            .0
            .store
            .find_record(&id)
            .await
            .map_err(store_error)?
            .ok_or_else(|| ApiError::Internal("admitted record is unreadable".to_owned()))?;
        if authoritative.ticket_digest != ticket_digest {
            return Err(duplicate_conflict(&id));
        }
        // The workflow is keyed by the request id, so a concurrent or
        // repeated dispatch converges on one invocation.
        let invocation_id = self
            .initiate_workflow(&id, &request, &authoritative.target_refs)
            .await?;
        let invocation_id = self
            .0
            .store
            .record_invocation(&id, &invocation_id)
            .await
            .map_err(store_error)?;
        Ok(submission_response(&authoritative, invocation_id))
    }

    /// Admits a program (epic) request (SALSA-3-34): same durable admission
    /// discipline as plan requests — validate, classify against
    /// `.lockedfiles` and the risk-tier classes, pin targets, prove the
    /// declared epic readable at the pinned commit, persist the record, and
    /// only then dispatch the durable program workflow.
    async fn submit_program(&self, value: Value) -> Result<SubmissionResponse, ApiError> {
        let errors: Vec<String> = self
            .0
            .program_validator
            .iter_errors(&value)
            .map(|error| error.to_string())
            .collect();
        if !errors.is_empty() {
            return Err(ApiError::InvalidSchema(errors));
        }
        let mut request: ProgramRequestEnvelope = serde_json::from_value(value)
            .map_err(|error| ApiError::InvalidEnvelope(error.to_string()))?;
        let id = request.id.to_string();
        let ticket_digest = program_digest(&request)?;
        if let Some(existing) = self.0.store.find_record(&id).await.map_err(store_error)? {
            return self
                .resolve_program_resubmission(existing, &ticket_digest, &mut request)
                .await;
        }
        let classification = classify_program_request(&request.targets, &self.0.locked_globs);
        let tier = classification.tier;
        request.risk.tier = tier;
        request.execution_profile.plane_requirements = vec![ExecutionPlane::LinuxContainer];
        let policy_decision = if tier == RiskTier::T3 {
            PolicyDecisionValue::HumanApprovalRequired
        } else {
            PolicyDecisionValue::AutoProceed
        };
        let target_refs = pin_targets(&request.targets, &self.0.local_repositories)?;
        // Fail-closed epic readability (the epic is free-form, so there is
        // no document lint): the declared epic must exist as a UTF-8 blob at
        // the pinned commit before anything durable happens.
        verify_pinned_epic(&request.targets, &target_refs, &self.0.local_repositories)?;
        let record = IntakeRecord {
            request_id: id.clone(),
            ticket_digest: ticket_digest.clone(),
            requester_principal: request.requester.principal.clone(),
            submitted_at: request.created_at,
            risk_tier: tier,
            target_refs,
            policy_rule: format!("{}@{}", classification.rule, policy::POLICY_VERSION),
            policy_decision,
            // The declared epic path (`targets[0].paths[0]`), already
            // verified readable at the pinned commit above — the program
            // run's declared identity, so the read model can title the
            // run instead of rendering "unknown".
            declared_ticket_path: request
                .targets
                .first()
                .and_then(|target| target.paths.as_ref())
                .and_then(|paths| paths.first())
                .cloned(),
        };
        // ADR-0014 §S2: the program run-state enqueue rides in the same
        // transaction as the admission record, like the plan path.
        let run = self.program_run_enqueue(&id, &request, &record.target_refs);
        self.0
            .store
            .insert_record_with_run(&record, run.as_ref())
            .await
            .map_err(store_error)?;
        let authoritative = self
            .0
            .store
            .find_record(&id)
            .await
            .map_err(store_error)?
            .ok_or_else(|| ApiError::Internal("admitted record is unreadable".to_owned()))?;
        if authoritative.ticket_digest != ticket_digest {
            return Err(duplicate_conflict(&id));
        }
        let invocation_id = self
            .initiate_program_workflow(&id, &request, &authoritative.target_refs)
            .await?;
        let invocation_id = self
            .0
            .store
            .record_invocation(&id, &invocation_id)
            .await
            .map_err(store_error)?;
        Ok(submission_response(&authoritative, invocation_id))
    }

    /// Program twin of [`Self::resolve_resubmission`].
    async fn resolve_program_resubmission(
        &self,
        existing: IntakeRecord,
        ticket_digest: &str,
        request: &mut ProgramRequestEnvelope,
    ) -> Result<SubmissionResponse, ApiError> {
        if existing.ticket_digest != ticket_digest {
            return Err(duplicate_conflict(&existing.request_id));
        }
        if let Some(invocation_id) = self
            .0
            .store
            .find_invocation(&existing.request_id)
            .await
            .map_err(store_error)?
        {
            return Ok(submission_response(&existing, invocation_id));
        }
        request.risk.tier = existing.risk_tier;
        request.execution_profile.plane_requirements = vec![ExecutionPlane::LinuxContainer];
        let invocation_id = self
            .initiate_program_workflow(&existing.request_id, request, &existing.target_refs)
            .await?;
        let invocation_id = self
            .0
            .store
            .record_invocation(&existing.request_id, &invocation_id)
            .await
            .map_err(store_error)?;
        Ok(submission_response(&existing, invocation_id))
    }

    /// The run-state enqueue rider for a plan admission under the engine
    /// initiator: the SAME durable request body the Restate ingress
    /// carried (`DurablePlanRequest`), keyed by the request id. `None`
    /// under every other initiator.
    fn plan_run_enqueue(
        &self,
        request_id: &str,
        envelope: &RequestEnvelope,
        target_refs: &[String],
    ) -> Option<RunEnqueue> {
        let WorkflowInitiator::Engine(initiator) = &self.0.initiator else {
            return None;
        };
        Some(RunEnqueue {
            run_key: request_id.to_owned(),
            workflow: run_state::WorkflowKind::Plan,
            payload: json!({
                "request": {
                    "request": envelope,
                    "target_refs": target_refs,
                    "checkout_ref": initiator.checkout_ref,
                    "context_budget_bytes": initiator.context_budget_bytes,
                }
            }),
        })
    }

    /// Program twin of [`Self::plan_run_enqueue`] (`DurableProgramRequest`).
    fn program_run_enqueue(
        &self,
        request_id: &str,
        envelope: &ProgramRequestEnvelope,
        target_refs: &[String],
    ) -> Option<RunEnqueue> {
        let WorkflowInitiator::Engine(initiator) = &self.0.initiator else {
            return None;
        };
        Some(RunEnqueue {
            run_key: request_id.to_owned(),
            workflow: run_state::WorkflowKind::Program,
            payload: json!({
                "request": {
                    "request": envelope,
                    "target_refs": target_refs,
                    "checkout_ref": initiator.checkout_ref,
                    "context_budget_bytes": initiator.context_budget_bytes,
                    "rejection_note": Value::Null,
                }
            }),
        })
    }

    /// Submits the program workflow invocation: a direct idempotent
    /// run-state enqueue under the engine initiator, the durable async
    /// send form (`POST {ingress}/ProgramWorkflow/{request_id}/run/send`)
    /// under the retired Restate one.
    async fn initiate_program_workflow(
        &self,
        request_id: &str,
        envelope: &ProgramRequestEnvelope,
        target_refs: &[String],
    ) -> Result<String, ApiError> {
        let initiator = match &self.0.initiator {
            WorkflowInitiator::Stub => return Ok("stub-invocation".to_owned()),
            WorkflowInitiator::Engine(_) => {
                let run = self
                    .program_run_enqueue(request_id, envelope, target_refs)
                    .expect("engine initiator builds a program run enqueue");
                self.0.store.enqueue_run(&run).await.map_err(store_error)?;
                return Ok(format!("run-state:{request_id}"));
            }
            WorkflowInitiator::Restate(initiator) => initiator,
        };
        let body = json!({
            "request": {
                "request": envelope,
                "target_refs": target_refs,
                "checkout_ref": initiator.checkout_ref,
                "context_budget_bytes": initiator.context_budget_bytes,
                "rejection_note": Value::Null,
            }
        });
        let url = format!(
            "{}/ProgramWorkflow/{request_id}/run/send",
            initiator.ingress_url.trim_end_matches('/')
        );
        self.send_workflow(url, &body).await
    }

    /// Resolves a re-submitted request id against its immutable admission
    /// record: identical payloads are idempotent (the stored correlation is
    /// returned, re-dispatching only when the invocation was never
    /// recorded), conflicting payloads are refused.
    async fn resolve_resubmission(
        &self,
        existing: IntakeRecord,
        ticket_digest: &str,
        request: &mut RequestEnvelope,
    ) -> Result<SubmissionResponse, ApiError> {
        if existing.ticket_digest != ticket_digest {
            return Err(duplicate_conflict(&existing.request_id));
        }
        if let Some(invocation_id) = self
            .0
            .store
            .find_invocation(&existing.request_id)
            .await
            .map_err(store_error)?
        {
            return Ok(submission_response(&existing, invocation_id));
        }
        // Admitted-but-undispatched crash/failure window: re-dispatch the
        // same workflow key (idempotent inside Restate) using the stored
        // authoritative tier and pins — a moved git ref between submissions
        // cannot fork the correlation.
        request.risk.tier = existing.risk_tier;
        request.execution_profile.plane_requirements = vec![ExecutionPlane::LinuxContainer];
        let invocation_id = self
            .initiate_workflow(&existing.request_id, request, &existing.target_refs)
            .await?;
        let invocation_id = self
            .0
            .store
            .record_invocation(&existing.request_id, &invocation_id)
            .await
            .map_err(store_error)?;
        Ok(submission_response(&existing, invocation_id))
    }

    /// Submits the plan workflow invocation: a direct idempotent run-state
    /// enqueue under the engine initiator (the row is keyed by the request
    /// id, so a repeated dispatch converges on one run), the durable async
    /// send form (`POST {ingress}/PlanWorkflow/{request_id}/plan/send`)
    /// under the retired Restate one.
    async fn initiate_workflow(
        &self,
        request_id: &str,
        envelope: &RequestEnvelope,
        target_refs: &[String],
    ) -> Result<String, ApiError> {
        let initiator = match &self.0.initiator {
            WorkflowInitiator::Stub => return Ok("stub-invocation".to_owned()),
            WorkflowInitiator::Engine(_) => {
                let run = self
                    .plan_run_enqueue(request_id, envelope, target_refs)
                    .expect("engine initiator builds a plan run enqueue");
                self.0.store.enqueue_run(&run).await.map_err(store_error)?;
                return Ok(format!("run-state:{request_id}"));
            }
            WorkflowInitiator::Restate(initiator) => initiator,
        };
        let body = json!({
            "request": {
                "request": envelope,
                "target_refs": target_refs,
                "checkout_ref": initiator.checkout_ref,
                "context_budget_bytes": initiator.context_budget_bytes,
            }
        });
        let url = format!(
            "{}/PlanWorkflow/{request_id}/plan/send",
            initiator.ingress_url.trim_end_matches('/')
        );
        self.send_workflow(url, &body).await
    }

    /// Posts a durable async workflow send and surfaces the invocation id,
    /// treating a repeated workflow key (HTTP 409 + `x-restate-id`) as the
    /// idempotent success it is.
    async fn send_workflow(&self, url: String, body: &Value) -> Result<String, ApiError> {
        let response = self
            .0
            .http
            .post(url)
            .json(body)
            .send()
            .await
            .map_err(|error| {
                ApiError::Initiation(format!("restate ingress send was not accepted: {error}"))
            })?;
        let status = response.status();
        // A re-submitted workflow key is reported by Restate as previously
        // accepted (HTTP 409) with the invocation id in the x-restate-id
        // header; surface it instead of inventing deduplication.
        let header_invocation_id = response
            .headers()
            .get("x-restate-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let text = response.text().await.unwrap_or_default();
        if status.is_success() || status == StatusCode::CONFLICT {
            serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|value| {
                    value
                        .get("invocationId")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
                .or(header_invocation_id)
                .ok_or_else(|| {
                    ApiError::Initiation(
                        "restate ingress accepted the send but returned no invocation id"
                            .to_owned(),
                    )
                })
        } else {
            let mut detail = text;
            detail.truncate(500);
            Err(ApiError::Initiation(format!(
                "restate ingress rejected the send with HTTP {status}: {detail}"
            )))
        }
    }

    async fn get(&self, id: &str) -> Result<Option<RequestStatusResponse>, ApiError> {
        let id = id.to_ascii_lowercase();
        Ok(self
            .0
            .store
            .find_record(&id)
            .await
            .map_err(store_error)?
            .map(|record| RequestStatusResponse {
                id,
                status: status_text(WorkflowStatus::Pending).to_owned(),
                risk_tier: record.risk_tier.as_str().to_owned(),
                target_refs: record.target_refs,
                evidence_ref: None,
            }))
    }

    fn authorized(&self, headers: &HeaderMap) -> bool {
        let Some(value) = headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
        else {
            return false;
        };
        let Some(supplied) = value.strip_prefix("Bearer ") else {
            return false;
        };
        bool::from(self.0.operator_token.as_bytes().ct_eq(supplied.as_bytes()))
    }
}

/// Returns the API router. Authentication is applied before endpoint extraction.
pub fn router(state: IntakeState) -> Router {
    Router::new()
        .route("/requests", post(submit_request))
        .route("/requests/{id}", get(get_request))
        .layer(middleware::from_fn_with_state(state.clone(), authenticate))
        .with_state(state)
}

/// Serves the intake routes on an explicit bind address. The safe default for
/// callers without container networking remains the IPv4 loopback.
pub async fn serve(state: IntakeState, address: SocketAddr) -> io::Result<()> {
    let listener = tokio_listener(address).await?;
    axum::serve(listener, router(state)).await
}

/// Binds only to IPv4 loopback and serves the intake routes.
pub async fn serve_loopback(state: IntakeState, port: u16) -> io::Result<()> {
    serve(
        state,
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
    )
    .await
}

async fn tokio_listener(address: SocketAddr) -> io::Result<tokio::net::TcpListener> {
    tokio::net::TcpListener::bind(address).await
}

async fn authenticate(
    State(state): State<IntakeState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if !state.authorized(request.headers()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    next.run(request).await
}

#[utoipa::path(
    post,
    path = "/requests",
    request_body(content = Value, content_type = "application/json"),
    responses(
        (status = 202, description = "Request accepted and plan workflow initiated", body = SubmissionResponse),
        (status = 401, description = "Bearer authentication required"),
        (status = 409, description = "Request id was already admitted with a different payload"),
        (status = 422, description = "Request refused before admission: envelope schema \
            validation failed (`errors` array), a target or the declared plan ticket is \
            unresolvable/unreadable at the pinned commit (`error` string), or the plan \
            ticket failed the normative template lint (`kind` == `ticket_lint` with the \
            complete `violations` list)", body = SchemaErrors),
        (status = 500, description = "Durable admission record could not be written; request not admitted"),
        (status = 502, description = "Workflow initiation was not accepted; request not admitted")
    )
)]
async fn submit_request(
    State(state): State<IntakeState>,
    Json(value): Json<Value>,
) -> Result<(StatusCode, Json<SubmissionResponse>), ApiError> {
    state
        .submit(value)
        .await
        .map(|response| (StatusCode::ACCEPTED, Json(response)))
}

#[utoipa::path(
    get,
    path = "/requests/{id}",
    params(("id" = String, Path, description = "UUIDv7 request id")),
    responses(
        (status = 200, description = "Request status and evidence reference", body = RequestStatusResponse),
        (status = 401, description = "Bearer authentication required"),
        (status = 404, description = "Request not found")
    )
)]
async fn get_request(
    State(state): State<IntakeState>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<RequestStatusResponse>, StatusCode> {
    match state
        .get(&id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    {
        Some(request) => Ok(Json(request)),
        None => Err(StatusCode::NOT_FOUND),
    }
}

#[derive(OpenApi)]
#[openapi(
    paths(submit_request, get_request),
    components(schemas(
        SubmissionResponse,
        RequestStatusResponse,
        SchemaErrors,
        WorkflowStatus
    ))
)]
struct IntakeApi;

/// Generates the OpenAPI document for the two intake endpoints.
pub fn openapi_document() -> utoipa::openapi::OpenApi {
    let mut document = IntakeApi::openapi();
    document.info.title = "MAMBO Intake API".to_owned();
    document.info.version = REQUEST_SCHEMA_VERSION.to_owned();
    document.info.description = Some("The Phase 1 request submission and status API.".to_owned());
    document
}

/// Runs the authoritative landed classifier using the repository's normative `.lockedfiles`.
pub fn classify_landed_request(
    request_type: RequestType,
    targets: &[RequestTarget],
) -> Result<Classification, IntakeError> {
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    classify_landed_request_with_root(request_type, targets, &repo_root)
}

/// Runs the landed classifier from a trusted runtime repository/config root.
pub fn classify_landed_request_with_root(
    request_type: RequestType,
    targets: &[RequestTarget],
    trusted_root: &Path,
) -> Result<Classification, IntakeError> {
    let locked_globs = load_locked_globs(trusted_root)
        .map_err(|error| IntakeError::LockedFiles(error.to_string()))?;
    Ok(classify_request(request_type, targets, &locked_globs))
}

/// Deterministically classifies declared paths using `.lockedfiles` and the risk-tier classes.
pub fn classify_request(
    request_type: RequestType,
    targets: &[RequestTarget],
    locked_globs: &[String],
) -> Classification {
    if targets.iter().any(|target| target.paths.is_none()) {
        return classification(request_type, RiskTier::T3, "no-declared-paths");
    }

    let paths = targets
        .iter()
        .flat_map(|target| target.paths.as_deref().unwrap_or_default());
    let paths: Vec<&str> = paths.map(String::as_str).collect();
    if paths.is_empty() {
        return classification(request_type, RiskTier::T3, "no-declared-paths");
    }

    if paths.iter().any(|path| !is_clean_repo_relative_path(path)) {
        return classification(request_type, RiskTier::T3, "invalid-declared-path");
    }
    if paths
        .iter()
        .any(|path| locked_globs.iter().any(|glob| glob_matches(glob, path)))
    {
        return classification(request_type, RiskTier::T3, "locked-path");
    }

    let tier = paths
        .iter()
        .map(|path| path_tier(path))
        .fold(RiskTier::T0, higher_tier);
    classification(request_type, tier, tier_rule(tier))
}

fn classification(request_type: RequestType, tier: RiskTier, rule: &str) -> Classification {
    Classification {
        tier,
        rule: format!("intake.{}.{}", request_type.as_str(), rule),
    }
}

/// Runs the landed classifier for a program (epic) request from a trusted
/// runtime repository/config root (SALSA-3-34).
pub fn classify_landed_program_request_with_root(
    targets: &[RequestTarget],
    trusted_root: &Path,
) -> Result<Classification, IntakeError> {
    let locked_globs = load_locked_globs(trusted_root)
        .map_err(|error| IntakeError::LockedFiles(error.to_string()))?;
    Ok(classify_program_request(targets, &locked_globs))
}

/// Deterministically classifies a program request's declared epic paths
/// with the same `.lockedfiles` and risk-tier classes as every other
/// request kind; only the rule's kind label differs.
pub fn classify_program_request(
    targets: &[RequestTarget],
    locked_globs: &[String],
) -> Classification {
    let planning = classify_request(RequestType::Plan, targets, locked_globs);
    let prefix = format!("intake.{}.", RequestType::Plan.as_str());
    let rule = planning
        .rule
        .strip_prefix(&prefix)
        .unwrap_or(&planning.rule);
    Classification {
        tier: planning.tier,
        rule: format!("intake.program.{rule}"),
    }
}

fn tier_rule(tier: RiskTier) -> &'static str {
    match tier {
        RiskTier::T0 => "declared-paths.t0",
        RiskTier::T1 => "declared-paths.t1",
        RiskTier::T2 => "declared-paths.t2",
        RiskTier::T3 => "declared-paths.t3",
    }
}

fn path_tier(path: &str) -> RiskTier {
    let path = path.to_ascii_lowercase();
    let file = path.rsplit('/').next().unwrap_or(&path);
    if is_test_path(&path) || is_dev_tooling_path(&path) || is_dependency_manifest(file) {
        return RiskTier::T1;
    }
    if path.starts_with("docs/")
        || matches!(
            file.rsplit('.').next().unwrap_or_default(),
            "md" | "rst" | "txt"
        )
        || matches!(
            file.rsplit('.').next().unwrap_or_default(),
            "toml" | "yaml" | "yml" | "json" | "jsonc" | "ini"
        )
    {
        return RiskTier::T0;
    }
    RiskTier::T2
}

fn is_test_path(path: &str) -> bool {
    path.split('/').any(|segment| {
        segment == "tests"
            || segment == "test"
            || segment.ends_with("_test")
            || segment.ends_with(".test")
            || segment.ends_with(".spec")
    })
}

fn is_dev_tooling_path(path: &str) -> bool {
    [
        "tools/",
        "scripts/",
        "infra/compose/",
        ".devcontainer/",
        ".github/",
    ]
    .iter()
    .any(|prefix| path.starts_with(prefix))
}

fn is_dependency_manifest(file: &str) -> bool {
    matches!(
        file,
        "cargo.toml"
            | "cargo.lock"
            | "package.json"
            | "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "requirements.txt"
            | "pyproject.toml"
    )
}

fn is_clean_repo_relative_path(path: &str) -> bool {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') {
        return false;
    }
    if path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    !Path::new(path).is_absolute()
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

fn glob_matches(pattern: &str, path: &str) -> bool {
    let (pattern, path) = (pattern.as_bytes(), path.as_bytes());
    let (mut pattern_index, mut path_index) = (0, 0);
    let (mut star_index, mut retry_path_index) = (None, 0);

    while path_index < path.len() {
        if pattern_index < pattern.len()
            && (pattern[pattern_index] == b'?' || pattern[pattern_index] == path[path_index])
        {
            pattern_index += 1;
            path_index += 1;
        } else if pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
            star_index = Some(pattern_index);
            pattern_index += 1;
            retry_path_index = path_index;
        } else if let Some(star) = star_index {
            pattern_index = star + 1;
            retry_path_index += 1;
            path_index = retry_path_index;
        } else {
            return false;
        }
    }

    while pattern_index < pattern.len() && pattern[pattern_index] == b'*' {
        pattern_index += 1;
    }
    pattern_index == pattern.len()
}

fn load_locked_globs(repo_root: &Path) -> io::Result<Vec<String>> {
    fs::read_to_string(repo_root.join(".lockedfiles")).map(|contents| {
        contents
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    })
}

fn pin_targets(
    targets: &[RequestTarget],
    repositories: &HashMap<String, PathBuf>,
) -> Result<Vec<String>, ApiError> {
    targets
        .iter()
        .map(|target| {
            let repository = repositories.get(&target.repo).ok_or_else(|| {
                ApiError::UnresolvableTarget(format!(
                    "target repository `{}` has no local checkout",
                    target.repo
                ))
            })?;
            let revision = format!("{}^{{commit}}", target.git_ref);
            let output = Command::new("git")
                .arg("-C")
                .arg(repository)
                .args(["rev-parse", "--verify", "--end-of-options"])
                .arg(revision)
                .output()
                .map_err(|error| {
                    ApiError::UnresolvableTarget(format!(
                        "could not resolve target repository `{}`: {error}",
                        target.repo
                    ))
                })?;
            if !output.status.success() {
                return Err(ApiError::UnresolvableTarget(format!(
                    "could not resolve ref `{}` in target repository `{}`",
                    target.git_ref, target.repo
                )));
            }
            let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if sha.is_empty() || !sha.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(ApiError::UnresolvableTarget(format!(
                    "git returned an invalid object id for target repository `{}`",
                    target.repo
                )));
            }
            Ok(format!("{}@{}", target.repo, sha))
        })
        .collect()
}

/// SALSA-3-11: enforces the normative ticket lint on a plan request. The
/// ticket is the first declared path of the first target — the producer's
/// and workflow's shared convention (`mambo plan` puts it first; the
/// workflow derives the parent ticket from `targets[0].paths[0]`) — read
/// from the pinned commit object, never from a request-supplied filesystem
/// path or the mutable working tree. On success it returns that canonical
/// declared ticket path verbatim — the exact requester-declared string the
/// lint proved readable — for persistence in the admission record
/// (SALSA-3-21).
fn lint_plan_ticket(
    targets: &[RequestTarget],
    target_refs: &[String],
    repositories: &HashMap<String, PathBuf>,
) -> Result<String, ApiError> {
    let target = targets
        .first()
        .ok_or_else(|| ApiError::TicketUnreadable("plan request declares no targets".to_owned()))?;
    let ticket_path = target
        .paths
        .as_ref()
        .and_then(|paths| paths.first())
        .ok_or_else(|| {
            ApiError::TicketUnreadable(
                "plan request declares no ticket path (targets[0].paths[0])".to_owned(),
            )
        })?;
    let repository = repositories.get(&target.repo).ok_or_else(|| {
        ApiError::Internal(format!(
            "pinned repository `{}` has no local checkout",
            target.repo
        ))
    })?;
    let sha = target_refs
        .first()
        .and_then(|pin| pin.rsplit_once('@'))
        .map(|(_, sha)| sha)
        .ok_or_else(|| ApiError::Internal("pinned target ref is malformed".to_owned()))?;
    let content = read_pinned_ticket(repository, sha, ticket_path)?;
    let violations = ticket_lint::lint_ticket(&content);
    if violations.is_empty() {
        Ok(ticket_path.clone())
    } else {
        Err(ApiError::TicketLint {
            path: ticket_path.clone(),
            violations,
        })
    }
}

/// Reads the declared ticket path as a UTF-8 blob at the pinned commit in
/// the local repository checkout — the same object store `pin_targets`
/// resolved the commit against. The object name starts with the validated
/// 40-hex pin, so it can never be parsed as a git option. Missing paths,
/// non-blob objects, and non-UTF-8 content are client-addressable
/// refusals; a git subprocess that cannot run or an unreadable verified
/// blob is an internal error.
fn read_pinned_ticket(repository: &Path, sha: &str, path: &str) -> Result<String, ApiError> {
    let object = format!("{sha}:{path}");
    let typed = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["cat-file", "-t", &object])
        .output()
        .map_err(|error| ApiError::Internal(format!("git cat-file could not run: {error}")))?;
    if !typed.status.success() {
        return Err(ApiError::TicketUnreadable(format!(
            "declared ticket path `{path}` does not exist at pinned commit {sha}"
        )));
    }
    let object_type = String::from_utf8_lossy(&typed.stdout).trim().to_owned();
    if object_type != "blob" {
        return Err(ApiError::TicketUnreadable(format!(
            "declared ticket path `{path}` is not a regular file at pinned commit {sha} \
             (git object type `{object_type}`)"
        )));
    }
    let content = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["cat-file", "blob", &object])
        .output()
        .map_err(|error| ApiError::Internal(format!("git cat-file could not run: {error}")))?;
    if !content.status.success() {
        return Err(ApiError::Internal(format!(
            "git could not read blob `{object}`: {}",
            String::from_utf8_lossy(&content.stderr).trim()
        )));
    }
    String::from_utf8(content.stdout).map_err(|_| {
        ApiError::TicketUnreadable(format!(
            "declared ticket path `{path}` at pinned commit {sha} is not valid UTF-8"
        ))
    })
}

fn higher_tier(left: RiskTier, right: RiskTier) -> RiskTier {
    let mut state = policy::TierState::new(left);
    if state.raise(right).is_err() {
        left
    } else {
        state.current()
    }
}

fn status_text(status: WorkflowStatus) -> &'static str {
    match status {
        WorkflowStatus::Pending => "pending",
    }
}

fn submission_response(record: &IntakeRecord, invocation_id: String) -> SubmissionResponse {
    SubmissionResponse {
        id: record.request_id.clone(),
        status: status_text(WorkflowStatus::Pending).to_owned(),
        risk_tier: record.risk_tier.as_str().to_owned(),
        target_refs: record.target_refs.clone(),
        invocation_id,
    }
}

/// `sha256:` + hex digest of the canonical serialization of the parsed
/// envelope — deterministic across clients' JSON key ordering, and computed
/// before intake's tier/plane overrides so it captures the submitted intent.
fn ticket_digest(envelope: &RequestEnvelope) -> Result<String, ApiError> {
    let canonical = serde_json::to_string(envelope)
        .map_err(|error| ApiError::Internal(format!("envelope is unserializable: {error}")))?;
    Ok(format!("sha256:{:x}", Sha256::digest(canonical.as_bytes())))
}

/// Program twin of [`ticket_digest`]: canonical serialization of the parsed
/// program envelope as submitted, before intake's tier/plane overrides.
fn program_digest(envelope: &ProgramRequestEnvelope) -> Result<String, ApiError> {
    let canonical = serde_json::to_string(envelope)
        .map_err(|error| ApiError::Internal(format!("envelope is unserializable: {error}")))?;
    Ok(format!("sha256:{:x}", Sha256::digest(canonical.as_bytes())))
}

/// SALSA-3-34: fail-closed epic readability for program admission. The epic
/// is the first declared path of the first target, read from the pinned
/// commit object. Unlike plan tickets the epic is free-form, so only
/// existence/UTF-8 readability is enforced — no document lint.
fn verify_pinned_epic(
    targets: &[RequestTarget],
    target_refs: &[String],
    repositories: &HashMap<String, PathBuf>,
) -> Result<(), ApiError> {
    let target = targets.first().ok_or_else(|| {
        ApiError::TicketUnreadable("program request declares no targets".to_owned())
    })?;
    let epic_path = target
        .paths
        .as_ref()
        .and_then(|paths| paths.first())
        .ok_or_else(|| {
            ApiError::TicketUnreadable(
                "program request declares no epic path (targets[0].paths[0])".to_owned(),
            )
        })?;
    let repository = repositories.get(&target.repo).ok_or_else(|| {
        ApiError::Internal(format!(
            "pinned repository `{}` has no local checkout",
            target.repo
        ))
    })?;
    let sha = target_refs
        .first()
        .and_then(|pin| pin.rsplit_once('@'))
        .map(|(_, sha)| sha)
        .ok_or_else(|| ApiError::Internal("pinned target ref is malformed".to_owned()))?;
    read_pinned_ticket(repository, sha, epic_path).map(|_| ())
}

fn store_error(error: StoreError) -> ApiError {
    ApiError::Internal(error.to_string())
}

fn duplicate_conflict(request_id: &str) -> ApiError {
    ApiError::DuplicateConflict(format!(
        "request {request_id} was already admitted with a different payload; \
         admission records are immutable"
    ))
}

#[cfg(test)]
mod tests {
    use std::{
        future::Future,
        path::PathBuf,
        process::Command,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread,
        time::{SystemTime, UNIX_EPOCH},
    };

    use axum::{
        body::{Body, to_bytes},
        http::{Request, StatusCode, header::AUTHORIZATION},
    };
    use contracts::{
        PolicyDecisionValue, REQUEST_SCHEMA_VERSION, RequestTarget, RequestType, RiskTier,
        ticket_lint,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::{
        EngineInitiator, IntakeState, IntakeStore, MemoryStore, RestateInitiator,
        WorkflowInitiator, classify_request, load_locked_globs, openapi_document, router,
    };

    const REQUEST_ID: &str = "018f47a1-7b6c-7abc-8def-0123456789ab";
    const SECOND_REQUEST_ID: &str = "018f47a1-7b6c-7abc-8def-0123456789ac";
    const TARGET_REPO: &str = "example/service";

    /// A ticket that satisfies every normative template rule (mirrors the
    /// lint library's own conforming fixture).
    const CONFORMING_TICKET: &str = "\
# SALSA-9-99 — Test ticket

**Sprint:** 9 / W9 · **Priority:** P0 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** none.

**Spec basis:** test fixture.

## 1. Why

Because.

## 2. Required change

Change.

## 3. Acceptance criteria

- [ ] One criterion.

## 4. Out of scope

Everything else.

## 5. Permitted new dependencies

None.

## 6. Live seams

None. This fixture stubs no external boundary.
";

    /// The conforming ticket broken twice: no checkbox criterion (TKT008)
    /// and an empty Out of scope section (TKT009).
    fn broken_ticket() -> String {
        CONFORMING_TICKET
            .replacen("- [ ] One criterion.", "1. One criterion.", 1)
            .replacen("Everything else.\n", "\n", 1)
    }

    /// The conforming ticket with its Live seams section removed: a
    /// new-phase (phase 9) ticket that violates exactly TKT012.
    fn no_live_seams_ticket() -> String {
        let stripped = CONFORMING_TICKET.replacen(
            "\n## 6. Live seams\n\nNone. This fixture stubs no external boundary.\n",
            "",
            1,
        );
        assert_ne!(stripped, CONFORMING_TICKET, "section must be removed");
        stripped
    }

    /// The conforming ticket carrying the gap #99 AC9 shape — an
    /// unsourced `$5.00` session ceiling in an acceptance criterion: a
    /// new-phase (phase 9) ticket that violates exactly TKT013.
    fn unsourced_limit_ticket() -> String {
        let unsourced = CONFORMING_TICKET.replacen(
            "- [ ] One criterion.",
            "- [ ] The session MUST stop spending at a $5.00 per-session ceiling.",
            1,
        );
        assert_ne!(unsourced, CONFORMING_TICKET, "criterion must be replaced");
        unsourced
    }

    fn valid_request() -> Value {
        json!({
            "schema_version": "request-envelope.v0",
            "id": REQUEST_ID,
            "created_at": "2026-11-17T12:00:00Z",
            "type": "implement",
            "requester": {"principal": "operator", "kind": "human"},
            "purpose": "Update source",
            "targets": [{
                "repo": TARGET_REPO,
                "ref": "HEAD",
                "paths": ["src/main.rs"]
            }],
            "outcome": "Source updated",
            "risk": {"tier": "T0", "reversibility": "reversible"},
            "authority": {"max_credential_ttl_seconds": 300},
            "budgets": {"wall_time_seconds": 60, "cost_usd": 1.0},
            "execution_profile": {"plane_requirements": ["macos"]},
            "rollout_profile": "plan-only"
        })
    }

    /// A schema-valid `plan` envelope whose ticket is `ticket_path`.
    fn plan_request(ticket_path: &str) -> Value {
        let mut value = valid_request();
        value["type"] = json!("plan");
        value["targets"][0]["paths"] = json!([ticket_path]);
        value
    }

    fn fixture_repository() -> (PathBuf, String) {
        // The timestamp alone can collide across concurrently starting
        // tests; a process-wide counter keeps every fixture path unique.
        static FIXTURE_SEQUENCE: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let sequence = FIXTURE_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "mambo-intake-git-{}-{unique}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create fixture repo");
        run_git(&path, ["init", "-q"]);
        run_git(&path, ["config", "user.name", "Intake Test"]);
        run_git(
            &path,
            ["config", "user.email", "intake-test@example.invalid"],
        );
        std::fs::create_dir_all(path.join("src")).expect("create source directory");
        std::fs::write(path.join("src/main.rs"), "fn main() {}\n").expect("write fixture");
        std::fs::create_dir_all(path.join("docs/tickets")).expect("create tickets directory");
        std::fs::write(path.join("docs/tickets/ok.md"), CONFORMING_TICKET)
            .expect("write ticket fixture");
        std::fs::write(path.join("docs/tickets/broken.md"), broken_ticket())
            .expect("write ticket fixture");
        std::fs::write(
            path.join("docs/tickets/no-live-seams.md"),
            no_live_seams_ticket(),
        )
        .expect("write ticket fixture");
        std::fs::write(
            path.join("docs/tickets/unsourced-limit.md"),
            unsourced_limit_ticket(),
        )
        .expect("write ticket fixture");
        std::fs::write(
            path.join("docs/tickets/binary.md"),
            [0x23, 0x20, 0xff, 0xfe, 0x0a],
        )
        .expect("write ticket fixture");
        std::fs::create_dir_all(path.join("docs/epics")).expect("create epics directory");
        std::fs::write(
            path.join("docs/epics/epic.md"),
            "# Epic: Test program\n\nBudget envelope: $40.00 USD\n",
        )
        .expect("write epic fixture");
        run_git(&path, ["add", "."]);
        run_git(&path, ["commit", "-qm", "fixture"]);
        let output = Command::new("git")
            .arg("-C")
            .arg(&path)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("read fixture commit");
        assert!(output.status.success());
        let sha = String::from_utf8(output.stdout)
            .expect("git output utf8")
            .trim()
            .to_owned();
        (path, sha)
    }

    fn run_git<const N: usize>(path: &PathBuf, args: [&str; N]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .output()
            .expect("run git fixture command");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn state(repository: PathBuf) -> IntakeState {
        state_with_initiator(repository, WorkflowInitiator::Stub)
    }

    fn state_with_initiator(repository: PathBuf, initiator: WorkflowInitiator) -> IntakeState {
        state_with_parts(
            repository,
            initiator,
            IntakeStore::Memory(MemoryStore::new()),
        )
    }

    fn state_with_parts(
        repository: PathBuf,
        initiator: WorkflowInitiator,
        store: IntakeStore,
    ) -> IntakeState {
        IntakeState::new(
            "secret",
            HashMap::from([(TARGET_REPO.to_owned(), repository)]),
            initiator,
            store,
        )
        .expect("valid intake state")
    }

    /// Reserves a loopback address with nothing listening: any dispatch
    /// attempt against it fails as an initiation error (HTTP 502).
    fn unreachable_initiator() -> WorkflowInitiator {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("probe listener");
        WorkflowInitiator::Restate(RestateInitiator {
            ingress_url: format!("http://{}", listener.local_addr().expect("probe port")),
            checkout_ref: "mambo".to_owned(),
            context_budget_bytes: 524_288,
        })
    }

    fn request(app: axum::Router, method: &str, uri: &str, body: Option<String>) -> ResponseData {
        let mut builder = Request::builder()
            .method(method)
            .uri(uri)
            .header(AUTHORIZATION, "Bearer secret");
        if body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let request = builder
            .body(body.map_or_else(Body::empty, Body::from))
            .expect("build HTTP request");
        let response = block_on(app.oneshot(request)).expect("router response");
        let status = response.status();
        let bytes = block_on(to_bytes(response.into_body(), usize::MAX)).expect("read response");
        ResponseData {
            status,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    struct ResponseData {
        status: StatusCode,
        body: Value,
    }

    struct ThreadWake(thread::Thread);

    impl Wake for ThreadWake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
        let mut context = Context::from_waker(&waker);
        let mut future = Box::pin(future);
        loop {
            match future.as_mut().poll(&mut context) {
                Poll::Ready(value) => return value,
                Poll::Pending => thread::park(),
            }
        }
    }

    #[test]
    fn classifier_covers_risk_table_and_lockedfile_globs() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let globs = load_locked_globs(&repo_root).expect("read locked files");
        let cases = [
            ("README.md", RiskTier::T0),
            ("crates/intake/tests/api.rs", RiskTier::T1),
            ("crates/intake/src/lib.rs", RiskTier::T2),
            ("docs/policies/risk-tiers.md", RiskTier::T3),
        ];
        for (path, expected) in cases {
            let target = RequestTarget {
                repo: TARGET_REPO.to_owned(),
                git_ref: "HEAD".to_owned(),
                paths: Some(vec![path.to_owned()]),
            };
            assert_eq!(
                classify_request(RequestType::Implement, &[target], &globs).tier,
                expected,
                "{path}"
            );
        }
    }

    #[test]
    fn missing_or_unclean_declared_paths_fail_closed_to_t3() {
        let globs = Vec::new();
        for paths in [None, Some(vec!["../secret".to_owned()])] {
            let target = RequestTarget {
                repo: TARGET_REPO.to_owned(),
                git_ref: "HEAD".to_owned(),
                paths,
            };
            assert_eq!(
                classify_request(RequestType::Plan, &[target], &globs).tier,
                RiskTier::T3
            );
        }
    }

    #[test]
    fn schema_errors_return_422_and_valid_request_is_pinned_and_idempotent() {
        let (repository, expected_sha) = fixture_repository();
        let state = state(repository.clone());
        let app = router(state.clone());

        let invalid = request(
            app.clone(),
            "POST",
            "/requests",
            Some(json!({}).to_string()),
        );
        assert_eq!(invalid.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            invalid.body["errors"]
                .as_array()
                .is_some_and(|errors| !errors.is_empty())
        );

        let body = valid_request().to_string();
        let accepted = request(app.clone(), "POST", "/requests", Some(body.clone()));
        assert_eq!(accepted.status, StatusCode::ACCEPTED);
        assert_eq!(accepted.body["id"], REQUEST_ID);
        assert_eq!(accepted.body["risk_tier"], "T2");
        assert_eq!(accepted.body["invocation_id"], "stub-invocation");
        assert_eq!(
            accepted.body["target_refs"],
            json!([format!("{TARGET_REPO}@{expected_sha}")])
        );
        {
            let record = block_on(state.0.store.find_record(REQUEST_ID))
                .expect("request store available")
                .expect("request is stored");
            assert_eq!(record.risk_tier, RiskTier::T2);
            assert_eq!(record.requester_principal, "operator");
            assert_eq!(record.policy_decision, PolicyDecisionValue::AutoProceed);
            assert!(record.policy_rule.ends_with(policy::POLICY_VERSION));
            assert!(
                record.ticket_digest.starts_with("sha256:") && record.ticket_digest.len() == 71,
                "{}",
                record.ticket_digest
            );
            let invocation = block_on(state.0.store.find_invocation(REQUEST_ID))
                .expect("request store available")
                .expect("invocation is recorded");
            assert_eq!(invocation, "stub-invocation");
        }

        let duplicate = request(app.clone(), "POST", "/requests", Some(body));
        assert_eq!(duplicate.status, StatusCode::ACCEPTED);
        assert_eq!(duplicate.body, accepted.body);

        let status = request(app, "GET", &format!("/requests/{REQUEST_ID}"), None);
        assert_eq!(status.status, StatusCode::OK);
        assert_eq!(status.body["status"], "pending");
        assert_eq!(status.body["risk_tier"], "T2");
        assert!(status.body["evidence_ref"].is_null());

        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// ADR-0014 §S2: under the engine initiator, admission enqueues the
    /// run-state row directly — same key (the request id) and durable body
    /// the Restate ingress carried — alongside the admission record, and
    /// the 202 invocation id is the run-state correlation. A resubmission
    /// converges on the same row and correlation (exactly-once = the
    /// admission write's uniqueness).
    #[test]
    fn engine_admission_enqueues_the_run_row_at_admission() {
        let (repository, expected_sha) = fixture_repository();
        let memory = MemoryStore::new();
        let state = state_with_parts(
            repository.clone(),
            WorkflowInitiator::Engine(EngineInitiator {
                checkout_ref: "mambo".to_owned(),
                context_budget_bytes: 524_288,
            }),
            IntakeStore::Memory(memory.clone()),
        );
        let app = router(state);

        let body = valid_request().to_string();
        let accepted = request(app.clone(), "POST", "/requests", Some(body.clone()));
        assert_eq!(accepted.status, StatusCode::ACCEPTED);
        assert_eq!(
            accepted.body["invocation_id"],
            format!("run-state:{REQUEST_ID}")
        );

        let (workflow, payload) = memory
            .enqueued_run(REQUEST_ID)
            .expect("the run row is enqueued with the admission record");
        assert_eq!(workflow, run_state::WorkflowKind::Plan);
        assert_eq!(payload["request"]["request"]["id"], REQUEST_ID);
        assert_eq!(payload["request"]["checkout_ref"], "mambo");
        assert_eq!(payload["request"]["context_budget_bytes"], 524_288);
        assert_eq!(
            payload["request"]["target_refs"],
            json!([format!("{TARGET_REPO}@{expected_sha}")])
        );
        // The enqueued body carries intake's authoritative overrides, not
        // the requester's claims — exactly what the ingress body carried.
        assert_eq!(payload["request"]["request"]["risk"]["tier"], "T2");
        assert_eq!(
            payload["request"]["request"]["execution_profile"]["plane_requirements"],
            json!(["linux-container"])
        );

        let duplicate = request(app, "POST", "/requests", Some(body));
        assert_eq!(duplicate.status, StatusCode::ACCEPTED);
        assert_eq!(duplicate.body, accepted.body);

        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// N1: admission submits the durable async send itself and the 202 body
    /// carries the Restate invocation id; the send body is exactly the
    /// workflow request the planning endpoint consumes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn admission_initiates_the_workflow_and_surfaces_the_invocation_id() {
        use axum::{Router as MockRouter, extract::Path as MockPath, routing::post as mock_post};

        let received: Arc<std::sync::Mutex<Option<(String, Value)>>> =
            Arc::new(std::sync::Mutex::new(None));
        let sink = received.clone();
        let mock = MockRouter::new().route(
            "/PlanWorkflow/{id}/plan/send",
            mock_post(
                move |MockPath(id): MockPath<String>,
                      axum::Json(body): axum::Json<Value>| async move {
                    *sink.lock().expect("mock sink") = Some((id, body));
                    axum::Json(
                        json!({ "invocationId": "inv_mock123", "status": "Accepted" }),
                    )
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock ingress listener");
        let ingress_url = format!("http://{}", listener.local_addr().expect("mock address"));
        tokio::spawn(async move {
            axum::serve(listener, mock).await.expect("mock ingress");
        });

        let (repository, expected_sha) = fixture_repository();
        let app = router(state_with_initiator(
            repository.clone(),
            WorkflowInitiator::Restate(RestateInitiator {
                ingress_url,
                checkout_ref: "mambo".to_owned(),
                context_budget_bytes: 524_288,
            }),
        ));
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/requests")
                    .header(AUTHORIZATION, "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(valid_request().to_string()))
                    .expect("build HTTP request"),
            )
            .await
            .expect("router response");
        assert_eq!(response.status(), StatusCode::ACCEPTED);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response");
        let body: Value = serde_json::from_slice(&bytes).expect("JSON body");
        assert_eq!(body["invocation_id"], "inv_mock123");

        let (key, workflow_body) = received
            .lock()
            .expect("mock sink")
            .clone()
            .expect("the send reached the ingress before admission completed");
        assert_eq!(key, REQUEST_ID);
        let request = &workflow_body["request"];
        assert_eq!(request["request"]["id"], REQUEST_ID);
        assert_eq!(request["checkout_ref"], "mambo");
        assert_eq!(request["context_budget_bytes"], 524_288);
        // The scheduler-owned plane decision is applied to the dispatched
        // envelope at intake.
        assert_eq!(
            request["request"]["execution_profile"]["plane_requirements"],
            json!(["linux-container"])
        );
        assert_eq!(
            request["target_refs"],
            json!([format!("{TARGET_REPO}@{expected_sha}")])
        );
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// N1 fail-closed: when the ingress is unreachable the send is not
    /// accepted and the response is an upstream failure naming the
    /// initiation failure. Under SALSA-3-12 the durable admission record is
    /// written BEFORE the dispatch attempt, so the failure leaves exactly
    /// the recoverable state: a record with no invocation correlation.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unreachable_ingress_fails_closed_leaving_a_recoverable_record() {
        let (repository, _) = fixture_repository();
        let store = IntakeStore::Memory(MemoryStore::new());
        let state = state_with_parts(repository.clone(), unreachable_initiator(), store);
        let app = router(state.clone());
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/requests")
                    .header(AUTHORIZATION, "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(valid_request().to_string()))
                    .expect("build HTTP request"),
            )
            .await
            .expect("router response");
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response");
        let body: Value = serde_json::from_slice(&bytes).expect("JSON body");
        let error = body["error"].as_str().expect("named initiation error");
        assert!(error.starts_with("workflow initiation failed:"), "{error}");

        // Persistence-before-dispatch: the admission record is durable, the
        // invocation correlation is absent — never the other way around.
        assert!(
            state
                .0
                .store
                .find_record(REQUEST_ID)
                .await
                .expect("request store available")
                .is_some()
        );
        assert!(
            state
                .0
                .store
                .find_invocation(REQUEST_ID)
                .await
                .expect("request store available")
                .is_none()
        );
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-12 fail-closed: when the durable admission write fails, the
    /// request is refused as an internal error (HTTP 500) — not as a
    /// dispatch failure (HTTP 502) — proving no dispatch was ever attempted
    /// against the deliberately unreachable ingress, and nothing is stored.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn record_write_failure_refuses_admission_without_any_dispatch() {
        let (repository, _) = fixture_repository();
        let store = IntakeStore::Memory(MemoryStore::refusing_writes("records volume is gone"));
        let app = router(state_with_parts(
            repository.clone(),
            unreachable_initiator(),
            store,
        ));
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/requests")
                    .header(AUTHORIZATION, "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(valid_request().to_string()))
                    .expect("build HTTP request"),
            )
            .await
            .expect("router response");
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response");
        let body: Value = serde_json::from_slice(&bytes).expect("JSON body");
        assert!(
            body["error"]
                .as_str()
                .is_some_and(|error| error.contains("records volume is gone")),
            "{body}"
        );

        // Refused means invisible: no correlation exists for the id.
        let status = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/requests/{REQUEST_ID}"))
                    .header(AUTHORIZATION, "Bearer secret")
                    .body(Body::empty())
                    .expect("build HTTP request"),
            )
            .await
            .expect("router response");
        assert_eq!(status.status(), StatusCode::NOT_FOUND);
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-12 recovery + restart durability (memory-double semantics;
    /// the Postgres equivalent lives in tests/postgres.rs): a record whose
    /// dispatch failed is healed by an identical re-submission — including
    /// through a recreated process state sharing only the durable store —
    /// and ends with exactly one record and one invocation correlation.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn identical_resubmission_recovers_an_undispatched_record() {
        let (repository, _) = fixture_repository();
        let store = IntakeStore::Memory(MemoryStore::new());
        let body = valid_request().to_string();

        let failed = router(state_with_parts(
            repository.clone(),
            unreachable_initiator(),
            store.clone(),
        ))
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/requests")
                .header(AUTHORIZATION, "Bearer secret")
                .header("content-type", "application/json")
                .body(Body::from(body.clone()))
                .expect("build HTTP request"),
        )
        .await
        .expect("router response");
        assert_eq!(failed.status(), StatusCode::BAD_GATEWAY);

        // A fresh state over the same durable store (process restart): the
        // identical re-submission re-dispatches the same workflow key and
        // records the invocation correlation.
        let recovered_state = state_with_parts(repository.clone(), WorkflowInitiator::Stub, store);
        let recovered = router(recovered_state.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/requests")
                    .header(AUTHORIZATION, "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .expect("build HTTP request"),
            )
            .await
            .expect("router response");
        assert_eq!(recovered.status(), StatusCode::ACCEPTED);
        let bytes = to_bytes(recovered.into_body(), usize::MAX)
            .await
            .expect("read response");
        let response: Value = serde_json::from_slice(&bytes).expect("JSON body");
        assert_eq!(response["id"], REQUEST_ID);
        assert_eq!(response["invocation_id"], "stub-invocation");
        assert_eq!(
            recovered_state
                .0
                .store
                .find_invocation(REQUEST_ID)
                .await
                .expect("request store available")
                .as_deref(),
            Some("stub-invocation")
        );
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-12 duplicate conflict: a request id re-submitted with a
    /// materially different payload is refused with 409 and the immutable
    /// original record keeps answering reads.
    #[test]
    fn conflicting_payload_for_an_admitted_id_is_refused() {
        let (repository, _) = fixture_repository();
        let app = router(state(repository.clone()));

        let accepted = request(
            app.clone(),
            "POST",
            "/requests",
            Some(valid_request().to_string()),
        );
        assert_eq!(accepted.status, StatusCode::ACCEPTED);

        let mut conflicting = valid_request();
        conflicting["purpose"] = json!("Entirely different work");
        let refused = request(
            app.clone(),
            "POST",
            "/requests",
            Some(conflicting.to_string()),
        );
        assert_eq!(refused.status, StatusCode::CONFLICT);
        assert!(
            refused.body["error"]
                .as_str()
                .is_some_and(|error| error.contains("different payload")),
            "{}",
            refused.body
        );

        // The original admission is untouched.
        let status = request(app, "GET", &format!("/requests/{REQUEST_ID}"), None);
        assert_eq!(status.status, StatusCode::OK);
        assert_eq!(status.body["risk_tier"], "T2");
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// Spawns a mock Restate ingress capturing each `(workflow key, raw
    /// send body)` so dispatch absence and dispatch bytes are directly
    /// observable.
    async fn mock_ingress() -> (String, Arc<std::sync::Mutex<Option<(String, String)>>>) {
        use axum::{Router as MockRouter, extract::Path as MockPath, routing::post as mock_post};
        let received: Arc<std::sync::Mutex<Option<(String, String)>>> =
            Arc::new(std::sync::Mutex::new(None));
        let sink = received.clone();
        let mock = MockRouter::new().route(
            "/PlanWorkflow/{id}/plan/send",
            mock_post(
                move |MockPath(id): MockPath<String>, body: String| async move {
                    *sink.lock().expect("mock sink") = Some((id, body));
                    axum::Json(json!({ "invocationId": "inv_mock123", "status": "Accepted" }))
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock ingress listener");
        let url = format!("http://{}", listener.local_addr().expect("mock address"));
        tokio::spawn(async move {
            axum::serve(listener, mock).await.expect("mock ingress");
        });
        (url, received)
    }

    async fn post_request(
        app: axum::Router,
        body: String,
    ) -> (StatusCode, Value, axum::body::Bytes) {
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/requests")
                    .header(AUTHORIZATION, "Bearer secret")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .expect("build HTTP request"),
            )
            .await
            .expect("router response");
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response");
        let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, value, bytes)
    }

    /// SALSA-3-11: a malformed plan ticket is refused with the complete
    /// structured violation list — every violation, all six fields, in the
    /// lint library's deterministic order — and provably before every side
    /// effect: no durable record, no invocation correlation, and an empty
    /// ingress dispatch sink.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn malformed_plan_ticket_is_refused_with_every_violation_and_no_side_effects() {
        let (ingress_url, received) = mock_ingress().await;
        let (repository, _) = fixture_repository();
        let state = state_with_parts(
            repository.clone(),
            WorkflowInitiator::Restate(RestateInitiator {
                ingress_url,
                checkout_ref: "mambo".to_owned(),
                context_budget_bytes: 524_288,
            }),
            IntakeStore::Memory(MemoryStore::new()),
        );
        let app = router(state.clone());
        let (status, body, _) =
            post_request(app, plan_request("docs/tickets/broken.md").to_string()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body["kind"], "ticket_lint");

        // Parity oracle: the refusal carries exactly what the lint library
        // reports for the committed content, in library order, with the
        // declared ticket path as every violation's file label.
        let expected: Vec<Value> = ticket_lint::lint_ticket(&broken_ticket())
            .iter()
            .map(|violation| {
                json!({
                    "path": "docs/tickets/broken.md",
                    "line": violation.line,
                    "column": violation.column,
                    "rule": violation.rule,
                    "message": violation.message,
                    "remedy": violation.remedy,
                })
            })
            .collect();
        assert!(expected.len() >= 2, "fixture must break several rules");
        assert_eq!(body["violations"], json!(expected));
        let rules: Vec<&str> = body["violations"]
            .as_array()
            .expect("violations array")
            .iter()
            .map(|violation| violation["rule"].as_str().expect("rule string"))
            .collect();
        assert_eq!(rules, ["TKT008", "TKT009"]);
        for violation in body["violations"].as_array().expect("violations array") {
            for field in ["path", "rule", "message", "remedy"] {
                assert!(
                    violation[field]
                        .as_str()
                        .is_some_and(|value| !value.is_empty()),
                    "{field} must be a non-empty string: {violation}"
                );
            }
            for field in ["line", "column"] {
                assert!(
                    violation[field].as_u64().is_some_and(|value| value >= 1),
                    "{field} must be a 1-based number: {violation}"
                );
            }
        }

        // Fail-closed and side-effect-bounded: nothing durable, nothing
        // dispatched.
        assert!(
            state
                .0
                .store
                .find_record(REQUEST_ID)
                .await
                .expect("request store available")
                .is_none()
        );
        assert!(
            state
                .0
                .store
                .find_invocation(REQUEST_ID)
                .await
                .expect("request store available")
                .is_none()
        );
        assert!(received.lock().expect("mock sink").is_none());
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-11 accepted-path regression: a conforming plan ticket is
    /// admitted with byte-identical response and workflow-send payloads —
    /// the pre-lint shapes, fixed here as explicit byte oracles.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn conforming_plan_ticket_keeps_the_exact_response_and_dispatch_bytes() {
        let (ingress_url, received) = mock_ingress().await;
        let (repository, sha) = fixture_repository();
        let state = state_with_parts(
            repository.clone(),
            WorkflowInitiator::Restate(RestateInitiator {
                ingress_url,
                checkout_ref: "mambo".to_owned(),
                context_budget_bytes: 524_288,
            }),
            IntakeStore::Memory(MemoryStore::new()),
        );
        let envelope = plan_request("docs/tickets/ok.md");
        let (status, _, bytes) = post_request(router(state), envelope.to_string()).await;
        assert_eq!(status, StatusCode::ACCEPTED);

        // Fixed accepted-response byte oracle (pre-lint field order).
        let expected_response = format!(
            "{{\"id\":\"{REQUEST_ID}\",\"status\":\"pending\",\"risk_tier\":\"T0\",\
             \"target_refs\":[\"{TARGET_REPO}@{sha}\"],\"invocation_id\":\"inv_mock123\"}}"
        );
        assert_eq!(
            String::from_utf8(bytes.to_vec()).expect("utf8 body"),
            expected_response
        );

        // Fixed workflow-send byte oracle: the canonical serialization of
        // the submitted envelope plus the two documented intake mutations
        // (classified tier authority, plane override), wrapped in the send
        // structure — independent of the implementation's own output.
        let mut dispatched = envelope;
        dispatched["execution_profile"]["plane_requirements"] = json!(["linux-container"]);
        let expected_send = serde_json::to_string(&json!({
            "request": {
                "request": dispatched,
                "target_refs": [format!("{TARGET_REPO}@{sha}")],
                "checkout_ref": "mambo",
                "context_budget_bytes": 524_288,
            }
        }))
        .expect("serialize expected send");
        let (key, send_body) = received
            .lock()
            .expect("mock sink")
            .clone()
            .expect("the conforming plan was dispatched");
        assert_eq!(key, REQUEST_ID);
        assert_eq!(send_body, expected_send);
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// MAMBO-6-08: a plan whose new-phase ticket lacks the Live seams
    /// section is refused with the existing `ticket_lint` payload shape,
    /// carrying exactly the TKT012 violation the lint library reports.
    #[test]
    fn plan_ticket_without_live_seams_is_refused_with_tkt012() {
        let (repository, _) = fixture_repository();
        let app = router(state(repository.clone()));
        let refused = request(
            app,
            "POST",
            "/requests",
            Some(plan_request("docs/tickets/no-live-seams.md").to_string()),
        );
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(refused.body["kind"], "ticket_lint");
        let expected: Vec<Value> = ticket_lint::lint_ticket(&no_live_seams_ticket())
            .iter()
            .map(|violation| {
                json!({
                    "path": "docs/tickets/no-live-seams.md",
                    "line": violation.line,
                    "column": violation.column,
                    "rule": violation.rule,
                    "message": violation.message,
                    "remedy": violation.remedy,
                })
            })
            .collect();
        assert_eq!(expected.len(), 1, "fixture must break exactly TKT012");
        assert_eq!(expected[0]["rule"], "TKT012");
        assert_eq!(refused.body["violations"], json!(expected));
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// MAMBO-6-09: a plan whose new-phase ticket carries an unsourced
    /// enforced limit (the gap #99 `$5.00` session ceiling) is refused
    /// with the existing `ticket_lint` payload shape, carrying exactly
    /// the TKT013 violation the lint library reports.
    #[test]
    fn plan_ticket_with_unsourced_limit_is_refused_with_tkt013() {
        let (repository, _) = fixture_repository();
        let app = router(state(repository.clone()));
        let refused = request(
            app,
            "POST",
            "/requests",
            Some(plan_request("docs/tickets/unsourced-limit.md").to_string()),
        );
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(refused.body["kind"], "ticket_lint");
        let expected: Vec<Value> = ticket_lint::lint_ticket(&unsourced_limit_ticket())
            .iter()
            .map(|violation| {
                json!({
                    "path": "docs/tickets/unsourced-limit.md",
                    "line": violation.line,
                    "column": violation.column,
                    "rule": violation.rule,
                    "message": violation.message,
                    "remedy": violation.remedy,
                })
            })
            .collect();
        assert_eq!(expected.len(), 1, "fixture must break exactly TKT013");
        assert_eq!(expected[0]["rule"], "TKT013");
        assert_eq!(refused.body["violations"], json!(expected));
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-11 request-type isolation: the same malformed ticket path is
    /// admitted as `implement` (never linted) and refused as `plan`.
    #[test]
    fn implement_requests_are_not_linted_but_plans_are() {
        let (repository, _) = fixture_repository();
        let app = router(state(repository.clone()));

        let mut implement = valid_request();
        implement["targets"][0]["paths"] = json!(["docs/tickets/broken.md"]);
        let accepted = request(
            app.clone(),
            "POST",
            "/requests",
            Some(implement.to_string()),
        );
        assert_eq!(accepted.status, StatusCode::ACCEPTED);

        let mut plan = plan_request("docs/tickets/broken.md");
        plan["id"] = json!(SECOND_REQUEST_ID);
        let refused = request(app, "POST", "/requests", Some(plan.to_string()));
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(refused.body["kind"], "ticket_lint");
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-21: a successful plan admission persists exactly the
    /// canonical ticket path the lint resolved (`targets[0].paths[0]`) in
    /// the durable record; non-plan admissions persist no path at all.
    #[test]
    fn plan_admissions_record_the_declared_ticket_path_and_others_record_none() {
        let (repository, _) = fixture_repository();
        let store = IntakeStore::Memory(MemoryStore::new());
        let app = router(state_with_parts(
            repository.clone(),
            WorkflowInitiator::Stub,
            store.clone(),
        ));

        let admitted = request(
            app.clone(),
            "POST",
            "/requests",
            Some(plan_request("docs/tickets/ok.md").to_string()),
        );
        assert_eq!(admitted.status, StatusCode::ACCEPTED);
        let record = block_on(store.find_record(REQUEST_ID))
            .expect("request store available")
            .expect("admitted plan record");
        assert_eq!(
            record.declared_ticket_path,
            Some("docs/tickets/ok.md".to_owned())
        );

        let mut implement = valid_request();
        implement["id"] = json!(SECOND_REQUEST_ID);
        let accepted = request(app, "POST", "/requests", Some(implement.to_string()));
        assert_eq!(accepted.status, StatusCode::ACCEPTED);
        let record = block_on(store.find_record(SECOND_REQUEST_ID))
            .expect("request store available")
            .expect("admitted implement record");
        assert_eq!(record.declared_ticket_path, None);
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-11 duplicate ordering: an already-admitted plan resubmission
    /// is answered by the durable duplicate lookup BEFORE pinning and
    /// linting — proven by resubmitting through a state with no local
    /// checkouts at all, where any pin or lint attempt would refuse.
    #[test]
    fn admitted_duplicates_are_resolved_before_pinning_and_linting() {
        let (repository, _) = fixture_repository();
        let store = IntakeStore::Memory(MemoryStore::new());
        let body = plan_request("docs/tickets/ok.md").to_string();
        let first = request(
            router(state_with_parts(
                repository.clone(),
                WorkflowInitiator::Stub,
                store.clone(),
            )),
            "POST",
            "/requests",
            Some(body.clone()),
        );
        assert_eq!(first.status, StatusCode::ACCEPTED);

        let bare = IntakeState::new("secret", HashMap::new(), WorkflowInitiator::Stub, store)
            .expect("valid intake state");
        let duplicate = request(router(bare), "POST", "/requests", Some(body));
        assert_eq!(duplicate.status, StatusCode::ACCEPTED);
        assert_eq!(duplicate.body, first.body);
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-11 target-content classification: missing path, invalid
    /// UTF-8, non-blob object, and an absent declared ticket path are all
    /// singular-error HTTP 422 refusals (never fabricated lint violations)
    /// with no record and no dispatch.
    #[test]
    fn unreadable_ticket_content_is_refused_as_singular_422_with_no_side_effects() {
        let (repository, _) = fixture_repository();
        let state = state_with_parts(
            repository.clone(),
            WorkflowInitiator::Stub,
            IntakeStore::Memory(MemoryStore::new()),
        );
        let app = router(state.clone());
        let cases = [
            ("docs/absent.md", "does not exist"),
            ("docs/tickets/binary.md", "not valid UTF-8"),
            ("docs/tickets", "not a regular file"),
        ];
        for (path, fragment) in cases {
            let refused = request(
                app.clone(),
                "POST",
                "/requests",
                Some(plan_request(path).to_string()),
            );
            assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY, "{path}");
            let error = refused.body["error"].as_str().expect("singular error");
            assert!(error.contains(fragment), "{path}: {error}");
            assert!(
                refused.body.get("kind").is_none(),
                "{path}: must not be a lint refusal"
            );
        }

        // A plan that declares no paths has no ticket to lint: fail closed.
        let mut no_paths = plan_request("docs/tickets/ok.md");
        no_paths["targets"][0]
            .as_object_mut()
            .expect("target object")
            .remove("paths");
        let refused = request(app, "POST", "/requests", Some(no_paths.to_string()));
        assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            refused.body["error"]
                .as_str()
                .expect("singular error")
                .contains("no ticket path")
        );

        assert!(
            block_on(state.0.store.find_record(REQUEST_ID))
                .expect("request store available")
                .is_none()
        );
        assert!(
            block_on(state.0.store.find_invocation(REQUEST_ID))
                .expect("request store available")
                .is_none()
        );
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    #[test]
    fn bearer_token_is_required_and_openapi_has_only_the_two_endpoints() {
        let (repository, _) = fixture_repository();
        let app = router(state(repository.clone()));
        let unauthorized = block_on(
            app.oneshot(
                Request::builder()
                    .uri("/requests")
                    .method("POST")
                    .body(Body::from("{}"))
                    .expect("build request"),
            ),
        )
        .expect("router response");
        assert_eq!(unauthorized.status(), StatusCode::UNAUTHORIZED);

        let document = openapi_document();
        let paths = document.paths.paths.keys().cloned().collect::<Vec<_>>();
        assert_eq!(paths, ["/requests", "/requests/{id}"]);
        assert_eq!(document.info.version, REQUEST_SCHEMA_VERSION);
        let document = serde_json::to_value(document).expect("serialize OpenAPI document");
        assert!(document["paths"]["/requests"]["post"]["requestBody"].is_object());
        assert!(document["paths"]["/requests/{id}"]["get"]["responses"]["200"].is_object());
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    // --- SALSA-3-34: program (epic) admission -------------------------

    /// A schema-valid `program-request.v0` envelope whose epic is the
    /// committed fixture brief.
    fn program_request() -> Value {
        json!({
            "schema_version": "program-request.v0",
            "id": REQUEST_ID,
            "created_at": "2026-12-02T12:00:00Z",
            "type": "program",
            "requester": {"principal": "operator", "kind": "human"},
            "purpose": "Produce a PRD for the test epic",
            "targets": [{
                "repo": TARGET_REPO,
                "ref": "HEAD",
                "paths": ["docs/epics/epic.md"]
            }],
            "outcome": "A ratified PRD",
            "risk": {"tier": "T0", "reversibility": "reversible"},
            "authority": {"max_credential_ttl_seconds": 300},
            "budgets": {"wall_time_seconds": 3600, "cost_usd": 40.0},
            "execution_profile": {"plane_requirements": ["macos"]},
            "rollout_profile": "plan-only"
        })
    }

    /// Spawns a mock Restate ingress for the program workflow, capturing
    /// each `(workflow key, send body)`.
    async fn program_mock_ingress() -> (String, Arc<std::sync::Mutex<Option<(String, Value)>>>) {
        use axum::{Router as MockRouter, extract::Path as MockPath, routing::post as mock_post};
        let received: Arc<std::sync::Mutex<Option<(String, Value)>>> =
            Arc::new(std::sync::Mutex::new(None));
        let sink = received.clone();
        let mock = MockRouter::new().route(
            "/ProgramWorkflow/{id}/run/send",
            mock_post(
                move |MockPath(id): MockPath<String>,
                      axum::Json(body): axum::Json<Value>| async move {
                    *sink.lock().expect("mock sink") = Some((id, body));
                    axum::Json(json!({ "invocationId": "inv_prog123", "status": "Accepted" }))
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("mock ingress listener");
        let url = format!("http://{}", listener.local_addr().expect("mock address"));
        tokio::spawn(async move {
            axum::serve(listener, mock).await.expect("mock ingress");
        });
        (url, received)
    }

    /// SALSA-3-34 AC2: a valid epic submission is admitted (202 with the
    /// invocation id) and dispatches the durable program workflow send with
    /// the pinned targets, the scheduler-owned plane decision, and a null
    /// rejection note (first run).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn program_admission_initiates_the_program_workflow() {
        let (ingress_url, received) = program_mock_ingress().await;
        let (repository, expected_sha) = fixture_repository();
        let state = state_with_parts(
            repository.clone(),
            WorkflowInitiator::Restate(RestateInitiator {
                ingress_url,
                checkout_ref: "mambo".to_owned(),
                context_budget_bytes: 524_288,
            }),
            IntakeStore::Memory(MemoryStore::new()),
        );
        let app = router(state.clone());
        let (status, body, _) = post_request(app, program_request().to_string()).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert_eq!(body["invocation_id"], "inv_prog123");
        assert_eq!(body["risk_tier"], "T0");

        let (key, workflow_body) = received
            .lock()
            .expect("mock sink")
            .clone()
            .expect("the program send reached the ingress before admission completed");
        assert_eq!(key, REQUEST_ID);
        let request = &workflow_body["request"];
        assert_eq!(request["request"]["id"], REQUEST_ID);
        assert_eq!(request["request"]["schema_version"], "program-request.v0");
        assert_eq!(request["request"]["type"], "program");
        assert_eq!(request["checkout_ref"], "mambo");
        assert_eq!(request["context_budget_bytes"], 524_288);
        assert!(request["rejection_note"].is_null());
        assert_eq!(
            request["request"]["execution_profile"]["plane_requirements"],
            json!(["linux-container"])
        );
        assert_eq!(
            request["target_refs"],
            json!([format!("{TARGET_REPO}@{expected_sha}")])
        );
        // The durable admission record carries the declared epic path —
        // the program run's identity in every downstream read model.
        let record = state
            .0
            .store
            .find_record(REQUEST_ID)
            .await
            .expect("request store available")
            .expect("admission record persisted");
        assert_eq!(
            record.declared_ticket_path,
            Some("docs/epics/epic.md".to_owned())
        );
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-34: resubmitting the identical epic envelope is idempotent
    /// (202 with the stored correlation); a conflicting payload under the
    /// same id is refused with 409 before any dispatch.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn program_resubmission_is_idempotent_and_conflicts_are_refused() {
        let (repository, _) = fixture_repository();
        let state = state(repository.clone());
        let app = router(state.clone());
        let (status, body, _) = post_request(app.clone(), program_request().to_string()).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");

        let (status, body, _) = post_request(app.clone(), program_request().to_string()).await;
        assert_eq!(
            status,
            StatusCode::ACCEPTED,
            "identical resubmission: {body}"
        );
        assert_eq!(body["invocation_id"], "stub-invocation");

        let mut conflicting = program_request();
        conflicting["purpose"] = json!("A different purpose entirely");
        let (status, _, _) = post_request(app, conflicting.to_string()).await;
        assert_eq!(status, StatusCode::CONFLICT);
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// SALSA-3-34: an epic declaring a locked path classifies T3 and the
    /// rule carries the program-specific label.
    #[test]
    fn program_classifier_relabels_rules_and_fails_closed() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let globs = load_locked_globs(&repo_root).expect("read locked files");
        let locked = RequestTarget {
            repo: TARGET_REPO.to_owned(),
            git_ref: "HEAD".to_owned(),
            paths: Some(vec!["docs/policies/risk-tiers.md".to_owned()]),
        };
        let classification = super::classify_program_request(&[locked], &globs);
        assert_eq!(classification.tier, RiskTier::T3);
        assert!(
            classification.rule.starts_with("intake.program."),
            "{}",
            classification.rule
        );
        // Missing paths fail closed to T3, exactly like plan requests.
        let missing = RequestTarget {
            repo: TARGET_REPO.to_owned(),
            git_ref: "HEAD".to_owned(),
            paths: None,
        };
        assert_eq!(
            super::classify_program_request(&[missing], &globs).tier,
            RiskTier::T3
        );
    }

    /// SALSA-3-34 fail-closed: a schema-invalid program envelope is refused
    /// (422) and an unreadable epic path is refused before anything durable
    /// happens.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn program_schema_violations_and_unreadable_epics_are_refused() {
        let (repository, _) = fixture_repository();
        let state = state(repository.clone());
        let app = router(state.clone());

        let mut invalid = program_request();
        invalid.as_object_mut().expect("object").remove("outcome");
        let (status, _, _) = post_request(app.clone(), invalid.to_string()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        let mut missing_epic = program_request();
        missing_epic["targets"][0]["paths"] = json!(["docs/epics/absent.md"]);
        let (status, _, _) = post_request(app, missing_epic.to_string()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

        assert!(
            state
                .0
                .store
                .find_record(REQUEST_ID)
                .await
                .expect("request store available")
                .is_none()
        );
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    use std::collections::HashMap;
}
