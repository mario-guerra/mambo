//! Authenticated HTTP intake for versioned SALSA request envelopes.

use std::{
    collections::HashMap,
    env, fs, io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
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
use chrono::Utc;
use contracts::{
    ExecutionPlane, PolicyDecision, PolicyDecisionValue, REQUEST_SCHEMA_VERSION, RequestEnvelope,
    RequestTarget, RequestType, RiskTier,
};
use jsonschema::Validator;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use utoipa::{OpenApi, ToSchema};

const REQUEST_SCHEMA: &str =
    include_str!("../../../contracts/schemas/request-envelope.v0.schema.json");

/// Harness-derived default for the pinned checkout reference (N1).
pub const DEFAULT_CHECKOUT_REF: &str = "salsa";
/// Harness-derived default for the planning context map budget (N1).
pub const DEFAULT_CONTEXT_BUDGET_BYTES: usize = 524_288;

/// How an admitted request's plan workflow is initiated (SALSA-2-12 N1).
#[derive(Clone)]
pub enum WorkflowInitiator {
    /// Test-only: admits without contacting Restate and reports a fixed
    /// invocation id. Production configuration never constructs this.
    Stub,
    /// Durable async send to the Restate ingress; admission fails closed
    /// when the send is not accepted.
    Restate(RestateInitiator),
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
    locked_globs: Vec<String>,
    local_repositories: HashMap<String, PathBuf>,
    initiator: WorkflowInitiator,
    http: reqwest::Client,
    requests: Mutex<HashMap<String, StoredRequest>>,
}

#[derive(Clone)]
struct StoredRequest {
    envelope: RequestEnvelope,
    status: WorkflowStatus,
    target_refs: Vec<String>,
    decisions: Vec<PolicyDecision>,
    invocation_id: String,
    evidence_ref: Option<String>,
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
    /// The Restate send was not accepted: the request is NOT admitted (N1,
    /// fail-closed) and the body names the initiation failure.
    Initiation(String),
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
            Self::UnresolvableTarget(error) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": error })),
            )
                .into_response(),
            Self::Initiation(error) => (
                StatusCode::BAD_GATEWAY,
                Json(json!({ "error": format!("workflow initiation failed: {error}") })),
            )
                .into_response(),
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
    ) -> Result<Self, IntakeError> {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        Self::with_trusted_root(operator_token, local_repositories, initiator, &repo_root)
    }

    /// Loads `.lockedfiles` from an explicit trusted repository/config root
    /// (required where the compile-time workspace path does not exist, such
    /// as inside the composed container).
    pub fn with_trusted_root(
        operator_token: impl Into<String>,
        local_repositories: HashMap<String, PathBuf>,
        initiator: WorkflowInitiator,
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
        let locked_globs = load_locked_globs(trusted_root)
            .map_err(|error| IntakeError::LockedFiles(error.to_string()))?;
        let http = reqwest::Client::builder()
            .build()
            .map_err(|error| IntakeError::Environment(error.to_string()))?;

        Ok(Self(Arc::new(IntakeInner {
            operator_token,
            validator,
            locked_globs,
            local_repositories,
            initiator,
            http,
            requests: Mutex::new(HashMap::new()),
        })))
    }

    /// Builds the production state from the environment: bearer token from
    /// `SALSA_OPERATOR_TOKEN`, Restate ingress from `SALSA_RESTATE_INGRESS_URL`
    /// (required, fail-closed), workflow inputs from `SALSA_CHECKOUT_REF` and
    /// `SALSA_CONTEXT_BUDGET_BYTES` (harness-value defaults), and the trusted
    /// `.lockedfiles` root from `SALSA_CONFIG_ROOT` when set.
    pub fn from_env(local_repositories: HashMap<String, PathBuf>) -> Result<Self, IntakeError> {
        let token = env::var("SALSA_OPERATOR_TOKEN")
            .map_err(|_| IntakeError::Environment("SALSA_OPERATOR_TOKEN must be set".to_owned()))?;
        let ingress_url = env::var("SALSA_RESTATE_INGRESS_URL").map_err(|_| {
            IntakeError::Environment("SALSA_RESTATE_INGRESS_URL must be set".to_owned())
        })?;
        let checkout_ref =
            env::var("SALSA_CHECKOUT_REF").unwrap_or_else(|_| DEFAULT_CHECKOUT_REF.to_owned());
        let context_budget_bytes = match env::var("SALSA_CONTEXT_BUDGET_BYTES") {
            Ok(value) => value.parse().map_err(|_| {
                IntakeError::Environment(
                    "SALSA_CONTEXT_BUDGET_BYTES must be a positive integer".to_owned(),
                )
            })?,
            Err(_) => DEFAULT_CONTEXT_BUDGET_BYTES,
        };
        let initiator = WorkflowInitiator::Restate(RestateInitiator {
            ingress_url,
            checkout_ref,
            context_budget_bytes,
        });
        match env::var("SALSA_CONFIG_ROOT") {
            Ok(root) => {
                Self::with_trusted_root(token, local_repositories, initiator, Path::new(&root))
            }
            Err(_) => Self::new(token, local_repositories, initiator),
        }
    }

    async fn submit(&self, value: Value) -> Result<SubmissionResponse, ApiError> {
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
        // Idempotency for the common case: an already-admitted request id
        // returns the stored response. The workflow itself is keyed by the
        // request id inside Restate, so a lost store (process restart) simply
        // surfaces Restate's own idempotent response below.
        {
            let requests = self
                .0
                .requests
                .lock()
                .map_err(|_| ApiError::Internal("request store is unavailable".to_owned()))?;
            if let Some(existing) = requests.get(&id) {
                return Ok(submission_response(existing));
            }
        }

        let classification =
            classify_request(request.request_type, &request.targets, &self.0.locked_globs);
        let tier = classification.tier;
        request.risk.tier = tier;

        // P1 schedules stages on linux-container; keep the requester envelope typed
        // while applying the scheduler-owned plane decision at intake.
        request.execution_profile.plane_requirements = vec![ExecutionPlane::LinuxContainer];

        let decisions = vec![PolicyDecision {
            decision: if tier == RiskTier::T3 {
                PolicyDecisionValue::HumanApprovalRequired
            } else {
                PolicyDecisionValue::AutoProceed
            },
            rule: format!("{}@{}", classification.rule, policy::POLICY_VERSION),
            at: Utc::now(),
        }];
        let target_refs = pin_targets(&request.targets, &self.0.local_repositories)?;
        // N1 atomicity, fail-closed: the durable async send must be accepted
        // by Restate before the request is admitted; otherwise nothing is
        // stored and the caller receives the named initiation failure.
        let invocation_id = self.initiate_workflow(&id, &request, &target_refs).await?;
        let stored = StoredRequest {
            envelope: request,
            status: WorkflowStatus::Pending,
            target_refs,
            decisions,
            invocation_id,
            evidence_ref: None,
        };
        let response = submission_response(&stored);
        let mut requests = self
            .0
            .requests
            .lock()
            .map_err(|_| ApiError::Internal("request store is unavailable".to_owned()))?;
        // A concurrent duplicate may have admitted first; Restate keyed both
        // sends to one workflow, so surfacing the earlier record is identical.
        if let Some(existing) = requests.get(&id) {
            return Ok(submission_response(existing));
        }
        requests.insert(id, stored);
        Ok(response)
    }

    /// Submits the plan workflow invocation with the durable async send form
    /// (`POST {ingress}/PlanWorkflow/{request_id}/plan/send`). Restate keys
    /// the workflow by the request id: a repeated send does not start a
    /// second workflow and its idempotent response is surfaced verbatim.
    async fn initiate_workflow(
        &self,
        request_id: &str,
        envelope: &RequestEnvelope,
        target_refs: &[String],
    ) -> Result<String, ApiError> {
        let initiator = match &self.0.initiator {
            WorkflowInitiator::Stub => return Ok("stub-invocation".to_owned()),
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
        let response = self
            .0
            .http
            .post(url)
            .json(&body)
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

    fn get(&self, id: &str) -> Result<Option<RequestStatusResponse>, ApiError> {
        let requests = self
            .0
            .requests
            .lock()
            .map_err(|_| ApiError::Internal("request store is unavailable".to_owned()))?;
        Ok(requests
            .get(&id.to_ascii_lowercase())
            .map(|request| RequestStatusResponse {
                id: id.to_ascii_lowercase(),
                status: status_text(request.status).to_owned(),
                risk_tier: request.envelope.risk.tier.as_str().to_owned(),
                target_refs: request.target_refs.clone(),
                evidence_ref: request.evidence_ref.clone(),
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
        (status = 422, description = "Request schema validation failed", body = SchemaErrors),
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
    document.info.title = "SALSA Intake API".to_owned();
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

fn submission_response(request: &StoredRequest) -> SubmissionResponse {
    let _first_policy_decision = request.decisions.first();
    SubmissionResponse {
        id: request.envelope.id.to_string(),
        status: status_text(request.status).to_owned(),
        risk_tier: request.envelope.risk.tier.as_str().to_owned(),
        target_refs: request.target_refs.clone(),
        invocation_id: request.invocation_id.clone(),
    }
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
        ExecutionPlane, PolicyDecisionValue, REQUEST_SCHEMA_VERSION, RequestTarget, RequestType,
        RiskTier,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::{
        IntakeState, RestateInitiator, WorkflowInitiator, classify_request, load_locked_globs,
        openapi_document, router,
    };

    const REQUEST_ID: &str = "018f47a1-7b6c-7abc-8def-0123456789ab";
    const TARGET_REPO: &str = "example/service";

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

    fn fixture_repository() -> (PathBuf, String) {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("salsa-intake-git-{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create fixture repo");
        run_git(&path, ["init", "-q"]);
        run_git(&path, ["config", "user.name", "Intake Test"]);
        run_git(
            &path,
            ["config", "user.email", "intake-test@example.invalid"],
        );
        std::fs::create_dir_all(path.join("src")).expect("create source directory");
        std::fs::write(path.join("src/main.rs"), "fn main() {}\n").expect("write fixture");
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
        IntakeState::new(
            "secret",
            HashMap::from([(TARGET_REPO.to_owned(), repository)]),
            initiator,
        )
        .expect("valid intake state")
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
            let requests = state.0.requests.lock().expect("request store available");
            let stored = requests.get(REQUEST_ID).expect("request is stored");
            assert_eq!(
                stored.envelope.execution_profile.plane_requirements,
                [ExecutionPlane::LinuxContainer]
            );
            assert_eq!(stored.decisions.len(), 1);
            assert_eq!(
                stored.decisions[0].decision,
                PolicyDecisionValue::AutoProceed
            );
            assert!(stored.decisions[0].rule.ends_with(policy::POLICY_VERSION));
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
                checkout_ref: "salsa".to_owned(),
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
        assert_eq!(request["checkout_ref"], "salsa");
        assert_eq!(request["context_budget_bytes"], 524_288);
        assert_eq!(
            request["target_refs"],
            json!([format!("{TARGET_REPO}@{expected_sha}")])
        );
        std::fs::remove_dir_all(repository).expect("remove fixture repo");
    }

    /// N1 fail-closed: when the ingress is unreachable the send is not
    /// accepted, the response is an upstream failure naming the initiation
    /// failure, and the request is NOT admitted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unreachable_ingress_fails_closed_without_admitting() {
        // Bind-and-drop reserves a loopback port with nothing listening.
        let unreachable = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("probe listener");
            format!("http://{}", listener.local_addr().expect("probe port"))
        };
        let (repository, _) = fixture_repository();
        let app = router(state_with_initiator(
            repository.clone(),
            WorkflowInitiator::Restate(RestateInitiator {
                ingress_url: unreachable,
                checkout_ref: "salsa".to_owned(),
                context_budget_bytes: 524_288,
            }),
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
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("read response");
        let body: Value = serde_json::from_slice(&bytes).expect("JSON body");
        let error = body["error"].as_str().expect("named initiation error");
        assert!(error.starts_with("workflow initiation failed:"), "{error}");

        // Fail-closed: nothing was half-admitted.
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

    use std::collections::HashMap;
}
