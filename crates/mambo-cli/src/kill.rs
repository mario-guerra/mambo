//! `mambo kill` — the operator kill switch (SALSA-3-03, audit row 1.6).
//!
//! Kills one request (or, with `--all --yes`, every request with a
//! non-terminal invocation): fences its durable Restate invocation(s)
//! through the admin API's probe-verified `PATCH /invocations/{id}/cancel`
//! surface, best-effort stops every live sandbox container labeled with the
//! request id, and appends one terminal `evidence-envelope.v2` record
//! (`outcome.status: "abandoned"`) carrying the operator approval and one
//! compensation entry per fenced invocation and per attempted container
//! stop.
//!
//! Discovery and correlation never consult intake's in-memory state:
//! Restate itself is the durable invocation store (`POST /query` over
//! `sys_invocation`; `target_service_key` equals the request UUID for the
//! `PlanWorkflow`/`ExecutionWorkflow` roots), and the request envelope is
//! reconstructed from the CAS where `intake-classify` persisted it. A known
//! durable request whose query returns zero correlated invocations is a
//! fail-closed correlation error, never "terminal".

use std::{
    collections::BTreeSet,
    io::Read,
    process::{ExitCode, Stdio},
    time::{Duration, Instant},
};

use chrono::{DateTime, Utc};
use contracts::{
    CompensationRecord, CompensationResult, EVIDENCE_SCHEMA_VERSION_V2, Economics,
    EvidenceApprovalV1, EvidenceEnvelopeV2, EvidenceOutcomeV2, EvidenceRequestTypeV1,
    ExceptionKind, OutcomeStatus, PolicyDecision, PolicyDecisionValue, PolicyException,
    PolicyRecord, Provenance, REQUEST_SCHEMA_VERSION, RequestEnvelope, RequestType,
};
use evidence::EvidenceStore;
use identity::Action;
use model_gateway::{DailySpendLedger, PostgresDailySpendLedger};
use orchestration::execution::ExecutionRequest;
use serde_json::Value;
use uuid::Uuid;

use crate::{DATABASE_URL_ENV, NOT_FOUND_EXIT_CODE, identity_check::load_repository_policy};

/// The operator principal variable `mambo plan` already uses for
/// `requester.principal`; the kill approval is recorded under the same
/// resolved identity.
const OPERATOR_PRINCIPAL_ENV: &str = "MAMBO_OPERATOR_PRINCIPAL";
/// Restate admin API base; `infra/compose/docker-compose.yml` binds the
/// pinned `restatedev/restate:1.8.1` admin port host-side at 127.0.0.1:9070.
pub(crate) const RESTATE_ADMIN_URL_ENV: &str = "MAMBO_RESTATE_ADMIN_URL";
pub(crate) const DEFAULT_RESTATE_ADMIN_URL: &str = "http://127.0.0.1:9070";
/// Bounded admin-API timeout (existing CLI HTTP use sets explicit bounds;
/// every admin call is small and local).
const ADMIN_HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// Bounded Docker subprocess deadline; expired children are killed and
/// reaped, mirroring the sandbox crate's deadline supervision.
const DOCKER_TIMEOUT: Duration = Duration::from_secs(30);
/// The sole terminal `sys_invocation.status` value observed on the pinned
/// Restate 1.8.1 stack; every other status is fence-eligible (fail-safe).
const TERMINAL_INVOCATION_STATUS: &str = "completed";
/// Evidence approval gate for the kill record (architect ruling).
const OPERATOR_KILL_GATE: &str = "operator-kill";
/// Request-identity Docker label emitted by `sandbox::names::StageIdentity`
/// (`crates/sandbox/src/names.rs:36`); consumed here as a documented
/// literal because a `sandbox` dependency edge would rewrite `Cargo.lock`,
/// which SALSA-3-03 freezes. Pinned by tests on both sides.
const REQUEST_ID_LABEL: &str = "mambo.request_id";
/// Stage-identity Docker label (`crates/sandbox/src/names.rs:37`), used to
/// attribute container compensations to their owning stage.
const STAGE_ID_LABEL: &str = "mambo.stage_id";

/// Provenance versions for reconstructed kill evidence, mirroring the
/// owning workflow lane (test-pinned against the orchestration constants).
const PLAN_WORKFLOW_VERSION: &str = "plan.v1";
/// `policy::POLICY_VERSION` (`crates/policy/src/lib.rs:12`).
const PLAN_POLICY_VERSION: &str = "risk-tiers.v0";
const EXECUTION_WORKFLOW_VERSION: &str = "execution-workflow.v1";
const EXECUTION_POLICY_VERSION: &str = "policy.v1";

// ---------------------------------------------------------------------------
// Internal (non-contract) result model — SALSA-3-03-02
// ---------------------------------------------------------------------------

/// One correlated `sys_invocation` row (only the fields the kill needs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InvocationRow {
    pub id: String,
    pub status: String,
    /// `target_service_key`; present on keyed (root workflow) targets.
    pub service_key: Option<String>,
}

impl InvocationRow {
    fn is_terminal(&self) -> bool {
        self.status == TERMINAL_INVOCATION_STATUS
    }
}

/// The outcome of one invocation fence attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FenceResult {
    /// The cancel was acknowledged (HTTP 200/202).
    Cancelled,
    /// HTTP 409: the invocation completed between discovery and the fence —
    /// an idempotent terminal race, recorded as a successful compensation.
    AlreadyTerminal,
    /// Timeout, transport error, or any other HTTP failure (sanitized).
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FenceAttempt {
    pub invocation_id: String,
    pub result: FenceResult,
    pub at: DateTime<Utc>,
}

/// One enumerated live container for the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerRow {
    pub id: String,
    /// The container's `mambo.stage_id` label when it is a UUIDv7 (the
    /// compensation `stage_id` the frozen schema requires).
    pub stage_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ContainerStop {
    pub container: ContainerRow,
    pub result: Result<(), String>,
    pub at: DateTime<Utc>,
}

/// Container cleanup for the whole request: enumeration failure is a
/// distinct, manual-intervention-grade outcome — it prevents a
/// `compensated` aggregate because unknown containers may remain live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ContainerCleanup {
    EnumerationFailed { detail: String, at: DateTime<Utc> },
    Enumerated(Vec<ContainerStop>),
}

/// Aggregate kill disposition (plan guardrail precedence).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AggregateOutcome {
    /// Every fence succeeded (including idempotent 409 races), enumeration
    /// succeeded, and every discovered container stop succeeded.
    Compensated,
    /// At least one compensation succeeded and any attempted operation
    /// (fence, enumeration, or stop) failed.
    ManualInterventionRequired,
    /// No compensation attempt succeeded.
    Failed,
}

/// The classified result of killing one request.
#[derive(Debug)]
pub(crate) enum RequestKillReport {
    /// No durable request envelope exists in the CAS: refused before any
    /// Restate or Docker mutation.
    Unknown,
    /// Durably known request with zero correlated Restate invocations:
    /// fail-closed correlation error — never treated as terminal, no
    /// mutation, no evidence.
    CorrelationFailure,
    /// Every correlated invocation was already terminal: a successful
    /// no-op; nothing fenced, nothing stopped, nothing appended.
    AlreadyTerminal { invocations: usize },
    /// An active kill was attempted; evidence carries the append result
    /// and settlement carries the released reservation amount (gap #80).
    Killed {
        fences: Vec<FenceAttempt>,
        cleanup: ContainerCleanup,
        outcome: AggregateOutcome,
        settlement: Result<f64, String>,
        evidence: Result<(i64, String), String>,
    },
}

/// Deterministic aggregate-disposition precedence (SALSA-3-03-02).
pub(crate) fn aggregate_outcome(
    fences: &[FenceAttempt],
    cleanup: &ContainerCleanup,
) -> AggregateOutcome {
    let mut successes = 0_usize;
    let mut failures = 0_usize;
    for fence in fences {
        match fence.result {
            FenceResult::Cancelled | FenceResult::AlreadyTerminal => successes += 1,
            FenceResult::Failed(_) => failures += 1,
        }
    }
    match cleanup {
        ContainerCleanup::EnumerationFailed { .. } => failures += 1,
        ContainerCleanup::Enumerated(stops) => {
            for stop in stops {
                if stop.result.is_ok() {
                    successes += 1;
                } else {
                    failures += 1;
                }
            }
        }
    }
    if failures == 0 {
        AggregateOutcome::Compensated
    } else if successes > 0 {
        AggregateOutcome::ManualInterventionRequired
    } else {
        AggregateOutcome::Failed
    }
}

// ---------------------------------------------------------------------------
// Ports (dependency seams; production implementations below, fakes in tests)
// ---------------------------------------------------------------------------

/// Durable request context reconstructed from the CAS and the attribution
/// ledger — never from intake memory.
#[derive(Debug, Clone)]
pub(crate) struct RequestContext {
    /// The planning `request-envelope.v0` — for an execution kill
    /// (MAMBO-5-07, gap #78) this is the parent planning request's
    /// envelope, the budget and risk authority the execution ran under.
    pub envelope: RequestEnvelope,
    /// CAS digest of the resolved target envelope (`sha256:…`); the
    /// `approved_digest` the operator approval binds to. For an execution
    /// kill this is the persisted `ExecutionRequest`'s own digest.
    pub envelope_digest: String,
    /// Completed model spend recorded for the request.
    pub model_spend_usd: f64,
    /// Present when the resolved target is a persisted `ExecutionRequest`:
    /// the execution-specific identity the kill evidence must carry.
    pub execution: Option<ExecutionKillContext>,
}

/// Execution-side kill identity (MAMBO-5-07, gap #78), decoded strictly
/// from the `ExecutionRequest` the dispatch tail persisted to the CAS.
#[derive(Debug, Clone)]
pub(crate) struct ExecutionKillContext {
    /// Execution targets, already `repository@pinned-ref` strings. The
    /// parent plan's identity lives in `RequestContext::envelope`, which
    /// resolution fails closed on when it is missing or ambiguous.
    pub target_refs: Vec<String>,
}

pub(crate) trait ContextPort {
    /// Resolves the durable request context; `Ok(None)` = unknown request.
    fn resolve(&self, request_id: Uuid) -> Result<Option<RequestContext>, String>;
}

pub(crate) trait RestatePort {
    /// All invocations whose `target_service_key` equals the request id.
    fn invocations_for_request(&self, request_id: Uuid) -> Result<Vec<InvocationRow>, String>;
    /// All invocations with a non-terminal status (for `--all`).
    fn non_terminal_invocations(&self) -> Result<Vec<InvocationRow>, String>;
    /// Fences one invocation with the probe-selected cancel operation.
    fn cancel(&self, invocation_id: &str) -> FenceResult;
}

pub(crate) trait ContainerPort {
    /// Live containers labeled `mambo.request_id=<request_id>`.
    fn list(&self, request_id: Uuid) -> Result<Vec<ContainerRow>, String>;
    /// Best-effort stop of one container.
    fn stop(&self, container_id: &str) -> Result<(), String>;
}

pub(crate) trait EvidencePort {
    /// Appends validated envelope bytes to the hash chain.
    fn append(&self, envelope_bytes: &[u8]) -> Result<(i64, String), String>;
}

pub(crate) trait SettlementPort {
    /// Releases every open reservation row owned by the request into the
    /// day aggregate (MAMBO-5-07, gap #80) through the production ledger's
    /// GREATEST-guarded reconcile; returns the released USD amount.
    fn settle(&self, request_id: Uuid) -> Result<f64, String>;
}

// ---------------------------------------------------------------------------
// Coordinator — SALSA-3-03-06 ordering
// ---------------------------------------------------------------------------

/// Kills one request. `Err` is a pre-attempt infrastructure failure (no
/// mutation was performed and no evidence is owed); every post-attempt
/// failure is carried inside the report instead.
pub(crate) fn kill_one(
    request_id: Uuid,
    principal: &str,
    context: &dyn ContextPort,
    restate: &dyn RestatePort,
    containers: &dyn ContainerPort,
    evidence: &dyn EvidencePort,
    settlement: &dyn SettlementPort,
) -> Result<RequestKillReport, String> {
    // 1. Resolve the durable request context (fail-closed unknown).
    let Some(request_context) = context.resolve(request_id)? else {
        return Ok(RequestKillReport::Unknown);
    };
    // 2. Discover correlated invocations from Restate (durable store).
    let rows = restate.invocations_for_request(request_id)?;
    // 3. Known durable request + zero rows = correlation error, fail closed.
    if rows.is_empty() {
        return Ok(RequestKillReport::CorrelationFailure);
    }
    // 4. Initially terminal request: successful no-op, nothing appended.
    let active: Vec<&InvocationRow> = rows.iter().filter(|row| !row.is_terminal()).collect();
    if active.is_empty() {
        return Ok(RequestKillReport::AlreadyTerminal {
            invocations: rows.len(),
        });
    }
    // 5. Fence every initially active invocation; one failure never stops
    //    the remaining attempts.
    let fences: Vec<FenceAttempt> = active
        .iter()
        .map(|row| FenceAttempt {
            invocation_id: row.id.clone(),
            result: restate.cancel(&row.id),
            at: Utc::now(),
        })
        .collect();
    // 6. Enumerate and best-effort stop the request's live containers.
    let cleanup = match containers.list(request_id) {
        Err(detail) => ContainerCleanup::EnumerationFailed {
            detail,
            at: Utc::now(),
        },
        Ok(list) => ContainerCleanup::Enumerated(
            list.into_iter()
                .map(|container| {
                    let result = containers.stop(&container.id);
                    ContainerStop {
                        container,
                        result,
                        at: Utc::now(),
                    }
                })
                .collect(),
        ),
    };
    // 7. Settle the request's open reservations as part of teardown
    //    (MAMBO-5-07, gap #80): the emergency stop returns its budget the
    //    moment the cord is pulled instead of waiting for the lease TTL.
    //    Only an attempted kill settles — refusal paths above never touch
    //    the ledger.
    let settlement_result = settlement.settle(request_id);
    // 8. Construct and append the terminal kill evidence record.
    let outcome = aggregate_outcome(&fences, &cleanup);
    let evidence_result =
        build_kill_envelope(&request_context, request_id, principal, &fences, &cleanup)
            .and_then(|bytes| evidence.append(&bytes));
    Ok(RequestKillReport::Killed {
        fences,
        cleanup,
        outcome,
        settlement: settlement_result,
        evidence: evidence_result,
    })
}

/// Strictly correlates `--all` discovery rows: request ids come only from
/// parseable UUIDv7 `target_service_key` values (deduplicated); every other
/// non-terminal row is an uncorrelatable target reported as a failure and
/// never acted on.
pub(crate) fn correlate_all_targets(rows: &[InvocationRow]) -> (BTreeSet<Uuid>, Vec<String>) {
    let mut request_ids = BTreeSet::new();
    let mut uncorrelated = Vec::new();
    for row in rows {
        match row
            .service_key
            .as_deref()
            .and_then(|key| Uuid::parse_str(key).ok())
            .filter(|uuid| uuid.get_version_num() == 7)
        {
            Some(uuid) => {
                request_ids.insert(uuid);
            }
            None => uncorrelated.push(row.id.clone()),
        }
    }
    (request_ids, uncorrelated)
}

// ---------------------------------------------------------------------------
// Evidence construction — SALSA-3-03-05
// ---------------------------------------------------------------------------

fn evidence_request_type(request_type: RequestType) -> EvidenceRequestTypeV1 {
    match request_type {
        RequestType::Plan => EvidenceRequestTypeV1::Plan,
        _ => EvidenceRequestTypeV1::Execute,
    }
}

/// Builds the terminal v2 kill envelope from durable sources only and
/// validates it against the frozen contract before returning the bytes.
pub(crate) fn build_kill_envelope(
    context: &RequestContext,
    request_id: Uuid,
    principal: &str,
    fences: &[FenceAttempt],
    cleanup: &ContainerCleanup,
) -> Result<Vec<u8>, String> {
    let now = Utc::now();
    // Compensation entries for invocation fences carry the kill-operation
    // stage id (a fresh UUIDv7 — the kill itself is not a workflow stage);
    // container entries carry their own stage label when available.
    let kill_op_id = Uuid::now_v7();
    let mut compensations = Vec::new();
    for fence in fences {
        let (result, detail) = match &fence.result {
            FenceResult::Cancelled => (CompensationResult::Compensated, None),
            FenceResult::AlreadyTerminal => (
                CompensationResult::Compensated,
                Some("already terminal (idempotent 409 terminal race)".to_owned()),
            ),
            FenceResult::Failed(detail) => (CompensationResult::Failed, Some(detail.clone())),
        };
        compensations.push(CompensationRecord {
            stage_id: kill_op_id,
            mutation_ref: format!("restate-invocation:{}", fence.invocation_id),
            action: "cancel-invocation".to_owned(),
            result,
            detail,
            at: fence.at,
        });
    }
    match cleanup {
        ContainerCleanup::EnumerationFailed { detail, at } => {
            compensations.push(CompensationRecord {
                stage_id: kill_op_id,
                mutation_ref: "container:enumeration".to_owned(),
                action: "stop-container".to_owned(),
                result: CompensationResult::ManualInterventionRequired,
                detail: Some(format!(
                    "container enumeration failed; live request containers may remain: {detail}"
                )),
                at: *at,
            });
        }
        ContainerCleanup::Enumerated(stops) => {
            for stop in stops {
                let (result, detail) = match &stop.result {
                    Ok(()) => (CompensationResult::Compensated, None),
                    Err(detail) => (CompensationResult::Failed, Some(detail.clone())),
                };
                compensations.push(CompensationRecord {
                    stage_id: stop.container.stage_id.unwrap_or(kill_op_id),
                    mutation_ref: format!("container:{}", stop.container.id),
                    action: "stop-container".to_owned(),
                    result,
                    detail,
                    at: stop.at,
                });
            }
        }
    }

    let request = &context.envelope;
    // For an execution kill (MAMBO-5-07, gap #78) the envelope above is
    // the parent planning request — the budget and risk authority — while
    // identity, provenance versions, and targets come from the resolved
    // `ExecutionRequest` itself.
    let (request_type, workflow_version, policy_version, target_refs) = match &context.execution {
        Some(execution) => (
            EvidenceRequestTypeV1::Execute,
            EXECUTION_WORKFLOW_VERSION,
            EXECUTION_POLICY_VERSION,
            execution.target_refs.clone(),
        ),
        None => {
            let (workflow_version, policy_version) = match request.request_type {
                RequestType::Plan => (PLAN_WORKFLOW_VERSION, PLAN_POLICY_VERSION),
                _ => (EXECUTION_WORKFLOW_VERSION, EXECUTION_POLICY_VERSION),
            };
            (
                evidence_request_type(request.request_type),
                workflow_version,
                policy_version,
                request
                    .targets
                    .iter()
                    .map(|target| format!("{}@{}", target.repo, target.git_ref))
                    .collect(),
            )
        }
    };
    let budget = request.budgets.cost_usd;
    let raw_utilization = if budget == 0.0 {
        0.0
    } else {
        context.model_spend_usd / budget
    };
    // The schema caps budget_utilization at 2.0; a clamped value records
    // the observed ratio in the overshoot exception detail.
    let budget_utilization = raw_utilization.min(2.0);
    let exceptions = (raw_utilization > 1.0).then(|| {
        vec![PolicyException {
            kind: ExceptionKind::BudgetOvershoot,
            detail: format!(
                "model spend ${:.4} exceeded budget ${:.4} at kill time (utilization {:.4})",
                context.model_spend_usd, budget, raw_utilization
            ),
            at: now,
        }]
    });

    let envelope = EvidenceEnvelopeV2 {
        schema_version: EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
        request_id,
        request_type,
        provenance: Provenance {
            workflow_version: workflow_version.to_owned(),
            policy_version: policy_version.to_owned(),
            skill_versions: None,
            context_sources: None,
            target_refs: Some(target_refs),
        },
        stages: Vec::new(),
        compensations: Some(compensations),
        checks: None,
        policy: PolicyRecord {
            risk_tier: request.risk.tier,
            tier_raised: None,
            decisions: vec![PolicyDecision {
                decision: PolicyDecisionValue::HumanApprovalRequired,
                rule: format!("{OPERATOR_KILL_GATE}@{policy_version}"),
                at: now,
            }],
            exceptions,
        },
        economics: Economics {
            model_cost_usd: context.model_spend_usd,
            imputed_cost_usd: None,
            execution_seconds: None,
            human_review_seconds: None,
            budget_utilization,
        },
        decisions: None,
        approvals: Some(vec![EvidenceApprovalV1 {
            gate: OPERATOR_KILL_GATE.to_owned(),
            approver: principal.to_owned(),
            approved_digest: context.envelope_digest.clone(),
            granted_at: now,
        }]),
        consumptions: None,
        pull_request: None,
        release: None,
        outcome: EvidenceOutcomeV2 {
            status: OutcomeStatus::Abandoned,
            acceptance_basis: None,
            measures: None,
            escalation: None,
            disposition: None,
        },
    };
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|error| format!("kill evidence serialization failed: {error}"))?;
    // Defensive: prove the reconstructed record satisfies the frozen
    // contract before it reaches the store (the store re-validates).
    evidence::validate_declared(&bytes)
        .map_err(|error| format!("kill evidence failed contract validation: {error}"))?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------
// Production ports — SALSA-3-03-03 / -04 / -05
// ---------------------------------------------------------------------------

/// Restate admin client over the existing `reqwest` capability with
/// explicit bounded timeouts; only the probe-selected `cancel` operation
/// is implemented (no unverified fallback).
pub(crate) struct HttpRestatePort<'rt> {
    runtime: &'rt tokio::runtime::Runtime,
    client: reqwest::Client,
    admin_url: String,
}

impl<'rt> HttpRestatePort<'rt> {
    pub(crate) fn new(
        runtime: &'rt tokio::runtime::Runtime,
        admin_url: &str,
        timeout: Duration,
    ) -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|error| format!("cannot build HTTP client: {error}"))?;
        Ok(Self {
            runtime,
            client,
            admin_url: admin_url.trim_end_matches('/').to_owned(),
        })
    }

    fn query(&self, sql: &str) -> Result<Vec<Value>, String> {
        // Futures are built inside the async block: reqwest's timeout
        // machinery needs the runtime context even at future construction.
        let (status, body) = self
            .runtime
            .block_on(async {
                let response = self
                    .client
                    .post(format!("{}/query", self.admin_url))
                    .header("accept", "application/json")
                    .json(&serde_json::json!({ "query": sql }))
                    .send()
                    .await?;
                let status = response.status();
                let body = response.text().await?;
                Ok::<_, reqwest::Error>((status, body))
            })
            .map_err(|error| format!("Restate admin query failed: {error}"))?;
        if !status.is_success() {
            return Err(format!(
                "Restate admin query returned HTTP {status}: {}",
                truncated(&body)
            ));
        }
        let value: Value = serde_json::from_str(&body)
            .map_err(|error| format!("Restate admin query returned invalid JSON: {error}"))?;
        match value.get("rows").and_then(Value::as_array) {
            Some(rows) => Ok(rows.clone()),
            None => Err("Restate admin query response has no rows array".to_owned()),
        }
    }
}

fn invocation_row(value: &Value) -> Result<InvocationRow, String> {
    let field = |name: &str| {
        value
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("sys_invocation row lacks a string {name}"))
    };
    Ok(InvocationRow {
        id: field("id")?,
        status: field("status")?,
        service_key: value
            .get("target_service_key")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

impl RestatePort for HttpRestatePort<'_> {
    fn invocations_for_request(&self, request_id: Uuid) -> Result<Vec<InvocationRow>, String> {
        // `request_id` is a validated UUID rendered by `Uuid::to_string`,
        // so the interpolation below cannot carry SQL metacharacters.
        let rows = self.query(&format!(
            "SELECT id, target_service_key, status FROM sys_invocation \
             WHERE target_service_key = '{request_id}'"
        ))?;
        rows.iter().map(invocation_row).collect()
    }

    fn non_terminal_invocations(&self) -> Result<Vec<InvocationRow>, String> {
        let rows = self.query(&format!(
            "SELECT id, target_service_key, status FROM sys_invocation \
             WHERE status != '{TERMINAL_INVOCATION_STATUS}'"
        ))?;
        rows.iter().map(invocation_row).collect()
    }

    fn cancel(&self, invocation_id: &str) -> FenceResult {
        let response = self.runtime.block_on(async {
            let response = self
                .client
                .patch(format!(
                    "{}/invocations/{invocation_id}/cancel",
                    self.admin_url
                ))
                .send()
                .await?;
            let status = response.status();
            let body = response
                .text()
                .await
                .unwrap_or_else(|error| format!("(unreadable body: {error})"));
            Ok::<_, reqwest::Error>((status, body))
        });
        match response {
            Ok((status, body)) => {
                if status.is_success() {
                    FenceResult::Cancelled
                } else if status.as_u16() == 409 {
                    FenceResult::AlreadyTerminal
                } else {
                    FenceResult::Failed(format!("HTTP {status}: {}", truncated(&body)))
                }
            }
            Err(error) => FenceResult::Failed(format!("cancel request failed: {error}")),
        }
    }
}

/// Bounds a diagnostic string so server failures never flood the record.
fn truncated(body: &str) -> String {
    const LIMIT: usize = 240;
    if body.len() <= LIMIT {
        body.trim().to_owned()
    } else {
        let mut end = LIMIT;
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", body[..end].trim())
    }
}

/// Docker container cleanup through the CLI the sandbox crate already
/// drives, with a bounded subprocess deadline that kills and reaps
/// timed-out children.
pub(crate) struct DockerContainerPort;

impl ContainerPort for DockerContainerPort {
    fn list(&self, request_id: Uuid) -> Result<Vec<ContainerRow>, String> {
        let output = run_bounded(
            "docker",
            &[
                "ps".to_owned(),
                "--filter".to_owned(),
                format!("label={REQUEST_ID_LABEL}={request_id}"),
                "--format".to_owned(),
                format!("{{{{.ID}}}}\t{{{{.Label \"{STAGE_ID_LABEL}\"}}}}"),
            ],
            DOCKER_TIMEOUT,
        )?;
        if !output.success {
            return Err(format!("docker ps failed: {}", truncated(&output.stderr)));
        }
        Ok(output
            .stdout
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(parse_container_line)
            .collect())
    }

    fn stop(&self, container_id: &str) -> Result<(), String> {
        let output = run_bounded(
            "docker",
            &["stop".to_owned(), container_id.to_owned()],
            DOCKER_TIMEOUT,
        )?;
        if output.success {
            Ok(())
        } else {
            Err(format!("docker stop failed: {}", truncated(&output.stderr)))
        }
    }
}

/// Parses one `docker ps --format '{{.ID}}\t{{.Label "mambo.stage_id"}}'`
/// line; the stage label is kept only when it is a UUIDv7 (the only form
/// the frozen compensation schema accepts).
pub(crate) fn parse_container_line(line: &str) -> ContainerRow {
    let (id, label) = line.split_once('\t').unwrap_or((line, ""));
    ContainerRow {
        id: id.trim().to_owned(),
        stage_id: Uuid::parse_str(label.trim())
            .ok()
            .filter(|uuid| uuid.get_version_num() == 7),
    }
}

pub(crate) struct BoundedOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a subprocess with argument-vector invocation only (no shell), a
/// hard deadline, and guaranteed reaping: on timeout the child is killed
/// and waited, never leaked.
pub(crate) fn run_bounded(
    program: &str,
    args: &[String],
    timeout: Duration,
) -> Result<BoundedOutput, String> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run {program}: {error}"))?;
    // Drain both pipes on threads so a chatty child can never deadlock the
    // bounded wait below.
    let stdout = child.stdout.take().map(reader_thread);
    let stderr = child.stderr.take().map(reader_thread);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    // Deadline expired: kill, then reap — the wait below
                    // cannot hang once the child is killed.
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!(
                        "{program} timed out after {} seconds",
                        timeout.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(error) => return Err(format!("cannot wait for {program}: {error}")),
        }
    };
    let stdout = stdout.map_or_else(String::new, join_reader);
    let stderr = stderr.map_or_else(String::new, join_reader);
    Ok(BoundedOutput {
        success: status.success(),
        stdout,
        stderr,
    })
}

fn reader_thread<R: Read + Send + 'static>(mut source: R) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = source.read_to_end(&mut buffer);
        String::from_utf8_lossy(&buffer).into_owned()
    })
}

fn join_reader(handle: std::thread::JoinHandle<String>) -> String {
    handle.join().unwrap_or_default()
}

/// Durable request-context resolution: the request envelope persisted
/// content-addressed by the `intake-classify` stage plus the request's
/// completed model spend from the attribution ledger.
pub(crate) struct PostgresContextPort<'rt> {
    runtime: &'rt tokio::runtime::Runtime,
    pool: sqlx::PgPool,
}

impl<'rt> PostgresContextPort<'rt> {
    pub(crate) fn new(runtime: &'rt tokio::runtime::Runtime, pool: sqlx::PgPool) -> Self {
        Self { runtime, pool }
    }

    /// Byte-exact candidate scan: envelopes are stored as compact
    /// `serde_json::to_vec` output, so a `"key":"<uuid>"` needle is exact;
    /// candidates are then strictly decoded by the caller.
    fn candidate_rows(&self, needle: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
        use sqlx::Row;
        let needle = needle.as_bytes().to_vec();
        let rows = self
            .runtime
            .block_on(
                sqlx::query(
                    "SELECT digest, content FROM artifacts \
                     WHERE media_type = 'application/json' AND position($1 in content) > 0",
                )
                .bind(&needle)
                .fetch_all(&self.pool),
            )
            .map_err(|error| format!("CAS request-envelope lookup failed: {error}"))?;
        rows.into_iter()
            .map(|row| {
                let digest: String = row
                    .try_get("digest")
                    .map_err(|error| format!("CAS row lacks digest: {error}"))?;
                let content: Vec<u8> = row
                    .try_get("content")
                    .map_err(|error| format!("CAS row lacks content: {error}"))?;
                Ok((digest, content))
            })
            .collect()
    }

    /// Strictly decoded planning envelopes matching the exact id.
    fn planning_matches(&self, request_id: Uuid) -> Result<Vec<(String, RequestEnvelope)>, String> {
        Ok(self
            .candidate_rows(&format!("\"id\":\"{request_id}\""))?
            .into_iter()
            .filter_map(|(digest, content)| {
                decode_planning_envelope(&content, request_id).map(|envelope| (digest, envelope))
            })
            .collect())
    }

    fn model_spend(&self, request_id: Uuid) -> Result<f64, String> {
        self.runtime
            .block_on(
                sqlx::query_scalar(
                    "SELECT coalesce(sum(cost_usd), 0)::float8 \
                     FROM model_gateway_attribution WHERE request_id = $1",
                )
                .bind(request_id.to_string())
                .fetch_one(&self.pool),
            )
            .map_err(|error| format!("attribution spend lookup failed: {error}"))
    }
}

/// Strict planning-envelope decode: frozen schema version and exact id, or
/// no match at all — never a guess.
pub(crate) fn decode_planning_envelope(
    content: &[u8],
    request_id: Uuid,
) -> Option<RequestEnvelope> {
    serde_json::from_slice::<RequestEnvelope>(content)
        .ok()
        .filter(|envelope| {
            envelope.schema_version == REQUEST_SCHEMA_VERSION && envelope.id == request_id
        })
}

/// Strict execution-request decode (MAMBO-5-07, gap #78): the persisted
/// `ExecutionRequest` denies unknown fields, and only an exact
/// `request_id` match counts — never a guess.
pub(crate) fn decode_execution_request(
    content: &[u8],
    request_id: Uuid,
) -> Option<ExecutionRequest> {
    serde_json::from_slice::<ExecutionRequest>(content)
        .ok()
        .filter(|request| request.request_id == request_id)
}

impl ContextPort for PostgresContextPort<'_> {
    fn resolve(&self, request_id: Uuid) -> Result<Option<RequestContext>, String> {
        // Two disjoint byte-exact needles: a planning envelope carries
        // `"id":"<uuid>"`, a persisted execution request
        // `"request_id":"<uuid>"` (the preceding `_` keeps the planning
        // needle from matching inside `request_id`/`planning_request_id`).
        let mut planning = self.planning_matches(request_id)?;
        let mut executions: Vec<(String, ExecutionRequest)> = self
            .candidate_rows(&format!("\"request_id\":\"{request_id}\""))?
            .into_iter()
            .filter_map(|(digest, content)| {
                decode_execution_request(&content, request_id).map(|request| (digest, request))
            })
            .collect();
        match planning.len() + executions.len() {
            0 => Ok(None),
            1 if executions.is_empty() => {
                let (envelope_digest, envelope) = planning.remove(0);
                Ok(Some(RequestContext {
                    envelope,
                    envelope_digest,
                    model_spend_usd: self.model_spend(request_id)?,
                    execution: None,
                }))
            }
            1 => {
                let (envelope_digest, request) = executions.remove(0);
                // The parent planning envelope is the budget and risk
                // authority; a missing or ambiguous parent fails closed.
                let mut parents = self.planning_matches(request.planning_request_id)?;
                let envelope = match parents.len() {
                    1 => parents.remove(0).1,
                    0 => {
                        return Err(format!(
                            "execution request {request_id} names planning request {}, but no \
                             durable request envelope exists for it; refusing to act",
                            request.planning_request_id
                        ));
                    }
                    count => {
                        return Err(format!(
                            "CAS lookup is ambiguous: {count} distinct request envelopes claim \
                             id {}; refusing to act",
                            request.planning_request_id
                        ));
                    }
                };
                Ok(Some(RequestContext {
                    envelope,
                    envelope_digest,
                    model_spend_usd: self.model_spend(request_id)?,
                    execution: Some(ExecutionKillContext {
                        target_refs: request.target_refs,
                    }),
                }))
            }
            count => Err(format!(
                "CAS lookup is ambiguous: {count} distinct request envelopes claim id \
                 {request_id}; refusing to act"
            )),
        }
    }
}

pub(crate) struct ChainEvidencePort<'rt> {
    runtime: &'rt tokio::runtime::Runtime,
    store: EvidenceStore,
}

impl<'rt> ChainEvidencePort<'rt> {
    pub(crate) fn new(runtime: &'rt tokio::runtime::Runtime, pool: sqlx::PgPool) -> Self {
        Self {
            runtime,
            store: EvidenceStore::new(pool),
        }
    }
}

impl EvidencePort for ChainEvidencePort<'_> {
    fn append(&self, envelope_bytes: &[u8]) -> Result<(i64, String), String> {
        self.runtime
            .block_on(self.store.append(envelope_bytes))
            .map_err(|error| error.to_string())
    }
}

/// Kill-path reservation settlement (MAMBO-5-07, gap #80): releases the
/// killed request's open reservation rows through the production gateway
/// ledger — `settle_request` reconciles each remainder into the day
/// aggregate under the existing GREATEST over-release guard, so the
/// settlement SQL has exactly one implementation.
pub(crate) struct LedgerSettlementPort<'rt> {
    runtime: &'rt tokio::runtime::Runtime,
    ledger: PostgresDailySpendLedger,
}

impl<'rt> LedgerSettlementPort<'rt> {
    pub(crate) fn new(
        runtime: &'rt tokio::runtime::Runtime,
        database_url: &str,
    ) -> Result<Self, String> {
        let client = runtime
            .block_on(async {
                let (client, connection) =
                    tokio_postgres::connect(database_url, tokio_postgres::NoTls).await?;
                tokio::spawn(async move {
                    // Pool-less single connection: a transport failure
                    // surfaces as the next query's error.
                    let _ = connection.await;
                });
                Ok::<_, tokio_postgres::Error>(client)
            })
            .map_err(|error| format!("settlement database connection failed: {error}"))?;
        Ok(Self {
            runtime,
            ledger: PostgresDailySpendLedger::new(client),
        })
    }
}

impl SettlementPort for LedgerSettlementPort<'_> {
    fn settle(&self, request_id: Uuid) -> Result<f64, String> {
        self.runtime
            .block_on(self.ledger.settle_request(&request_id.to_string()))
            .map_err(|error| format!("reservation settlement failed: {error}"))
    }
}

// ---------------------------------------------------------------------------
// CLI wiring — SALSA-3-03-06
// ---------------------------------------------------------------------------

/// Resolves and authorizes the operator principal before any credential,
/// Restate, Docker, or evidence operation: canonical form plus the
/// `approve` grant in the repository identity policy — the closed action
/// vocabulary is not widened for the kill verb.
fn resolve_operator_principal() -> Result<String, String> {
    let principal = std::env::var(OPERATOR_PRINCIPAL_ENV)
        .map_err(|_| format!("{OPERATOR_PRINCIPAL_ENV} must be set"))?;
    let policy = load_repository_policy()?;
    require_kill_authority(&policy, &principal)?;
    Ok(principal)
}

/// The kill-switch identity requirement, shared by both operator surfaces
/// (MAMBO-5-09): a canonical principal holding the `approve` action in the
/// identity policy of record.
pub fn require_kill_authority(
    policy: &identity::IdentityPolicy,
    principal: &str,
) -> Result<(), String> {
    if !identity::is_principal(principal) {
        return Err(format!(
            "{OPERATOR_PRINCIPAL_ENV} {principal:?} is not a canonical principal"
        ));
    }
    policy
        .require(principal, Action::Approve)
        .map_err(|error| error.to_string())?;
    Ok(())
}

/// The outcome of one shared-library kill, rendered for the MCP surface.
pub struct KillRunOutcome {
    /// The structured report — the same facts `render_report` prints.
    pub report: Value,
    /// Mirrors `render_report`'s exit semantics: `true` exactly when the
    /// CLI would have exited successfully.
    pub success: bool,
    /// The fail-closed unknown-request refusal (CLI exit code 2).
    pub not_found: bool,
}

/// MAMBO-5-09 `kill_run`: the exact single-request kill the CLI performs —
/// same ports, same coordinator, same fail-closed semantics — as one
/// blocking call (it builds its own Tokio runtime, so the async MCP server
/// wraps it in `spawn_blocking`). The caller is responsible for identity
/// authorization via [`require_kill_authority`].
pub fn kill_request_blocking(
    request_id: Uuid,
    principal: &str,
    database_url: &str,
) -> Result<KillRunOutcome, String> {
    let admin_url = std::env::var(RESTATE_ADMIN_URL_ENV)
        .unwrap_or_else(|_| DEFAULT_RESTATE_ADMIN_URL.to_owned());
    let runtime = tokio::runtime::Runtime::new().map_err(|error| error.to_string())?;
    let pool = runtime
        .block_on(sqlx::PgPool::connect(database_url))
        .map_err(|error| format!("database connect failed: {error}"))?;
    let restate = HttpRestatePort::new(&runtime, &admin_url, ADMIN_HTTP_TIMEOUT)?;
    let context = PostgresContextPort::new(&runtime, pool.clone());
    let containers = DockerContainerPort;
    let evidence = ChainEvidencePort::new(&runtime, pool.clone());
    let settlement = LedgerSettlementPort::new(&runtime, database_url)?;
    let report = kill_one(
        request_id,
        principal,
        &context,
        &restate,
        &containers,
        &evidence,
        &settlement,
    );
    runtime.block_on(pool.close());
    let report = report?;
    Ok(kill_run_outcome(request_id, &report))
}

/// Renders a kill report as the structured facts the MCP surface returns,
/// classified with exactly `render_report`'s success semantics.
fn kill_run_outcome(request_id: Uuid, report: &RequestKillReport) -> KillRunOutcome {
    use serde_json::json;
    match report {
        RequestKillReport::Unknown => KillRunOutcome {
            report: json!({
                "request_id": request_id,
                "disposition": "unknown-request",
                "detail": format!(
                    "request {request_id} has no durable request envelope in the CAS; \
                     nothing was fenced and no evidence was appended"
                ),
            }),
            success: false,
            not_found: true,
        },
        RequestKillReport::CorrelationFailure => KillRunOutcome {
            report: json!({
                "request_id": request_id,
                "disposition": "correlation-failure",
                "detail": format!(
                    "request {request_id} is durably known but Restate returned zero \
                     correlated invocations; refusing to treat it as terminal \
                     (fail-closed correlation error; nothing was fenced)"
                ),
            }),
            success: false,
            not_found: false,
        },
        RequestKillReport::AlreadyTerminal { invocations } => KillRunOutcome {
            report: json!({
                "request_id": request_id,
                "disposition": "already-terminal",
                "invocations": invocations,
                "detail": "no-op: nothing fenced, nothing stopped, no evidence appended",
            }),
            success: true,
            not_found: false,
        },
        RequestKillReport::Killed {
            fences,
            cleanup,
            outcome,
            settlement,
            evidence,
        } => {
            let fence_rows: Vec<Value> = fences
                .iter()
                .map(|fence| {
                    json!({
                        "invocation_id": fence.invocation_id,
                        "result": match &fence.result {
                            FenceResult::Cancelled => json!("cancelled"),
                            FenceResult::AlreadyTerminal => json!("already-terminal"),
                            FenceResult::Failed(detail) => json!({ "failed": detail }),
                        },
                    })
                })
                .collect();
            let containers = match cleanup {
                ContainerCleanup::EnumerationFailed { detail, .. } => {
                    json!({ "enumeration_failed": detail })
                }
                ContainerCleanup::Enumerated(stops) => json!(
                    stops
                        .iter()
                        .map(|stop| {
                            json!({
                                "container_id": stop.container.id,
                                "result": match &stop.result {
                                    Ok(()) => json!("stopped"),
                                    Err(detail) => json!({ "failed": detail }),
                                },
                            })
                        })
                        .collect::<Vec<Value>>()
                ),
            };
            let settlement_json = match settlement {
                Ok(released) => json!({ "released_usd": released }),
                Err(error) => json!({ "failed": error }),
            };
            let (evidence_json, evidence_ok) = match evidence {
                Ok((seq, record_hash)) => (json!({ "seq": seq, "record_hash": record_hash }), true),
                Err(error) => (json!({ "failed": error }), false),
            };
            let outcome_label = match outcome {
                AggregateOutcome::Compensated => "compensated",
                AggregateOutcome::ManualInterventionRequired => "manual-intervention-required",
                AggregateOutcome::Failed => "failed",
            };
            let success =
                evidence_ok && settlement.is_ok() && *outcome == AggregateOutcome::Compensated;
            KillRunOutcome {
                report: json!({
                    "request_id": request_id,
                    "disposition": "killed",
                    "outcome": outcome_label,
                    "fences": fence_rows,
                    "containers": containers,
                    "settlement": settlement_json,
                    "evidence": evidence_json,
                }),
                success,
                not_found: false,
            }
        }
    }
}

pub(crate) fn kill_command(request_id: Option<&str>, all: bool, yes: bool) -> ExitCode {
    // CLI-form rejections before anything else runs: destructive bulk mode
    // demands explicit confirmation, and the confirmation flag has no other
    // meaning.
    if all && !yes {
        eprintln!(
            "kill refused: --all terminates every non-terminal request; re-run with --yes \
             to confirm (nothing was fenced)"
        );
        return ExitCode::FAILURE;
    }
    if yes && !all {
        eprintln!("kill refused: --yes is only valid with --all");
        return ExitCode::FAILURE;
    }
    let principal = match resolve_operator_principal() {
        Ok(principal) => principal,
        Err(error) => {
            eprintln!("kill refused: {error}");
            return ExitCode::FAILURE;
        }
    };
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("kill failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let admin_url = std::env::var(RESTATE_ADMIN_URL_ENV)
        .unwrap_or_else(|_| DEFAULT_RESTATE_ADMIN_URL.to_owned());
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("kill failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let pool = match runtime.block_on(sqlx::PgPool::connect(&database_url)) {
        Ok(pool) => pool,
        Err(error) => {
            eprintln!("kill failed: database connect failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let restate = match HttpRestatePort::new(&runtime, &admin_url, ADMIN_HTTP_TIMEOUT) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("kill failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let context = PostgresContextPort::new(&runtime, pool.clone());
    let containers = DockerContainerPort;
    let evidence = ChainEvidencePort::new(&runtime, pool.clone());
    let settlement = match LedgerSettlementPort::new(&runtime, &database_url) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("kill failed: {error}");
            return ExitCode::FAILURE;
        }
    };

    let code = if all {
        kill_all_requests(
            &principal,
            &context,
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
    } else {
        // Single-request mode: clap guarantees the id is present.
        let Some(raw) = request_id else {
            eprintln!("kill failed: a request id is required without --all");
            return ExitCode::FAILURE;
        };
        match parse_request_id(raw) {
            Ok(request_id) => kill_single(
                request_id,
                &principal,
                &context,
                &restate,
                &containers,
                &evidence,
                &settlement,
            ),
            Err(error) => {
                eprintln!("kill refused: {error}");
                ExitCode::FAILURE
            }
        }
    };
    runtime.block_on(pool.close());
    code
}

/// Request ids are UUIDv7 everywhere in the factory; anything else cannot
/// name a durable request and is refused before any lookup.
pub fn parse_request_id(raw: &str) -> Result<Uuid, String> {
    Uuid::parse_str(raw)
        .ok()
        .filter(|uuid| uuid.get_version_num() == 7)
        .ok_or_else(|| format!("request id {raw:?} is not a UUIDv7"))
}

fn kill_single(
    request_id: Uuid,
    principal: &str,
    context: &dyn ContextPort,
    restate: &dyn RestatePort,
    containers: &dyn ContainerPort,
    evidence: &dyn EvidencePort,
    settlement: &dyn SettlementPort,
) -> ExitCode {
    match kill_one(
        request_id, principal, context, restate, containers, evidence, settlement,
    ) {
        Ok(report) => render_report(request_id, &report),
        Err(error) => {
            eprintln!("kill failed for {request_id}: {error} (nothing was fenced)");
            ExitCode::FAILURE
        }
    }
}

fn kill_all_requests(
    principal: &str,
    context: &dyn ContextPort,
    restate: &dyn RestatePort,
    containers: &dyn ContainerPort,
    evidence: &dyn EvidencePort,
    settlement: &dyn SettlementPort,
) -> ExitCode {
    let rows = match restate.non_terminal_invocations() {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("kill --all failed: {error} (nothing was fenced)");
            return ExitCode::FAILURE;
        }
    };
    let (request_ids, uncorrelated) = correlate_all_targets(&rows);
    let mut failures = 0_usize;
    for invocation_id in &uncorrelated {
        eprintln!(
            "kill --all: invocation {invocation_id} has no correlatable request key; \
             skipped (no mutation, no evidence)"
        );
        failures += 1;
    }
    if request_ids.is_empty() {
        println!(
            "kill --all: no non-terminal correlated requests found ({} uncorrelatable \
             invocation(s) reported)",
            uncorrelated.len()
        );
        return if failures == 0 {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    println!(
        "kill --all: {} non-terminal request(s) selected",
        request_ids.len()
    );
    for request_id in request_ids {
        let code = kill_single(
            request_id, principal, context, restate, containers, evidence, settlement,
        );
        if code != ExitCode::SUCCESS {
            failures += 1;
        }
    }
    if failures == 0 {
        ExitCode::SUCCESS
    } else {
        eprintln!("kill --all: {failures} request(s) or target(s) did not fully succeed");
        ExitCode::FAILURE
    }
}

fn render_report(request_id: Uuid, report: &RequestKillReport) -> ExitCode {
    match report {
        RequestKillReport::Unknown => {
            eprintln!(
                "kill refused: request {request_id} has no durable request envelope in the \
                 CAS; nothing was fenced and no evidence was appended"
            );
            ExitCode::from(NOT_FOUND_EXIT_CODE)
        }
        RequestKillReport::CorrelationFailure => {
            eprintln!(
                "kill failed: request {request_id} is durably known but Restate returned \
                 zero correlated invocations; refusing to treat it as terminal \
                 (fail-closed correlation error; nothing was fenced)"
            );
            ExitCode::FAILURE
        }
        RequestKillReport::AlreadyTerminal { invocations } => {
            println!(
                "request {request_id}: already terminal ({invocations} correlated \
                 invocation(s), all completed); no-op — nothing fenced, nothing stopped, \
                 no evidence appended"
            );
            ExitCode::SUCCESS
        }
        RequestKillReport::Killed {
            fences,
            cleanup,
            outcome,
            settlement,
            evidence,
        } => {
            for fence in fences {
                match &fence.result {
                    FenceResult::Cancelled => println!(
                        "fenced restate-invocation:{} (cancel acknowledged; cancellation \
                         propagates to child invocations and is asynchronous)",
                        fence.invocation_id
                    ),
                    FenceResult::AlreadyTerminal => println!(
                        "fenced restate-invocation:{} (already terminal — idempotent 409 race)",
                        fence.invocation_id
                    ),
                    FenceResult::Failed(detail) => eprintln!(
                        "fence FAILED for restate-invocation:{}: {detail}",
                        fence.invocation_id
                    ),
                }
            }
            match cleanup {
                ContainerCleanup::EnumerationFailed { detail, .. } => eprintln!(
                    "container enumeration FAILED: {detail}; live request containers may \
                     remain — manual intervention required"
                ),
                ContainerCleanup::Enumerated(stops) if stops.is_empty() => {
                    println!("no live containers labeled {REQUEST_ID_LABEL}={request_id}");
                }
                ContainerCleanup::Enumerated(stops) => {
                    for stop in stops {
                        match &stop.result {
                            Ok(()) => println!("stopped container:{}", stop.container.id),
                            Err(detail) => eprintln!(
                                "container stop FAILED for container:{}: {detail}",
                                stop.container.id
                            ),
                        }
                    }
                }
            }
            let settlement_failed = match settlement {
                Ok(released) => {
                    println!(
                        "reservations: released ${released:.4} of open reservation capacity \
                         back to the daily ledger"
                    );
                    false
                }
                Err(error) => {
                    eprintln!(
                        "RESERVATION SETTLEMENT FAILED for request {request_id}: {error}; \
                         any leaked reservation is released after its lease TTL expires"
                    );
                    true
                }
            };
            match evidence {
                Ok((seq, record_hash)) => println!(
                    "evidence: kill record appended at seq {seq} (record_hash {record_hash})"
                ),
                Err(error) => {
                    eprintln!(
                        "EVIDENCE APPEND FAILED after fencing/cleanup were attempted: {error}; \
                         the kill is NOT durably recorded — manual audit of request \
                         {request_id} is required"
                    );
                    return ExitCode::FAILURE;
                }
            }
            match outcome {
                AggregateOutcome::Compensated if settlement_failed => {
                    eprintln!(
                        "request {request_id}: killed, but reservation settlement failed — \
                         same-day admission capacity is not yet returned"
                    );
                    ExitCode::FAILURE
                }
                AggregateOutcome::Compensated => {
                    println!("request {request_id}: killed (fully compensated)");
                    ExitCode::SUCCESS
                }
                AggregateOutcome::ManualInterventionRequired => {
                    eprintln!(
                        "request {request_id}: killed with failures — manual intervention \
                         required (see compensation details above and in the evidence record)"
                    );
                    ExitCode::FAILURE
                }
                AggregateOutcome::Failed => {
                    eprintln!(
                        "request {request_id}: kill FAILED — no compensation attempt \
                         succeeded; the request may still be running"
                    );
                    ExitCode::FAILURE
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::BTreeMap, io::Write as _, net::TcpListener};

    use chrono::Utc;
    use serde_json::{Value, json};
    use uuid::Uuid;

    use super::*;

    fn fence(invocation_id: &str, result: FenceResult) -> FenceAttempt {
        FenceAttempt {
            invocation_id: invocation_id.to_owned(),
            result,
            at: Utc::now(),
        }
    }

    fn stop(container_id: &str, result: Result<(), String>) -> ContainerStop {
        ContainerStop {
            container: ContainerRow {
                id: container_id.to_owned(),
                stage_id: Some(Uuid::now_v7()),
            },
            result,
            at: Utc::now(),
        }
    }

    // -- SALSA-3-03-02: aggregate disposition precedence -------------------

    #[test]
    fn all_success_is_compensated() {
        let fences = vec![
            fence("inv-1", FenceResult::Cancelled),
            fence("inv-2", FenceResult::AlreadyTerminal),
        ];
        let cleanup = ContainerCleanup::Enumerated(vec![stop("c1", Ok(()))]);
        assert_eq!(
            aggregate_outcome(&fences, &cleanup),
            AggregateOutcome::Compensated
        );
    }

    #[test]
    fn terminal_race_409_counts_as_successful_compensation() {
        let fences = vec![fence("inv-1", FenceResult::AlreadyTerminal)];
        let cleanup = ContainerCleanup::Enumerated(Vec::new());
        assert_eq!(
            aggregate_outcome(&fences, &cleanup),
            AggregateOutcome::Compensated
        );
    }

    #[test]
    fn no_matching_containers_preserves_compensated() {
        let fences = vec![fence("inv-1", FenceResult::Cancelled)];
        let cleanup = ContainerCleanup::Enumerated(Vec::new());
        assert_eq!(
            aggregate_outcome(&fences, &cleanup),
            AggregateOutcome::Compensated
        );
    }

    #[test]
    fn enumeration_failure_with_a_fence_success_is_manual_intervention() {
        let fences = vec![fence("inv-1", FenceResult::Cancelled)];
        let cleanup = ContainerCleanup::EnumerationFailed {
            detail: "docker unreachable".to_owned(),
            at: Utc::now(),
        };
        assert_eq!(
            aggregate_outcome(&fences, &cleanup),
            AggregateOutcome::ManualInterventionRequired
        );
    }

    #[test]
    fn partial_stop_failure_is_manual_intervention() {
        let fences = vec![fence("inv-1", FenceResult::Cancelled)];
        let cleanup = ContainerCleanup::Enumerated(vec![
            stop("c1", Ok(())),
            stop("c2", Err("timeout".to_owned())),
        ]);
        assert_eq!(
            aggregate_outcome(&fences, &cleanup),
            AggregateOutcome::ManualInterventionRequired
        );
    }

    #[test]
    fn all_fences_failing_with_no_success_is_failed() {
        let fences = vec![
            fence("inv-1", FenceResult::Failed("HTTP 503".to_owned())),
            fence("inv-2", FenceResult::Failed("timeout".to_owned())),
        ];
        let cleanup = ContainerCleanup::Enumerated(Vec::new());
        assert_eq!(
            aggregate_outcome(&fences, &cleanup),
            AggregateOutcome::Failed
        );
    }

    #[test]
    fn fence_failure_with_successful_stop_is_manual_intervention() {
        let fences = vec![fence("inv-1", FenceResult::Failed("HTTP 503".to_owned()))];
        let cleanup = ContainerCleanup::Enumerated(vec![stop("c1", Ok(()))]);
        assert_eq!(
            aggregate_outcome(&fences, &cleanup),
            AggregateOutcome::ManualInterventionRequired
        );
    }

    // -- fakes -------------------------------------------------------------

    struct FakeContext {
        context: Option<RequestContext>,
    }

    impl ContextPort for FakeContext {
        fn resolve(&self, _request_id: Uuid) -> Result<Option<RequestContext>, String> {
            Ok(self.context.clone())
        }
    }

    #[derive(Default)]
    struct FakeRestate {
        rows: Vec<InvocationRow>,
        cancel_results: RefCell<BTreeMap<String, FenceResult>>,
        cancelled: RefCell<Vec<String>>,
    }

    impl RestatePort for FakeRestate {
        fn invocations_for_request(&self, _request_id: Uuid) -> Result<Vec<InvocationRow>, String> {
            Ok(self.rows.clone())
        }
        fn non_terminal_invocations(&self) -> Result<Vec<InvocationRow>, String> {
            Ok(self.rows.clone())
        }
        fn cancel(&self, invocation_id: &str) -> FenceResult {
            self.cancelled.borrow_mut().push(invocation_id.to_owned());
            self.cancel_results
                .borrow()
                .get(invocation_id)
                .cloned()
                .unwrap_or(FenceResult::Cancelled)
        }
    }

    struct FakeContainers {
        list_result: Result<Vec<ContainerRow>, String>,
        stop_failures: Vec<String>,
        stopped: RefCell<Vec<String>>,
    }

    impl FakeContainers {
        fn empty() -> Self {
            Self {
                list_result: Ok(Vec::new()),
                stop_failures: Vec::new(),
                stopped: RefCell::new(Vec::new()),
            }
        }
    }

    impl ContainerPort for FakeContainers {
        fn list(&self, _request_id: Uuid) -> Result<Vec<ContainerRow>, String> {
            self.list_result.clone()
        }
        fn stop(&self, container_id: &str) -> Result<(), String> {
            self.stopped.borrow_mut().push(container_id.to_owned());
            if self.stop_failures.iter().any(|id| id == container_id) {
                Err("stop failed".to_owned())
            } else {
                Ok(())
            }
        }
    }

    struct FakeSettlement {
        result: Result<f64, String>,
        settled: RefCell<Vec<Uuid>>,
    }

    impl FakeSettlement {
        fn released(amount: f64) -> Self {
            Self {
                result: Ok(amount),
                settled: RefCell::new(Vec::new()),
            }
        }

        fn failing(detail: &str) -> Self {
            Self {
                result: Err(detail.to_owned()),
                settled: RefCell::new(Vec::new()),
            }
        }
    }

    impl SettlementPort for FakeSettlement {
        fn settle(&self, request_id: Uuid) -> Result<f64, String> {
            self.settled.borrow_mut().push(request_id);
            self.result.clone()
        }
    }

    struct FakeEvidence {
        fail: bool,
        appended: RefCell<Vec<Vec<u8>>>,
    }

    impl FakeEvidence {
        fn new() -> Self {
            Self {
                fail: false,
                appended: RefCell::new(Vec::new()),
            }
        }
    }

    impl EvidencePort for FakeEvidence {
        fn append(&self, envelope_bytes: &[u8]) -> Result<(i64, String), String> {
            if self.fail {
                return Err("append refused".to_owned());
            }
            self.appended.borrow_mut().push(envelope_bytes.to_vec());
            Ok((42, "ab".repeat(32)))
        }
    }

    fn request_envelope(request_id: Uuid) -> RequestEnvelope {
        serde_json::from_value(json!({
            "schema_version": "request-envelope.v0",
            "id": request_id,
            "created_at": "2026-11-29T12:00:00Z",
            "type": "plan",
            "requester": {"principal": "operator/mario-guerra", "kind": "human"},
            "purpose": "test purpose",
            "targets": [{"repo": "mario-guerra/mambo", "ref": "abc123", "paths": ["a.md"]}],
            "outcome": "a plan",
            "risk": {"tier": "T0", "reversibility": "reversible"},
            "authority": {"max_credential_ttl_seconds": 300},
            "budgets": {"wall_time_seconds": 3600, "cost_usd": 20.0},
            "execution_profile": {"plane_requirements": ["linux-container"]},
            "rollout_profile": "plan-only",
        }))
        .expect("valid request envelope")
    }

    fn context(request_id: Uuid, spend: f64) -> RequestContext {
        RequestContext {
            envelope: request_envelope(request_id),
            envelope_digest: format!("sha256:{}", "7a".repeat(32)),
            model_spend_usd: spend,
            execution: None,
        }
    }

    fn execution_request(request_id: Uuid, planning_request_id: Uuid) -> ExecutionRequest {
        ExecutionRequest {
            request_id,
            planning_request_id,
            approval_id: Uuid::now_v7().to_string(),
            asserted_plan_digest: format!("sha256:{}", "a".repeat(64)),
            decomposition_digest: format!("sha256:{}", "b".repeat(64)),
            ticket_index: 0,
            parent_ticket_id: "MAMBO-5".to_owned(),
            target_refs: vec!["mario-guerra/mambo@deadbeef".to_owned()],
            retry_of: None,
            retry_measures: Vec::new(),
        }
    }

    /// Context shape of a resolved execution kill: the parent planning
    /// envelope as authority, the execution envelope's own digest.
    fn execution_context(request_id: Uuid, planning_request_id: Uuid) -> RequestContext {
        let request = execution_request(request_id, planning_request_id);
        RequestContext {
            envelope: request_envelope(planning_request_id),
            envelope_digest: format!("sha256:{}", "9b".repeat(32)),
            model_spend_usd: 2.5,
            execution: Some(ExecutionKillContext {
                target_refs: request.target_refs,
            }),
        }
    }

    fn row(id: &str, status: &str, key: Option<&str>) -> InvocationRow {
        InvocationRow {
            id: id.to_owned(),
            status: status.to_owned(),
            service_key: key.map(str::to_owned),
        }
    }

    // -- coordinator ordering and no-side-effect paths ----------------------

    #[test]
    fn unknown_request_refuses_before_any_mutation() {
        let request_id = Uuid::now_v7();
        let restate = FakeRestate::default();
        let containers = FakeContainers::empty();
        let evidence = FakeEvidence::new();
        let settlement = FakeSettlement::released(0.0);
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext { context: None },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        assert!(matches!(report, RequestKillReport::Unknown));
        assert!(restate.cancelled.borrow().is_empty());
        assert!(containers.stopped.borrow().is_empty());
        assert!(evidence.appended.borrow().is_empty());
        assert!(settlement.settled.borrow().is_empty());
    }

    #[test]
    fn known_request_with_zero_rows_fails_closed_before_docker_and_evidence() {
        let request_id = Uuid::now_v7();
        let restate = FakeRestate::default();
        let containers = FakeContainers::empty();
        let evidence = FakeEvidence::new();
        let settlement = FakeSettlement::released(0.0);
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext {
                context: Some(context(request_id, 0.0)),
            },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        assert!(matches!(report, RequestKillReport::CorrelationFailure));
        assert!(restate.cancelled.borrow().is_empty());
        assert!(containers.stopped.borrow().is_empty());
        assert!(evidence.appended.borrow().is_empty());
        assert!(settlement.settled.borrow().is_empty());
    }

    #[test]
    fn initially_terminal_request_is_a_no_op_with_no_evidence() {
        let request_id = Uuid::now_v7();
        let restate = FakeRestate {
            rows: vec![row("inv-1", "completed", None)],
            ..FakeRestate::default()
        };
        let containers = FakeContainers::empty();
        let evidence = FakeEvidence::new();
        let settlement = FakeSettlement::released(0.0);
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext {
                context: Some(context(request_id, 0.0)),
            },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        assert!(matches!(
            report,
            RequestKillReport::AlreadyTerminal { invocations: 1 }
        ));
        assert!(restate.cancelled.borrow().is_empty());
        assert!(containers.stopped.borrow().is_empty());
        assert!(evidence.appended.borrow().is_empty());
        assert!(
            settlement.settled.borrow().is_empty(),
            "a terminal no-op never touches the ledger"
        );
    }

    #[test]
    fn active_request_fences_every_active_invocation_and_appends_once() {
        let request_id = Uuid::now_v7();
        let stage_id = Uuid::now_v7();
        let restate = FakeRestate {
            rows: vec![
                row("inv-1", "running", None),
                row("inv-2", "suspended", None),
                row("inv-3", "completed", None),
            ],
            ..FakeRestate::default()
        };
        let containers = FakeContainers {
            list_result: Ok(vec![ContainerRow {
                id: "c1".to_owned(),
                stage_id: Some(stage_id),
            }]),
            stop_failures: Vec::new(),
            stopped: RefCell::new(Vec::new()),
        };
        let evidence = FakeEvidence::new();
        let settlement = FakeSettlement::released(3.75);
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext {
                context: Some(context(request_id, 1.25)),
            },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        // Only the two active invocations are fenced; the terminal one is not.
        assert_eq!(*restate.cancelled.borrow(), vec!["inv-1", "inv-2"]);
        assert_eq!(*containers.stopped.borrow(), vec!["c1"]);
        let appended = evidence.appended.borrow();
        assert_eq!(appended.len(), 1);
        let record: Value = serde_json::from_slice(&appended[0]).expect("valid JSON");
        assert_eq!(record["schema_version"], "evidence-envelope.v2");
        assert_eq!(record["outcome"]["status"], "abandoned");
        assert_eq!(record["stages"], json!([]));
        let compensations = record["compensations"].as_array().expect("compensations");
        assert_eq!(compensations.len(), 3);
        assert_eq!(compensations[0]["mutation_ref"], "restate-invocation:inv-1");
        assert_eq!(compensations[0]["action"], "cancel-invocation");
        assert_eq!(compensations[0]["result"], "compensated");
        assert_eq!(compensations[2]["mutation_ref"], "container:c1");
        assert_eq!(compensations[2]["action"], "stop-container");
        assert_eq!(compensations[2]["stage_id"], stage_id.to_string());
        let approvals = record["approvals"].as_array().expect("approvals");
        assert_eq!(approvals.len(), 1);
        assert_eq!(approvals[0]["gate"], "operator-kill");
        assert_eq!(approvals[0]["approver"], "operator/mario-guerra");
        assert_eq!(
            approvals[0]["approved_digest"],
            format!("sha256:{}", "7a".repeat(32))
        );
        assert!((record["economics"]["model_cost_usd"].as_f64().unwrap() - 1.25).abs() < 1e-9);
        match report {
            RequestKillReport::Killed {
                outcome,
                evidence,
                settlement: settled,
                ..
            } => {
                assert_eq!(outcome, AggregateOutcome::Compensated);
                assert!(evidence.is_ok());
                assert_eq!(settled, Ok(3.75), "teardown settles the reservations");
            }
            other => panic!("expected Killed, got {other:?}"),
        }
        assert_eq!(
            *settlement.settled.borrow(),
            vec![request_id],
            "settlement is keyed by the killed request id"
        );
    }

    #[test]
    fn one_stop_failure_does_not_stop_remaining_containers() {
        let request_id = Uuid::now_v7();
        let restate = FakeRestate {
            rows: vec![row("inv-1", "running", None)],
            ..FakeRestate::default()
        };
        let containers = FakeContainers {
            list_result: Ok(vec![
                ContainerRow {
                    id: "c1".to_owned(),
                    stage_id: Some(Uuid::now_v7()),
                },
                ContainerRow {
                    id: "c2".to_owned(),
                    stage_id: Some(Uuid::now_v7()),
                },
            ]),
            stop_failures: vec!["c1".to_owned()],
            stopped: RefCell::new(Vec::new()),
        };
        let evidence = FakeEvidence::new();
        let settlement = FakeSettlement::released(0.0);
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext {
                context: Some(context(request_id, 0.0)),
            },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        assert_eq!(*containers.stopped.borrow(), vec!["c1", "c2"]);
        match report {
            RequestKillReport::Killed { outcome, .. } => {
                assert_eq!(outcome, AggregateOutcome::ManualInterventionRequired);
            }
            other => panic!("expected Killed, got {other:?}"),
        }
    }

    #[test]
    fn evidence_append_failure_is_carried_in_the_report() {
        let request_id = Uuid::now_v7();
        let restate = FakeRestate {
            rows: vec![row("inv-1", "running", None)],
            ..FakeRestate::default()
        };
        let containers = FakeContainers::empty();
        let evidence = FakeEvidence {
            fail: true,
            appended: RefCell::new(Vec::new()),
        };
        let settlement = FakeSettlement::released(0.0);
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext {
                context: Some(context(request_id, 0.0)),
            },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        match report {
            RequestKillReport::Killed { evidence, .. } => {
                assert_eq!(evidence, Err("append refused".to_owned()));
            }
            other => panic!("expected Killed, got {other:?}"),
        }
    }

    /// MAMBO-5-07 gap #80: settlement failure is carried in the report —
    /// the kill itself proceeded, and the leaked reservation falls back to
    /// lease-TTL reaping.
    #[test]
    fn settlement_failure_is_carried_in_the_report() {
        let request_id = Uuid::now_v7();
        let restate = FakeRestate {
            rows: vec![row("inv-1", "running", None)],
            ..FakeRestate::default()
        };
        let containers = FakeContainers::empty();
        let evidence = FakeEvidence::new();
        let settlement = FakeSettlement::failing("ledger unreachable");
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext {
                context: Some(context(request_id, 0.0)),
            },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        match report {
            RequestKillReport::Killed {
                settlement,
                evidence,
                ..
            } => {
                assert_eq!(settlement, Err("ledger unreachable".to_owned()));
                assert!(evidence.is_ok(), "evidence is still appended");
            }
            other => panic!("expected Killed, got {other:?}"),
        }
    }

    /// MAMBO-5-07 gap #78: an execution kill carries the execution-side
    /// identity — `request_type: execute`, execution provenance versions,
    /// the execution's own target refs, the execution envelope's digest in
    /// the operator approval — while budgets come from the parent plan.
    #[test]
    fn execution_kill_cites_the_execution_digest_and_settles() {
        let request_id = Uuid::now_v7();
        let planning_request_id = Uuid::now_v7();
        let restate = FakeRestate {
            rows: vec![row("inv-1", "running", None)],
            ..FakeRestate::default()
        };
        let containers = FakeContainers::empty();
        let evidence = FakeEvidence::new();
        let settlement = FakeSettlement::released(12.5);
        let report = kill_one(
            request_id,
            "operator/mario-guerra",
            &FakeContext {
                context: Some(execution_context(request_id, planning_request_id)),
            },
            &restate,
            &containers,
            &evidence,
            &settlement,
        )
        .expect("coordinator runs");
        let appended = evidence.appended.borrow();
        assert_eq!(appended.len(), 1);
        let declared = evidence::validate_declared(&appended[0]).expect("frozen validator accepts");
        assert_eq!(declared, request_id.to_string());
        let record: Value = serde_json::from_slice(&appended[0]).expect("valid JSON");
        assert_eq!(record["request_type"], "execute");
        assert_eq!(record["request_id"], request_id.to_string());
        assert_eq!(
            record["provenance"]["workflow_version"],
            EXECUTION_WORKFLOW_VERSION
        );
        assert_eq!(
            record["provenance"]["policy_version"],
            EXECUTION_POLICY_VERSION
        );
        assert_eq!(
            record["provenance"]["target_refs"],
            json!(["mario-guerra/mambo@deadbeef"]),
            "targets come from the execution request, not the plan"
        );
        assert_eq!(
            record["approvals"][0]["approved_digest"],
            format!("sha256:{}", "9b".repeat(32)),
            "the approval binds to the resolved execution envelope's digest"
        );
        // Budget authority is the parent plan envelope (20.0 in the
        // fixture); spend 2.5 ⇒ utilization 0.125.
        assert!((record["economics"]["budget_utilization"].as_f64().unwrap() - 0.125).abs() < 1e-9);
        assert_eq!(*settlement.settled.borrow(), vec![request_id]);
        match report {
            RequestKillReport::Killed { settlement, .. } => {
                assert_eq!(settlement, Ok(12.5));
            }
            other => panic!("expected Killed, got {other:?}"),
        }
    }

    /// MAMBO-5-07 gap #78: strict decoding of persisted execution
    /// requests — exact id only, unknown fields refused, and the dispatch
    /// tail's serialization round-trips (what `prepare_member_dispatch`
    /// persists is what `mambo kill` resolves).
    #[test]
    fn execution_request_decoding_is_strict_and_exact() {
        let request_id = Uuid::now_v7();
        let request = execution_request(request_id, Uuid::now_v7());
        let bytes = serde_json::to_vec(&request).expect("serializes");
        assert_eq!(
            decode_execution_request(&bytes, request_id).as_ref(),
            Some(&request),
            "the persisted bytes resolve by exact request id"
        );
        assert!(
            decode_execution_request(&bytes, Uuid::now_v7()).is_none(),
            "a different id never matches"
        );
        let mut widened: Value =
            serde_json::from_value(serde_json::to_value(&request).unwrap()).expect("valid JSON");
        widened["surprise"] = json!("field");
        let widened_bytes = serde_json::to_vec(&widened).expect("serializes");
        assert!(
            decode_execution_request(&widened_bytes, request_id).is_none(),
            "unknown fields are refused (deny_unknown_fields)"
        );
        assert!(
            decode_planning_envelope(&bytes, request_id).is_none(),
            "an execution request is never mistaken for a planning envelope"
        );
    }

    // -- evidence construction against the frozen contract ------------------

    #[test]
    fn kill_envelope_passes_the_frozen_v2_validator() {
        let request_id = Uuid::now_v7();
        let fences = vec![
            fence("inv-1", FenceResult::Cancelled),
            fence("inv-2", FenceResult::AlreadyTerminal),
            fence(
                "inv-3",
                FenceResult::Failed("HTTP 503: unavailable".to_owned()),
            ),
        ];
        let cleanup = ContainerCleanup::Enumerated(vec![
            stop("c1", Ok(())),
            stop("c2", Err("docker stop failed".to_owned())),
        ]);
        let bytes = build_kill_envelope(
            &context(request_id, 0.5),
            request_id,
            "operator/mario-guerra",
            &fences,
            &cleanup,
        )
        .expect("envelope builds and validates");
        let declared = evidence::validate_declared(&bytes).expect("frozen validator accepts");
        assert_eq!(declared, request_id.to_string());
        let record: Value = serde_json::from_slice(&bytes).expect("valid JSON");
        let compensations = record["compensations"].as_array().expect("compensations");
        assert_eq!(compensations.len(), 5);
        assert_eq!(compensations[1]["result"], "compensated"); // 409 race
        assert_eq!(compensations[2]["result"], "failed");
        assert_eq!(compensations[4]["result"], "failed");
        assert_eq!(record["request_type"], "plan");
        assert_eq!(record["policy"]["risk_tier"], "T0");
        assert_eq!(
            record["provenance"]["target_refs"],
            json!(["mario-guerra/mambo@abc123"])
        );
    }

    #[test]
    fn enumeration_failure_is_a_distinct_manual_intervention_compensation() {
        let request_id = Uuid::now_v7();
        let fences = vec![fence("inv-1", FenceResult::Cancelled)];
        let cleanup = ContainerCleanup::EnumerationFailed {
            detail: "docker unreachable".to_owned(),
            at: Utc::now(),
        };
        let bytes = build_kill_envelope(
            &context(request_id, 0.0),
            request_id,
            "operator/mario-guerra",
            &fences,
            &cleanup,
        )
        .expect("envelope builds and validates");
        let record: Value = serde_json::from_slice(&bytes).expect("valid JSON");
        let compensations = record["compensations"].as_array().expect("compensations");
        assert_eq!(compensations[1]["mutation_ref"], "container:enumeration");
        assert_eq!(compensations[1]["result"], "manual-intervention-required");
    }

    #[test]
    fn budget_overshoot_at_kill_time_records_the_required_exception() {
        let request_id = Uuid::now_v7();
        let fences = vec![fence("inv-1", FenceResult::Cancelled)];
        let cleanup = ContainerCleanup::Enumerated(Vec::new());
        // Budget in the fixture is 20.0; spend 50.0 ⇒ utilization 2.5,
        // clamped to the schema cap with the observed ratio in the detail.
        let bytes = build_kill_envelope(
            &context(request_id, 50.0),
            request_id,
            "operator/mario-guerra",
            &fences,
            &cleanup,
        )
        .expect("envelope builds and validates");
        let record: Value = serde_json::from_slice(&bytes).expect("valid JSON");
        assert!((record["economics"]["budget_utilization"].as_f64().unwrap() - 2.0).abs() < 1e-9);
        assert_eq!(
            record["policy"]["exceptions"][0]["kind"],
            "budget-overshoot"
        );
    }

    // -- correlation, parsing, and labels -----------------------------------

    #[test]
    fn all_mode_correlation_is_strict_and_deduplicated() {
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let rows = vec![
            row("inv-1", "running", Some(&a.to_string())),
            row("inv-2", "running", Some(&a.to_string())), // duplicate key
            row("inv-3", "suspended", Some(&b.to_string())),
            row("inv-4", "running", None), // keyless child invocation
            row("inv-5", "running", Some("not-a-uuid")),
            // UUID but not v7: not a factory request id.
            row(
                "inv-6",
                "running",
                Some("8f14e45f-ceea-4e7c-9acd-9f0e8ca0dead"),
            ),
        ];
        let (request_ids, uncorrelated) = correlate_all_targets(&rows);
        assert_eq!(request_ids, BTreeSet::from([a, b]));
        assert_eq!(uncorrelated, vec!["inv-4", "inv-5", "inv-6"]);
    }

    #[test]
    fn request_id_parsing_requires_uuidv7() {
        assert!(parse_request_id(&Uuid::now_v7().to_string()).is_ok());
        assert!(parse_request_id("not-a-uuid").is_err());
        assert!(parse_request_id("8f14e45f-ceea-4e7c-9acd-9f0e8ca0dead").is_err());
    }

    #[test]
    fn consumer_label_literals_match_the_sandbox_producer_convention() {
        // Producer: crates/sandbox/src/names.rs:34-41 (pinned by that
        // crate's own tests). A dependency edge would rewrite Cargo.lock,
        // so the convention is pinned here by literal instead.
        assert_eq!(REQUEST_ID_LABEL, "mambo.request_id");
        assert_eq!(STAGE_ID_LABEL, "mambo.stage_id");
    }

    #[test]
    fn provenance_versions_match_the_owning_workflow_lanes() {
        assert_eq!(
            PLAN_WORKFLOW_VERSION,
            orchestration::workflow::WORKFLOW_VERSION
        );
        assert_eq!(
            EXECUTION_WORKFLOW_VERSION,
            orchestration::execution::wiring::EXECUTION_WORKFLOW_VERSION
        );
        assert_eq!(
            EXECUTION_POLICY_VERSION,
            orchestration::execution::wiring::EXECUTION_POLICY_VERSION
        );
    }

    #[test]
    fn docker_ps_lines_parse_with_and_without_stage_labels() {
        let stage = Uuid::now_v7();
        let parsed = parse_container_line(&format!("abc123\t{stage}"));
        assert_eq!(parsed.id, "abc123");
        assert_eq!(parsed.stage_id, Some(stage));
        let unlabeled = parse_container_line("def456\t");
        assert_eq!(unlabeled.id, "def456");
        assert_eq!(unlabeled.stage_id, None);
        // Non-v7 UUID labels cannot become compensation stage ids.
        let non_v7 = parse_container_line("ghi789\t8f14e45f-ceea-4e7c-9acd-9f0e8ca0dead");
        assert_eq!(non_v7.stage_id, None);
    }

    #[test]
    fn bounded_runner_captures_output_and_reaps_timeouts() {
        let ok = run_bounded(
            "sh",
            &["-c".to_owned(), "printf hello".to_owned()],
            Duration::from_secs(5),
        )
        .expect("command runs");
        assert!(ok.success);
        assert_eq!(ok.stdout, "hello");
        let timeout = run_bounded(
            "sh",
            &["-c".to_owned(), "sleep 30".to_owned()],
            Duration::from_millis(200),
        );
        assert!(timeout.is_err_and(|error| error.contains("timed out")));
    }

    // -- integration: CAS resolution against a disposable database ----------

    /// MAMBO-5-07 gap #78, end to end: what the dispatch tail persists
    /// (`persist_request_envelope`) is exactly what kill resolution finds —
    /// a dispatched-but-not-yet-terminal execution resolves with the
    /// execution envelope's own digest and its parent plan; refusal
    /// semantics (unknown, ambiguous, missing parent) are preserved.
    #[test]
    #[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
    fn execution_requests_resolve_through_the_cas_with_refusals_preserved() {
        use std::str::FromStr as _;

        use sqlx::postgres::PgConnectOptions;

        fn isolated(environment: &str, database: &str) -> PgConnectOptions {
            let url = std::env::var(environment).expect("explicit disposable test database URL");
            PgConnectOptions::from_str(&url).unwrap().database(database)
        }

        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let database = format!(
            "mambo_kill_{}_{}",
            std::process::id(),
            Uuid::now_v7().simple()
        );
        let (maintenance, writer) = runtime.block_on(async {
            let maintenance =
                sqlx::PgPool::connect_with(isolated("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
                    .await
                    .unwrap();
            sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
                .execute(&maintenance)
                .await
                .unwrap();
            let migrator =
                sqlx::PgPool::connect_with(isolated("MAMBO_TEST_MIGRATE_DATABASE_URL", &database))
                    .await
                    .unwrap();
            for sql in [
                include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
                include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
                include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
            ] {
                sqlx::raw_sql(sql).execute(&migrator).await.unwrap();
            }
            migrator.close().await;
            let writer =
                sqlx::PgPool::connect_with(isolated("MAMBO_TEST_WRITER_DATABASE_URL", &database))
                    .await
                    .unwrap();
            (maintenance, writer)
        });

        let planning_request_id = Uuid::now_v7();
        let execution_request_id = Uuid::now_v7();
        let request = execution_request(execution_request_id, planning_request_id);
        // The planning envelope the way `intake-classify` persists it; the
        // execution request through the real dispatch-tail write.
        let planning_digest = runtime
            .block_on(artifact_store::ArtifactStore::new(writer.clone()).put(
                &serde_json::to_vec(&request_envelope(planning_request_id)).unwrap(),
                "application/json",
                artifact_store::Provenance::Factory,
            ))
            .expect("planning envelope persists");
        let execution_digest = runtime
            .block_on(
                orchestration::execution::dispatch::persist_request_envelope(&writer, &request),
            )
            .expect("dispatch tail persists the execution request");

        let port = PostgresContextPort::new(&runtime, writer.clone());
        // The dispatched-but-not-yet-terminal execution resolves.
        let resolved = port
            .resolve(execution_request_id)
            .expect("resolution runs")
            .expect("the execution is resolvable");
        assert_eq!(resolved.envelope_digest, execution_digest);
        assert_eq!(resolved.envelope.id, planning_request_id);
        let execution = resolved.execution.expect("execution context");
        assert_eq!(execution.target_refs, request.target_refs);
        // The planning request still resolves exactly as before.
        let plan = port
            .resolve(planning_request_id)
            .expect("resolution runs")
            .expect("the plan is resolvable");
        assert_eq!(plan.envelope_digest, planning_digest);
        assert!(plan.execution.is_none());
        // Unknown ids still refuse with no durable envelope.
        assert!(
            port.resolve(Uuid::now_v7())
                .expect("resolution runs")
                .is_none()
        );
        // A second distinct envelope claiming the same execution id is an
        // ambiguity refusal.
        let mut duplicate = request.clone();
        duplicate.approval_id = Uuid::now_v7().to_string();
        runtime
            .block_on(
                orchestration::execution::dispatch::persist_request_envelope(&writer, &duplicate),
            )
            .expect("duplicate persists");
        let ambiguous = port.resolve(execution_request_id).expect_err("refuses");
        assert!(ambiguous.contains("CAS lookup is ambiguous"), "{ambiguous}");
        // An execution whose parent planning envelope is missing refuses.
        let orphan = execution_request(Uuid::now_v7(), Uuid::now_v7());
        runtime
            .block_on(
                orchestration::execution::dispatch::persist_request_envelope(&writer, &orphan),
            )
            .expect("orphan persists");
        let refusal = port.resolve(orphan.request_id).expect_err("refuses");
        assert!(
            refusal.contains("no durable request envelope exists for it"),
            "{refusal}"
        );

        runtime.block_on(async move {
            writer.close().await;
            sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
                .execute(&maintenance)
                .await
                .unwrap();
            maintenance.close().await;
        });
    }

    // -- integration: query/cancel shapes against a fake admin server -------

    /// A minimal single-use HTTP server: answers each accepted connection
    /// with the paired canned response and records the request head+body.
    fn fake_admin(responses: Vec<(u16, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let address = listener.local_addr().expect("addr");
        let handle = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in responses {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buffer = vec![0_u8; 65536];
                let mut filled = 0;
                let request = loop {
                    let read = stream.read(&mut buffer[filled..]).expect("read");
                    filled += read;
                    let text = String::from_utf8_lossy(&buffer[..filled]).into_owned();
                    if let Some(split) = text.find("\r\n\r\n") {
                        let content_length = text
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|value| value.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if filled >= split + 4 + content_length {
                            break text;
                        }
                    }
                    if read == 0 {
                        break text;
                    }
                };
                seen.push(request);
                let reason = if status == 200 { "OK" } else { "X" };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).expect("write");
            }
            seen
        });
        (format!("http://{address}"), handle)
    }

    #[test]
    fn restate_port_sends_the_expected_query_and_decodes_rows() {
        let request_id = Uuid::now_v7();
        let rows = json!({"rows": [
            {"id": "inv-1", "target_service_key": request_id.to_string(), "status": "running"},
            {"id": "inv-2", "target_service_key": request_id.to_string(), "status": "completed"},
        ]});
        let (url, handle) = fake_admin(vec![(200, rows.to_string())]);
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let port = HttpRestatePort::new(&runtime, &url, Duration::from_secs(5)).expect("port");
        let decoded = port.invocations_for_request(request_id).expect("rows");
        assert_eq!(decoded.len(), 2);
        assert_eq!(decoded[0].id, "inv-1");
        assert_eq!(decoded[0].status, "running");
        assert_eq!(decoded[1].status, "completed");
        let seen = handle.join().expect("server");
        assert!(seen[0].starts_with("POST /query HTTP/1.1"));
        let lowercase = seen[0].to_ascii_lowercase();
        assert!(lowercase.contains("content-type: application/json"));
        assert!(lowercase.contains("accept: application/json"));
        assert!(seen[0].contains(&format!("WHERE target_service_key = '{request_id}'")));
    }

    #[test]
    fn cancel_maps_success_terminal_race_and_server_failure() {
        let (url, handle) = fake_admin(vec![
            (202, String::new()),
            (409, json!({"message": "was already completed"}).to_string()),
            (503, "upstream unavailable".to_owned()),
        ]);
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let port = HttpRestatePort::new(&runtime, &url, Duration::from_secs(5)).expect("port");
        assert_eq!(port.cancel("inv-1"), FenceResult::Cancelled);
        assert_eq!(port.cancel("inv-1"), FenceResult::AlreadyTerminal);
        match port.cancel("inv-1") {
            FenceResult::Failed(detail) => assert!(detail.contains("503")),
            other => panic!("expected failure, got {other:?}"),
        }
        let seen = handle.join().expect("server");
        assert!(seen[0].starts_with("PATCH /invocations/inv-1/cancel HTTP/1.1"));
    }

    #[test]
    fn transport_failure_is_a_failed_fence_not_a_panic() {
        // Nothing listens on this port (bound then dropped).
        let url = {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
            format!("http://{}", listener.local_addr().expect("addr"))
        };
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        let port = HttpRestatePort::new(&runtime, &url, Duration::from_secs(1)).expect("port");
        assert!(matches!(port.cancel("inv-1"), FenceResult::Failed(_)));
        assert!(port.invocations_for_request(Uuid::now_v7()).is_err());
    }
}
