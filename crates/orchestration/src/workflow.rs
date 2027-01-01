use artifact_store::ArtifactStore;
use chrono::{DateTime, Utc};
use context_snapshot::run_context_snapshot_stage;
use contracts::{
    EVIDENCE_SCHEMA_VERSION, Economics, EscalationRecord, EvidenceEnvelope, EvidenceOutcome,
    ExceptionKind, OutcomeStatus, PolicyDecision, PolicyDecisionValue, PolicyException,
    PolicyRecord, Provenance, RequestEnvelope, RiskTier, StageContract, StageInput, StageKind,
    StageName, StageRecord, StageVerdict, VerdictKind,
};
use evidence::telemetry::{
    RequestId, RequestReference, SpanScope, StageId, StageReference, Telemetry,
};
use policy::{POLICY_VERSION, WorkflowType, evaluate};
use serde::{Deserialize, Serialize};
use stage_runner::{
    AccountedGatewayInvoker, AccountedRunReport, GatewayAccounting, GatewayInvoker, GatewayReply,
    InvocationFailure, RunReport, RunnerConfig, StageEmitter, run_accounted_planning_stage,
};
use std::{
    collections::BTreeMap,
    fmt, fs,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

pub const WORKFLOW_VERSION: &str = "plan.v1";

/// Logical artifact carrying the most recent evaluator output (critique or happy-gate).
pub const GATE_FINDINGS_ARTIFACT: &str = "gate-findings.v1";
/// Logical artifact carrying the line diff produced by the latest revision.
pub const PLAN_DIFF_ARTIFACT: &str = "plan-diff.v1";
const FIRST_REVIEW_FINDINGS: &str =
    "FIRST REVIEW: no prior gate findings exist for this plan. Perform a full review.";
const FIRST_REVIEW_DIFF: &str = "FIRST REVIEW: no revision has occurred; the entire plan is new.";

/// Escalation gate recorded when the product front door holds a submitted
/// ticket for clarification. The frozen evidence schema has no dedicated
/// status, so the outcome is a schema-valid `escalated` distinguished by this
/// gate name; presentation layers derive `needs_clarification` from it.
pub const PRODUCT_CLARIFICATION_GATE: &str = "product-clarification";
/// Escalation gate recorded when the deterministic commit-only member lint
/// rejects a tickets-stage output (gap #56). Presentation layers derive
/// `unbuildable_members` from it.
pub const COMMIT_ONLY_LINT_GATE: &str = "commit-only-lint";
/// Marker the pinned critique skill uses for open questions about the
/// request (`DEFECT: needs-clarification: <question>` for blocking ones);
/// gap #74 extends the same marker to residual, non-blocking questions on
/// their own lines so exhaustion can batch every open question at once.
pub const NEEDS_CLARIFICATION_MARKER: &str = "needs-clarification:";
/// Deterministic prefix tagging a residual (non-blocking) open question in a
/// critique-exhaustion escalation payload. The text after the prefix is the
/// final iteration's finding line verbatim, so every batched question stays
/// traceable to the finding it derives from (gap #74).
pub const RESIDUAL_CLARIFICATION_PREFIX: &str = "residual-clarification: ";
/// Measure grammar citing the CAS digest of the request envelope on a
/// critique-exhaustion escalation: `request-envelope: sha256:<hex>`. This is
/// the durable key the answer-in-place resume uses to reconstruct the
/// planning request from stored facts alone (gap #74).
pub const REQUEST_ENVELOPE_MEASURE_PREFIX: &str = "request-envelope: ";

/// The measure citing the stored request envelope's content address.
#[must_use]
pub fn request_envelope_measure(digest: &str) -> String {
    format!("{REQUEST_ENVELOPE_MEASURE_PREFIX}{digest}")
}

pub(crate) const MEDIA_TYPE_JSON: &str = "application/json";
pub(crate) const MEDIA_TYPE_MARKDOWN: &str = "text/markdown";
pub(crate) const MEDIA_TYPE_PLAIN: &str = "text/plain";

/// Durable, caller-supplied planning data. It contains stable references only.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanningRequest {
    pub request: RequestEnvelope,
    pub target_refs: Vec<String>,
    pub checkout_ref: String,
    pub context_budget_bytes: usize,
    /// Operator guidance threaded from a prior attempt's REJECTED
    /// disposition (program-dispatch member retries). Appended to the
    /// product front door's prompt so a retry does not re-raise questions
    /// the operator has already answered on the evidence chain. The text
    /// itself is already content-addressed by the disposition record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator_guidance: Option<String>,
}

/// Trusted endpoint configuration, never deserialized from the workflow request.
#[derive(Debug, Clone)]
pub struct TrustedRuntimeConfig {
    pub checkout_root: PathBuf,
    pub repository_root: PathBuf,
    pub contract_root: PathBuf,
    /// Writer-role connection string for the content-addressed artifact store.
    pub artifact_database_url: String,
    /// The local publication target (`MAMBO_LOCAL_PUBLISH_REPO`), threaded
    /// exactly like `repository_root`: present, the program-dispatch await
    /// loop may publish accepted executions and drive bars-gated merges
    /// through the `delivery` crate; absent, publish and merge stay
    /// operator verbs (the pre-delivery behavior), fail-open to the CLI.
    pub local_publish_repository: Option<PathBuf>,
}
impl TrustedRuntimeConfig {
    pub fn from_env() -> Result<Self, PlanningError> {
        fn required(name: &str) -> Result<String, PlanningError> {
            std::env::var(name)
                .map_err(|_| PlanningError::Configuration(format!("{name} is not set")))
        }
        Ok(Self {
            checkout_root: required("MAMBO_CHECKOUT_ROOT")?.into(),
            repository_root: required("MAMBO_REPOSITORY_ROOT")?.into(),
            contract_root: required("MAMBO_STAGE_CONTRACT_ROOT")?.into(),
            artifact_database_url: required("MAMBO_ARTIFACT_DATABASE_URL")?,
            local_publish_repository: std::env::var(delivery::LOCAL_PUBLISH_REPO_ENV)
                .ok()
                .filter(|value| !value.trim().is_empty())
                .map(PathBuf::from),
        })
    }

    pub(crate) fn resolve(
        &self,
        request: &PlanningRequest,
    ) -> Result<ResolvedPlanningInvocation, PlanningError> {
        let checkout_ref = Path::new(&request.checkout_ref);
        if request.checkout_ref.is_empty()
            || checkout_ref.is_absolute()
            || checkout_ref
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(PlanningError::Configuration(
                "checkout_ref must be a clean relative reference".to_owned(),
            ));
        }
        Ok(ResolvedPlanningInvocation {
            request: request.clone(),
            pinned_checkout: self.checkout_root.join(checkout_ref),
            repository_root: self.repository_root.clone(),
            contract_root: self.contract_root.clone(),
        })
    }
}

/// Serialized stage-call data: paths and request content only. Connection
/// handles (pools, stores) are endpoint-trusted state and never travel here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedPlanningInvocation {
    pub request: PlanningRequest,
    pub pinned_checkout: PathBuf,
    pub repository_root: PathBuf,
    pub contract_root: PathBuf,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageExecutionRequest {
    pub invocation: ResolvedPlanningInvocation,
    pub name: StageName,
    pub sequence: u32,
    pub artifacts: BTreeMap<String, String>,
    pub risk_tier: Option<RiskTier>,
    pub prior_model_spend_usd: f64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StageExecutionResult {
    pub record: StageRecord,
    pub artifacts: BTreeMap<String, String>,
    pub policy_decision: Option<PolicyDecision>,
    pub classified_risk: Option<RiskTier>,
    pub route_on_hold: Option<StageName>,
    pub max_loops: Option<u8>,
    /// Commit-only member-lint violations found in a tickets-stage output
    /// (gap #56). Additive and defaulted so envelopes and durable journal
    /// entries serialized before this field exist keep deserializing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commit_only_violations: Vec<String>,
    /// Residual (non-blocking) open questions found in a critique-stage
    /// output: lines carrying the `needs-clarification:` marker that are not
    /// `DEFECT:` lines (gap #74). Additive and defaulted so envelopes and
    /// durable journal entries serialized before this field exist keep
    /// deserializing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub residual_clarifications: Vec<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailedStage {
    pub record: StageRecord,
    pub detail: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StageExecutionResponse {
    Completed(StageExecutionResult),
    Failed(FailedStage),
}

#[derive(Debug)]
pub enum PlanningError {
    Configuration(String),
    Contract(String),
    Io(std::io::Error),
    Snapshot(context_snapshot::SnapshotError),
    Runner(stage_runner::RunnerError),
    Intake(intake::IntakeError),
    Validation(String),
    ArtifactStore(artifact_store::ArtifactStoreError),
    DigestMismatch {
        expected: String,
        actual: String,
    },
    MissingArtifact(String),
    /// SALSA-3-04: admission refused by the factory-wide daily spend
    /// ceiling. Carried as its own variant so the failed-stage record can
    /// type the refusal as `budget-admission-refused` and name the
    /// greppable `factory-daily-ceiling:` defect.
    DailyCeiling,
}

/// Greppable evidence-chain defect for a daily-ceiling admission refusal
/// (same deterministic-prefix convention as `exhaustion-without-named-defects`).
pub const DAILY_CEILING_DEFECT: &str = "factory-daily-ceiling: admission refused — the factory-wide UTC daily spend ceiling is exhausted";
impl fmt::Display for PlanningError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(e) | Self::Contract(e) | Self::Validation(e) => f.write_str(e),
            Self::Io(e) => e.fmt(f),
            Self::Snapshot(e) => e.fmt(f),
            Self::Runner(e) => e.fmt(f),
            Self::Intake(e) => e.fmt(f),
            Self::ArtifactStore(e) => e.fmt(f),
            Self::DigestMismatch { expected, actual } => write!(
                f,
                "artifact store digest {actual} does not match the precomputed digest {expected}"
            ),
            Self::MissingArtifact(reference) => {
                write!(
                    f,
                    "artifact {reference} is not present in the artifact store"
                )
            }
            Self::DailyCeiling => f.write_str(DAILY_CEILING_DEFECT),
        }
    }
}
impl std::error::Error for PlanningError {}
impl From<std::io::Error> for PlanningError {
    fn from(value: std::io::Error) -> Self {
        Self::Io(value)
    }
}
impl From<context_snapshot::SnapshotError> for PlanningError {
    fn from(value: context_snapshot::SnapshotError) -> Self {
        Self::Snapshot(value)
    }
}
impl From<stage_runner::RunnerError> for PlanningError {
    fn from(value: stage_runner::RunnerError) -> Self {
        Self::Runner(value)
    }
}
impl From<intake::IntakeError> for PlanningError {
    fn from(value: intake::IntakeError) -> Self {
        Self::Intake(value)
    }
}
impl From<artifact_store::ArtifactStoreError> for PlanningError {
    fn from(value: artifact_store::ArtifactStoreError) -> Self {
        Self::ArtifactStore(value)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Intake,
    Snapshot,
    Product,
    Architect,
    Critique,
    Revise,
    HappyGate,
    Tickets,
    Terminal,
}
pub struct PlanningMachine {
    invocation: ResolvedPlanningInvocation,
    phase: Phase,
    sequence: u32,
    risk: Option<RiskTier>,
    artifacts: BTreeMap<String, String>,
    stages: Vec<StageRecord>,
    decisions: Vec<PolicyDecision>,
    critique_holds: u32,
    happy_holds: u32,
    final_critique_defects: Vec<String>,
    final_residual_clarifications: Vec<String>,
    model_spend_usd: f64,
    outcome: Option<EvidenceOutcome>,
    resume: Option<ResumeState>,
}

/// Machine-internal resume state (gap #74): the answered-findings artifact
/// that replaces the first-review sentinel once the fresh snapshot lands,
/// and the narration measures the resumed terminal must carry.
#[derive(Debug, Clone)]
struct ResumeState {
    answered_findings_digest: String,
    measures: Vec<String>,
    /// The fresh snapshot's first-review sentinel digests `(gate findings,
    /// plan diff)`, stashed when the basis document overrides the gate
    /// findings and restored once the first revise completes — so the first
    /// critique of a resumed run sees exactly what a fresh run's first
    /// critique sees (hill-climbing A4: gates stay blind; only the revise
    /// stage sees the basis document).
    first_review_sentinels: Option<(String, String)>,
}

/// Durable facts seeding a resumed planning machine (gap #74): every field
/// is reconstructed from stored evidence and CAS content, never from
/// operator input, so replays converge on identical requests.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanResumeSeed {
    /// Content address of the escalated run's final plan (`plan.v1`).
    pub plan_digest: String,
    /// Content address of the stored request envelope (`request-envelope.v0`).
    pub request_envelope_digest: String,
    /// Content address of the answered-findings document the revise stage
    /// consumes as `gate-findings.v1`.
    pub answered_findings_digest: String,
    /// Risk tier the escalated terminal recorded; intake does not re-run.
    pub risk_tier: RiskTier,
    /// Model spend the escalated run already accrued; the resumed terminal
    /// attributes total spend to the same request (AC5).
    pub prior_model_spend_usd: f64,
    /// Narration measures appended to the resumed terminal's outcome
    /// (`resume-basis: HumanVerdict <digest>`, `resume-pin: <repo>@<sha>`).
    pub resume_measures: Vec<String>,
}
impl PlanningMachine {
    pub fn new(
        request: PlanningRequest,
        runtime: &TrustedRuntimeConfig,
    ) -> Result<Self, PlanningError> {
        Ok(Self {
            invocation: runtime.resolve(&request)?,
            phase: Phase::Intake,
            sequence: 0,
            risk: None,
            artifacts: BTreeMap::new(),
            stages: Vec::new(),
            decisions: Vec::new(),
            critique_holds: 0,
            happy_holds: 0,
            final_critique_defects: Vec::new(),
            final_residual_clarifications: Vec::new(),
            model_spend_usd: 0.0,
            outcome: None,
            resume: None,
        })
    }

    /// A machine resuming the SAME planning run at the revise stage after an
    /// operator answered a batched clarification escalation (gap #74). The
    /// run starts at the context snapshot (fresh checkout pin), skips intake
    /// (risk tier and prior spend are seeded from the escalated terminal),
    /// and routes Snapshot → Revise with the answered findings standing as
    /// the gate findings. The critique budget is fresh: a new exhaustion
    /// under it escalates through the standard grammar.
    pub fn resume(
        request: PlanningRequest,
        runtime: &TrustedRuntimeConfig,
        seed: PlanResumeSeed,
    ) -> Result<Self, PlanningError> {
        let mut artifacts = BTreeMap::new();
        artifacts.insert(
            "request-envelope.v0".to_owned(),
            seed.request_envelope_digest,
        );
        artifacts.insert("plan.v1".to_owned(), seed.plan_digest);
        Ok(Self {
            invocation: runtime.resolve(&request)?,
            phase: Phase::Snapshot,
            sequence: 0,
            risk: Some(seed.risk_tier),
            artifacts,
            stages: Vec::new(),
            decisions: Vec::new(),
            critique_holds: 0,
            happy_holds: 0,
            final_critique_defects: Vec::new(),
            final_residual_clarifications: Vec::new(),
            model_spend_usd: seed.prior_model_spend_usd,
            outcome: None,
            resume: Some(ResumeState {
                answered_findings_digest: seed.answered_findings_digest,
                measures: seed.resume_measures,
                first_review_sentinels: None,
            }),
        })
    }
    #[must_use]
    pub const fn next_stage(&self) -> Option<StageName> {
        match self.phase {
            Phase::Intake => Some(StageName::IntakeClassify),
            Phase::Snapshot => Some(StageName::ContextSnapshot),
            Phase::Product => Some(StageName::Product),
            Phase::Architect => Some(StageName::Architect),
            Phase::Critique => Some(StageName::Critique),
            Phase::Revise => Some(StageName::Revise),
            Phase::HappyGate => Some(StageName::HappyGate),
            Phase::Tickets => Some(StageName::Tickets),
            Phase::Terminal => None,
        }
    }
    pub fn stage_request(&mut self) -> Option<StageExecutionRequest> {
        let name = self.next_stage()?;
        self.sequence += 1;
        Some(StageExecutionRequest {
            invocation: self.invocation.clone(),
            name,
            sequence: self.sequence,
            artifacts: self.artifacts.clone(),
            risk_tier: self.risk,
            prior_model_spend_usd: self.model_spend_usd,
        })
    }
    pub fn apply_response(
        &mut self,
        response: StageExecutionResponse,
    ) -> Result<(), PlanningError> {
        match response {
            StageExecutionResponse::Completed(result) => self.apply(result),
            StageExecutionResponse::Failed(failure) => {
                let expected = self.next_stage().ok_or_else(|| {
                    PlanningError::Validation("terminal workflow received a failure".to_owned())
                })?;
                if failure.record.name != expected {
                    return Err(PlanningError::Validation(
                        "failed stage did not match requested stage".to_owned(),
                    ));
                }
                self.add_record_spend(&failure.record);
                if self.risk.is_none() {
                    self.risk = Some(RiskTier::T3);
                }
                self.stages.push(failure.record);
                self.outcome = Some(EvidenceOutcome {
                    status: OutcomeStatus::Abandoned,
                    acceptance_basis: None,
                    measures: Some(vec![failure.detail]),
                    escalation: None,
                });
                self.phase = Phase::Terminal;
                Ok(())
            }
        }
    }
    fn apply(&mut self, result: StageExecutionResult) -> Result<(), PlanningError> {
        let expected = self.next_stage().ok_or_else(|| {
            PlanningError::Validation("terminal workflow received a stage".to_owned())
        })?;
        if result.record.name != expected {
            return Err(PlanningError::Validation(format!(
                "expected {}, got {}",
                expected.as_str(),
                result.record.name.as_str()
            )));
        }
        let route_on_hold = result.route_on_hold;
        let max_loops = result.max_loops;
        if expected == StageName::IntakeClassify {
            self.risk = Some(result.classified_risk.ok_or_else(|| {
                PlanningError::Validation("intake omitted classification".to_owned())
            })?);
        }
        self.artifacts.extend(result.artifacts);
        if let Some(decision) = result.policy_decision {
            self.decisions.push(decision);
        }
        let verdict = result.record.verdict;
        let defects = result.record.defects.clone().unwrap_or_default();
        let residual_clarifications = result.residual_clarifications;
        self.add_record_spend(&result.record);
        self.stages.push(result.record);
        self.phase = match expected {
            StageName::IntakeClassify => Phase::Snapshot,
            StageName::ContextSnapshot => {
                if let Some(resume) = &mut self.resume {
                    // Gap #74: the fresh snapshot seeded the first-review
                    // sentinel; a resumed run revises against the answered
                    // findings instead, so the override must land after the
                    // snapshot artifacts extend the map. The sentinels are
                    // stashed first: they return once the revise stage has
                    // consumed the basis document, keeping the gates blind
                    // (hill-climbing A4).
                    resume.first_review_sentinels = self
                        .artifacts
                        .get(GATE_FINDINGS_ARTIFACT)
                        .cloned()
                        .zip(self.artifacts.get(PLAN_DIFF_ARTIFACT).cloned());
                    self.artifacts.insert(
                        GATE_FINDINGS_ARTIFACT.to_owned(),
                        resume.answered_findings_digest.clone(),
                    );
                    Phase::Revise
                } else {
                    Phase::Product
                }
            }
            StageName::Product => {
                if verdict == StageVerdict::Go {
                    Phase::Architect
                } else {
                    // The product front door held the submitted ticket: a
                    // clarification bounce is a legitimate plan-time terminal
                    // outcome, not a retry loop. The submitter amends the
                    // ticket and resubmits. The HOLD defect lines carry the
                    // numbered questions verbatim.
                    self.outcome = Some(clarification_escalation(defects));
                    Phase::Terminal
                }
            }
            StageName::Architect => Phase::Critique,
            StageName::Revise => {
                // Hill-climbing A4: only the revise stage sees the basis
                // document. Once the resumed run's first revise has consumed
                // it, the first-review sentinels return, so the first
                // critique's scoped re-review inputs are identical to a
                // fresh run's — a full review with no lineage markers.
                if let Some(resume) = &mut self.resume
                    && let Some((findings, diff)) = resume.first_review_sentinels.take()
                {
                    self.artifacts
                        .insert(GATE_FINDINGS_ARTIFACT.to_owned(), findings);
                    self.artifacts.insert(PLAN_DIFF_ARTIFACT.to_owned(), diff);
                }
                Phase::Critique
            }
            StageName::Tickets => {
                // Gap #56: a plan containing members whose acceptance
                // criteria cannot be satisfied by workspace commits is
                // unbuildable; terminate at plan time instead of letting it
                // fail at execution time after dispatch spend.
                self.outcome = Some(if result.commit_only_violations.is_empty() {
                    pending()
                } else {
                    escalated(COMMIT_ONLY_LINT_GATE, 1, result.commit_only_violations)
                });
                Phase::Terminal
            }
            StageName::Critique => {
                self.final_critique_defects = defects;
                self.final_residual_clarifications = residual_clarifications;
                if verdict == StageVerdict::Go {
                    Phase::HappyGate
                } else {
                    self.critique_holds += 1;
                    if exhausted(expected, route_on_hold, max_loops, self.critique_holds)? {
                        // Gap #74: the escalation batches EVERY residual open
                        // question from the final iteration's findings after
                        // the blocking defects, so one operator round answers
                        // them all. The request-envelope measure is the
                        // durable key the answer-in-place resume needs.
                        let mut outcome = escalated(
                            "critique",
                            self.critique_holds,
                            batched_exhaustion_defects(
                                self.final_critique_defects.clone(),
                                &self.final_residual_clarifications,
                            ),
                        );
                        outcome.measures = self
                            .artifacts
                            .get("request-envelope.v0")
                            .map(|digest| vec![request_envelope_measure(digest)]);
                        self.outcome = Some(outcome);
                        Phase::Terminal
                    } else {
                        Phase::Revise
                    }
                }
            }
            StageName::HappyGate => {
                if verdict == StageVerdict::Go {
                    Phase::Tickets
                } else {
                    self.happy_holds += 1;
                    if exhausted(expected, route_on_hold, max_loops, self.happy_holds)? {
                        // SALSA-2-18: the escalation must carry the exhausting
                        // gate's own defects. The happy gate is only reached
                        // after critique GO, so `final_critique_defects` is
                        // empty here; the gate's named defects live in the
                        // just-completed stage record.
                        self.outcome = Some(escalated("happy-gate", self.happy_holds, defects));
                        Phase::Terminal
                    } else {
                        Phase::Revise
                    }
                }
            }
            _ => {
                return Err(PlanningError::Validation(
                    "non-planning stage returned".to_owned(),
                ));
            }
        };
        Ok(())
    }
    fn add_record_spend(&mut self, record: &StageRecord) {
        self.model_spend_usd += record
            .model_invocations
            .as_deref()
            .unwrap_or_default()
            .iter()
            .filter_map(|item| item.cost_usd)
            .sum::<f64>();
    }
    pub fn finish(self) -> Result<EvidenceEnvelope, PlanningError> {
        if self.phase != Phase::Terminal {
            return Err(PlanningError::Validation(
                "workflow is not terminal".to_owned(),
            ));
        }
        let risk = self.risk.ok_or_else(|| {
            PlanningError::Validation("workflow has no classified risk".to_owned())
        })?;
        let budget = self.invocation.request.request.budgets.cost_usd;
        let budget_utilization = if budget == 0.0 {
            0.0
        } else {
            self.model_spend_usd / budget
        };
        let assembled_at = Utc::now();
        let envelope = EvidenceEnvelope {
            schema_version: EVIDENCE_SCHEMA_VERSION.to_owned(),
            request_id: self.invocation.request.request.id,
            provenance: Provenance {
                workflow_version: WORKFLOW_VERSION.to_owned(),
                policy_version: POLICY_VERSION.to_owned(),
                skill_versions: None,
                context_sources: Some(
                    ["repomap.v2", "source-context.v1"]
                        .iter()
                        .filter_map(|name| self.artifacts.get(*name).cloned())
                        .collect(),
                ),
                target_refs: Some(self.invocation.request.target_refs),
            },
            stages: self.stages,
            compensations: None,
            checks: None,
            policy: PolicyRecord {
                risk_tier: risk,
                tier_raised: None,
                decisions: self.decisions,
                exceptions: budget_overshoot_exceptions(
                    self.model_spend_usd,
                    budget,
                    budget_utilization,
                    assembled_at,
                ),
            },
            economics: Economics {
                model_cost_usd: self.model_spend_usd,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization,
            },
            decisions: None,
            release: None,
            outcome: {
                let mut outcome = self.outcome.expect("terminal phase has outcome");
                if let Some(resume) = &self.resume {
                    // Gap #74: the resumed terminal narrates its basis and
                    // fresh pin as outcome measures, mirroring the
                    // SALSA-3-39 resume-basis grammar.
                    let mut measures = outcome.measures.take().unwrap_or_default();
                    measures.extend(resume.measures.iter().cloned());
                    outcome.measures = Some(measures);
                }
                outcome
            },
        };
        validate_terminal_envelope(&envelope)?;
        Ok(envelope)
    }
}

/// Assembles the batched defect list for a critique clarification
/// exhaustion (gap #74): blocking `DEFECT:` findings first, verbatim, then
/// every residual open question tagged with the finding line it derives
/// from under the deterministic `residual-clarification: ` prefix.
fn batched_exhaustion_defects(blocking: Vec<String>, residuals: &[String]) -> Vec<String> {
    let mut defects = blocking;
    defects.extend(
        residuals
            .iter()
            .map(|finding| format!("{RESIDUAL_CLARIFICATION_PREFIX}{finding}")),
    );
    defects
}

/// Extracts residual (non-blocking) open questions from a critique output:
/// lines carrying the `needs-clarification:` marker that are not `DEFECT:`
/// lines (those already travel as named defects). Lines are kept verbatim
/// (trimmed) so each question stays attached to the finding that raised it.
pub(crate) fn residual_clarification_findings(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| line.contains(NEEDS_CLARIFICATION_MARKER) && !line.starts_with("DEFECT: "))
        .map(str::to_owned)
        .collect()
}

pub async fn run_local<G: AccountedGatewayInvoker>(
    request: PlanningRequest,
    runtime: &TrustedRuntimeConfig,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    store: &ArtifactStore,
) -> Result<EvidenceEnvelope, PlanningError> {
    let request_id = RequestId::from_bytes(*request.request.id.as_bytes())
        .ok_or_else(|| PlanningError::Validation("request id is not UUIDv7".to_owned()))?;
    let request_ref = RequestReference::new(request_id, None);
    let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
    let mut machine = PlanningMachine::new(request, runtime)?;
    while let Some(stage_request) = machine.stage_request() {
        let response = match execute_stage(
            stage_request.clone(),
            gateway,
            telemetry,
            workflow_span.as_ref(),
            &request_ref,
            store,
        )
        .await
        {
            Ok(result) => StageExecutionResponse::Completed(result),
            Err(error) => StageExecutionResponse::Failed(failed_stage(
                &stage_request,
                error.to_string(),
                gateway.take_accounting(),
            )?),
        };
        machine.apply_response(response)?;
    }
    machine.finish()
}

/// `run_local` for a resumed planning run (gap #74): identical stage loop,
/// but the machine starts from [`PlanningMachine::resume`] with durable
/// facts instead of intake.
pub async fn run_resume_local<G: AccountedGatewayInvoker>(
    request: PlanningRequest,
    seed: PlanResumeSeed,
    runtime: &TrustedRuntimeConfig,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    store: &ArtifactStore,
) -> Result<EvidenceEnvelope, PlanningError> {
    let request_id = RequestId::from_bytes(*request.request.id.as_bytes())
        .ok_or_else(|| PlanningError::Validation("request id is not UUIDv7".to_owned()))?;
    let request_ref = RequestReference::new(request_id, None);
    let workflow_span = telemetry.map(|value| value.workflow_span(&request_ref));
    let mut machine = PlanningMachine::resume(request, runtime, seed)?;
    while let Some(stage_request) = machine.stage_request() {
        let response = match execute_stage(
            stage_request.clone(),
            gateway,
            telemetry,
            workflow_span.as_ref(),
            &request_ref,
            store,
        )
        .await
        {
            Ok(result) => StageExecutionResponse::Completed(result),
            Err(error) => StageExecutionResponse::Failed(failed_stage(
                &stage_request,
                error.to_string(),
                gateway.take_accounting(),
            )?),
        };
        machine.apply_response(response)?;
    }
    machine.finish()
}

/// Transient runner-workspace staging: stage contracts resolve their inputs by
/// content address from a directory, so the awaited CAS reads land in a
/// scratch directory that is deleted on drop. Durability lives exclusively in
/// the artifact store; nothing here survives the stage call.
pub(crate) struct StagedInputs {
    root: PathBuf,
}
impl StagedInputs {
    pub(crate) async fn materialize(
        store: &ArtifactStore,
        contract: &StageContract,
    ) -> Result<Self, PlanningError> {
        let root = std::env::temp_dir().join(format!("mambo-stage-inputs-{}", Uuid::now_v7()));
        fs::create_dir_all(&root)?;
        let staged = Self { root };
        for input in &contract.inputs {
            let digest = input.artifact_ref.strip_prefix("sha256:").ok_or_else(|| {
                PlanningError::Contract(format!(
                    "stage input {} is not content addressed",
                    input.name
                ))
            })?;
            let artifact = store
                .get(&input.artifact_ref)
                .await?
                .ok_or_else(|| PlanningError::MissingArtifact(input.artifact_ref.clone()))?;
            fs::write(staged.root.join(digest), &artifact.content)?;
        }
        Ok(staged)
    }

    pub(crate) fn runner_config(&self, repository_root: &Path) -> RunnerConfig {
        RunnerConfig {
            artifact_root: self.root.clone(),
            repository_root: repository_root.to_path_buf(),
        }
    }
}
impl Drop for StagedInputs {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Synchronous computation-only probabilistic stage execution. The gateway
/// invoker owns any bridging to asynchronous model calls; all artifact
/// persistence stays in the asynchronous [`execute_stage`] caller.
pub(crate) fn compute_probabilistic_stage<G: AccountedGatewayInvoker>(
    config: &RunnerConfig,
    contract: &StageContract,
    gateway: &mut G,
    emitter: &mut CaptureEmitter,
) -> Result<AccountedRunReport, PlanningError> {
    Ok(run_accounted_planning_stage(
        config, contract, gateway, emitter,
    )?)
}

/// Maps each stage's primary output to its stored media type. Exhaustive on
/// purpose: a new stage must declare its media type rather than inherit one.
fn stage_output_media_type(name: StageName) -> Result<&'static str, PlanningError> {
    match name {
        StageName::Product | StageName::Architect | StageName::Revise | StageName::Tickets => {
            Ok(MEDIA_TYPE_MARKDOWN)
        }
        StageName::Critique | StageName::HappyGate => Ok(MEDIA_TYPE_PLAIN),
        // No silent default: stages outside the planning loop (and the
        // deterministic stages, which have no gateway output) must declare a
        // media type before they can persist one.
        other => Err(PlanningError::Contract(format!(
            "{} has no declared output media type",
            other.as_str()
        ))),
    }
}

/// Confirms the store-computed digest matches a digest computed upstream.
fn ensure_expected_digest(expected: &str, actual: &str) -> Result<(), PlanningError> {
    if expected == actual {
        Ok(())
    } else {
        Err(PlanningError::DigestMismatch {
            expected: expected.to_owned(),
            actual: actual.to_owned(),
        })
    }
}

/// Derives the parent ticket identifier from the request's declared ticket
/// path, mirroring the dispatcher derivation in `mambo-cli` (`MAMBO-N-NN`,
/// or the historical `SALSA-N-NN` shape,
/// from the first three dash segments when they match `UPPER-digits-digits`,
/// otherwise the full file stem). Returns `None` when no ticket path is
/// declared, in which case N7a enforcement is skipped (execution admission
/// remains the fail-closed authority).
fn parent_ticket_identifier(envelope: &RequestEnvelope) -> Option<String> {
    let path = envelope.targets.first()?.paths.as_ref()?.first()?;
    let stem = Path::new(path).file_stem()?.to_str()?;
    if stem.is_empty() {
        return None;
    }
    let mut segments = stem.split('-');
    if let (Some(prefix), Some(phase), Some(number)) =
        (segments.next(), segments.next(), segments.next())
        && !prefix.is_empty()
        && prefix.chars().all(|c| c.is_ascii_uppercase())
        && !phase.is_empty()
        && phase.chars().all(|c| c.is_ascii_digit())
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit())
    {
        return Some(format!("{prefix}-{phase}-{number}"));
    }
    Some(stem.to_owned())
}

/// Bounded in-stage format-repair retries for `plan.v1`'s `tickets` stage
/// when the model emits a document that fails the N7a member grammar
/// (`validate_tickets_decomposition`). Up to 2 repair passes (3 total attempts)
/// prevent a single preamble-heading slip from abandoning a converged plan.
pub const TICKETS_GRAMMAR_MAX_REPAIRS: u64 = 2;

/// The deterministic N7a grammar instruction appended to every tickets-stage
/// prompt (SALSA-2-11 ratified the grammar; the pinned skill predates it).
fn tickets_grammar_instruction(parent: &str) -> String {
    format!(
        "\n\nFEATURE TICKET CONTRACT (deterministic; enforced by the orchestration reader):\n\
         - Begin the document with a top-level preamble heading naming the parent ticket, e.g. `# {parent}: Features`, BEFORE the first member heading.\n\
         - Emit one ticket member per user-meaningful, independently verifiable feature, including wiring into product entry points.\n\
         - Granularity & blast-radius ceiling: prefer 1-2 cohesive execution slices for a small single-crate feature ticket rather than fragmenting into micro-slices; HOWEVER, NEVER pack more than 1 workspace crate (`crates/<name>/`) OR more than 5 substantial source files into a single execution slice. When a ticket spans multiple workspace crates or modifies >5 substantial files (for example backend API + frontend assets across 6+ files), split along crate or layer boundaries into 3-4 focused slices so each `code` container stays comfortably within a single turn and context budget.\n\
         - UI vertical slicing & prototype fidelity: NEVER put stylesheets (`*.css`) in one execution slice and the HTML/JS/TS modules that emit their CSS classes in separate later slices. Slice UI work vertically by surface (e.g., shell/topbar + foundation CSS; Overview JS + Overview CSS; detail/modal JS + detail/modal CSS) so every slice that adds or changes DOM classes also includes the stylesheet in `## Deliverable paths`. When the ticket cites a committed reference prototype (e.g., `docs/design/*.html`), each slice MUST port the prototype's exact CSS tokens, class structure, and layout rules verbatim rather than inventing fresh markup from prose.\n\
         - Each member begins `# {parent}-<FEATURE>: <feature title>` where `<FEATURE>` MUST be ASCII alphanumeric only (`[A-Za-z0-9]+`) with NO hyphens, underscores, or spaces (for example `F1`, `F2`, `LIFECYCLE`, `RECOVERYSNAPSHOT` — NEVER `RECOVERY-SNAPSHOT`), and contains exactly these required sections: `## Deliverable paths` with one or more `- path` entries; `## Seams` with `### Provides` and `### Consumes`, each containing named declarations of the form `- name: description`; and `## Bar intents` with at least one `- intent` behavior statement.\n\
         - Bar intents are operator-ratified behavior intents, not executable probe scripts; probe authorship belongs to the feature session.\n\
         - Declare explicit paths the feature creates or modifies, and all cross-module interfaces it provides and consumes. Empty or malformed sections are refused fail-closed.{}",
        sandbox::committed_toolchain().planning_prompt_block()
    )
}

fn tickets_grammar_repair_instruction(parent: &str, validation_error: &str) -> String {
    format!(
        "{}\n\nFORMAT REPAIR REQUIRED (your previous output failed deterministic member-grammar validation):\n\
         {validation_error}\n\
         Re-emit the complete feature ticket document fixing this exact grammar violation.",
        tickets_grammar_instruction(parent)
    )
}

/// Runs the `plan.v1` `tickets` stage with bounded in-stage format-repair
/// retries (`TICKETS_GRAMMAR_MAX_REPAIRS`) when `validate_tickets_decomposition`
/// rejects the emitted member grammar.
fn run_tickets_with_grammar_repair<G: AccountedGatewayInvoker>(
    config: &RunnerConfig,
    contract: &StageContract,
    parent: &str,
    gateway: &mut G,
    emitter: &mut CaptureEmitter,
) -> Result<(AccountedRunReport, String), PlanningError> {
    let mut attempts_total: u64 = 0;
    let mut repairs_total: u64 = 0;
    let mut all_invocations = Vec::new();
    let mut last_error: Option<String> = None;

    loop {
        let instruction = match &last_error {
            None => tickets_grammar_instruction(parent),
            Some(error) => tickets_grammar_repair_instruction(parent, error),
        };
        let mut invoker = PromptInstructionInvoker {
            inner: gateway,
            instruction,
        };
        let mut accounted = compute_probabilistic_stage(config, contract, &mut invoker, emitter)?;
        attempts_total = attempts_total.saturating_add(accounted.report.attempts);
        repairs_total = repairs_total.saturating_add(accounted.report.format_repairs);
        all_invocations.extend(accounted.model_invocations);

        if accounted.report.taxonomy == Some(stage_runner::FailureTaxonomy::BudgetDailyCeiling) {
            return Err(PlanningError::DailyCeiling);
        }
        let output = accounted.output.ok_or_else(|| {
            PlanningError::Validation("probabilistic stage has no output".to_owned())
        })?;

        match validate_tickets_decomposition(parent, &output) {
            Ok(()) => {
                accounted.report.attempts = attempts_total;
                accounted.report.format_repairs = repairs_total;
                accounted.model_invocations = all_invocations;
                accounted.output = Some(output.clone());
                return Ok((accounted, output));
            }
            Err(error) => {
                if repairs_total >= TICKETS_GRAMMAR_MAX_REPAIRS {
                    return Err(error);
                }
                repairs_total = repairs_total.saturating_add(1);
                last_error = Some(error.to_string());
            }
        }
    }
}

/// Validates a tickets-stage output against the N7a member grammar using the
/// execution admission parser itself, so planning and admission can never
/// disagree about conformance.
fn validate_tickets_decomposition(parent: &str, output: &str) -> Result<(), PlanningError> {
    let members =
        crate::execution::tickets::members(parent, output.as_bytes()).map_err(|error| {
            PlanningError::Validation(format!(
                "feature ticket document violates the member grammar for parent {parent}: {error}"
            ))
        })?;
    for member in &members {
        crate::execution::tickets::validate_feature_ticket(&member.bytes).map_err(|error| {
            PlanningError::Validation(format!(
                "feature ticket {} is malformed for parent {parent}: {error}",
                member.id
            ))
        })?;
    }
    Ok(())
}

/// The deterministic clarification-batching instruction appended to every
/// critique-stage prompt (gap #74). The pinned critique skill names only the
/// blocking `DEFECT: needs-clarification:` form; this instruction extends it
/// at runtime (same precedent as the tickets grammar) so a HOLD enumerates
/// EVERY residual open question and one operator round can answer them all.
fn critique_clarification_instruction() -> String {
    "\n\nCLARIFICATION BATCHING (deterministic; one operator round must answer every \
     open question):\n\
     When your verdict is HOLD, enumerate EVERY unresolved open question about the \
     request in this response — never only the first one found.\n\
     - A question that blocks the plan MUST be a defect line of the exact form \
     `DEFECT: needs-clarification: <question>`.\n\
     - Every other (residual, non-blocking) open question MUST appear on its own \
     line of the exact form `needs-clarification: <question>`, stated together \
     with the finding it derives from on that same line."
        .to_owned()
}

/// The operator-guidance instruction appended to a product-stage prompt on a
/// member retry: the operator's REJECTED disposition from the prior attempt,
/// framed as binding clarifications so the front door does not bounce the
/// same questions again (same runtime-instruction precedent as the tickets
/// grammar and clarification batching).
fn operator_guidance_instruction(guidance: &str) -> String {
    format!(
        "\n\nOPERATOR GUIDANCE (binding; recorded on the evidence chain as the prior \
         attempt's disposition):\n\
         The operator has already ruled on the questions answered below. Treat these \
         answers as authoritative clarifications of the request. Do NOT raise a \
         clarification question that these answers settle.\n\n{guidance}"
    )
}

/// Appends a deterministic instruction to each stage prompt while delegating
/// accounting untouched (tickets grammar, SALSA-2-15; clarification
/// batching, gap #74).
struct PromptInstructionInvoker<'a, G> {
    inner: &'a mut G,
    instruction: String,
}
impl<G: GatewayInvoker> GatewayInvoker for PromptInstructionInvoker<'_, G> {
    fn invoke(&mut self, prompt: &str) -> Result<GatewayReply, InvocationFailure> {
        self.inner.invoke(&format!("{prompt}{}", self.instruction))
    }
}
impl<G: AccountedGatewayInvoker> AccountedGatewayInvoker for PromptInstructionInvoker<'_, G> {
    fn take_accounting(&mut self) -> GatewayAccounting {
        self.inner.take_accounting()
    }
}

pub async fn execute_stage<G: AccountedGatewayInvoker>(
    request: StageExecutionRequest,
    gateway: &mut G,
    telemetry: Option<&Telemetry>,
    workflow_span: Option<&SpanScope>,
    request_ref: &RequestReference,
    store: &ArtifactStore,
) -> Result<StageExecutionResult, PlanningError> {
    let started_at = Utc::now();
    let mut contract = load_contract(&request.invocation.contract_root, request.name)?;
    contract.request_id = request.invocation.request.request.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    let mut artifacts = request.artifacts;
    let mut classified_risk = None;
    let mut decision = None;
    let mut commit_only_violations = Vec::new();
    let mut emitter = CaptureEmitter::default();
    let (report, stage_artifacts, output, invocations) = match request.name {
        StageName::IntakeClassify => {
            let classification = intake::classify_landed_request_with_root(
                request.invocation.request.request.request_type,
                &request.invocation.request.request.targets,
                &request.invocation.repository_root,
            )?;
            classified_risk = Some(classification.tier);
            artifacts.insert(
                "request-envelope.v0".to_owned(),
                put_json(store, &request.invocation.request.request).await?,
            );
            let risk_ref = put_json(store, &classification.tier.as_str()).await?;
            artifacts.insert("risk-tier.v0".to_owned(), risk_ref.clone());
            decision = Some(PolicyDecision {
                decision: if classification.tier == RiskTier::T3 {
                    PolicyDecisionValue::HumanApprovalRequired
                } else {
                    PolicyDecisionValue::AutoProceed
                },
                rule: format!("{}@{}", classification.rule, POLICY_VERSION),
                at: Utc::now(),
            });
            (
                deterministic_report(StageVerdict::Pass),
                vec![risk_ref],
                None,
                Vec::new(),
            )
        }
        StageName::ContextSnapshot => {
            substitute_inputs(&mut contract, &artifacts)?;
            // Gap #59: intake pins a commit, but nothing advances the
            // checkout clone this stage reads. Align the clone to the
            // request's pinned sha before any filesystem read, so the pin
            // and the materialization can never diverge.
            crate::checkout::align_pinned_checkout(
                &request.invocation.pinned_checkout,
                &request.invocation.request.target_refs,
            )
            .map_err(PlanningError::Configuration)?;
            let staged = StagedInputs::materialize(store, &contract).await?;
            let config = staged.runner_config(&request.invocation.repository_root);
            let snapshot = run_context_snapshot_stage(
                &config,
                &contract,
                &request.invocation.pinned_checkout,
                request.invocation.request.context_budget_bytes,
                &mut emitter,
            )?;
            drop(staged);
            // The snapshot generators precompute content addresses; the store
            // is the durability authority, so its digest must agree (N4).
            let repomap_ref = put_bytes(store, &snapshot.repomap.bytes, MEDIA_TYPE_PLAIN).await?;
            ensure_expected_digest(&snapshot.repomap.artifact_ref, &repomap_ref)?;
            let source_ref =
                put_bytes(store, &snapshot.source_context.bytes, MEDIA_TYPE_PLAIN).await?;
            ensure_expected_digest(&snapshot.source_context.artifact_ref, &source_ref)?;
            artifacts.insert("repomap.v2".to_owned(), repomap_ref.clone());
            artifacts.insert("source-context.v1".to_owned(), source_ref.clone());
            // Seed first-review sentinels so the first critique pass resolves
            // its scoped re-review inputs to an explicit "full review" signal.
            artifacts.insert(
                GATE_FINDINGS_ARTIFACT.to_owned(),
                put_bytes(store, FIRST_REVIEW_FINDINGS.as_bytes(), MEDIA_TYPE_PLAIN).await?,
            );
            artifacts.insert(
                PLAN_DIFF_ARTIFACT.to_owned(),
                put_bytes(store, FIRST_REVIEW_DIFF.as_bytes(), MEDIA_TYPE_PLAIN).await?,
            );
            (
                emitter.take()?,
                vec![repomap_ref, source_ref],
                None,
                Vec::new(),
            )
        }
        _ => {
            // The product front door's brief joins the architect's inputs
            // dynamically: the architect contract is shared with the program
            // decomposition run (which has no product stage), so the brief
            // cannot be a static contract input without breaking that run.
            if request.name == StageName::Architect {
                contract.inputs.push(StageInput {
                    name: "product-brief".to_owned(),
                    artifact_ref: "product-brief.v1".to_owned(),
                });
            }
            substitute_inputs(&mut contract, &artifacts)?;
            let risk = request.risk_tier.ok_or_else(|| {
                PlanningError::Validation("probabilistic stage has no classified risk".to_owned())
            })?;
            decision = Some(
                evaluate(WorkflowType::PlanningLoop, risk, request.name, Utc::now())
                    .map_err(|e| PlanningError::Contract(e.to_string()))?,
            );
            let staged = StagedInputs::materialize(store, &contract).await?;
            let config = staged.runner_config(&request.invocation.repository_root);
            // SALSA-2-15 dogfood glue: the N7a decomposition grammar
            // (execution::tickets) is enforced at execution admission, but the
            // hash-pinned tickets skill predates its ratification. Communicate
            // the grammar deterministically and validate the output with the
            // admission parser so a nonconformant decomposition fails at
            // planning time instead of surfacing later as an unexecutable
            // artifact.
            let parent_ticket = if request.name == StageName::Tickets {
                parent_ticket_identifier(&request.invocation.request.request)
            } else {
                None
            };
            let (accounted, output) = if let Some(parent) = parent_ticket.as_deref() {
                run_tickets_with_grammar_repair(&config, &contract, parent, gateway, &mut emitter)?
            } else {
                let instruction = match request.name {
                    StageName::Architect => {
                        Some(sandbox::committed_toolchain().planning_prompt_block())
                    }
                    StageName::Critique => Some(critique_clarification_instruction()),
                    StageName::Product => request
                        .invocation
                        .request
                        .operator_guidance
                        .as_deref()
                        .map(operator_guidance_instruction),
                    _ => None,
                };
                let accounted = if let Some(instruction) = instruction {
                    let mut invoker = PromptInstructionInvoker {
                        inner: gateway,
                        instruction,
                    };
                    compute_probabilistic_stage(&config, &contract, &mut invoker, &mut emitter)?
                } else {
                    compute_probabilistic_stage(&config, &contract, gateway, &mut emitter)?
                };
                // SALSA-3-04: a daily-ceiling refusal produced no output and
                // must terminate the workflow as its own typed failure, not as
                // a generic missing-output validation error.
                if accounted.report.taxonomy
                    == Some(stage_runner::FailureTaxonomy::BudgetDailyCeiling)
                {
                    return Err(PlanningError::DailyCeiling);
                }
                let output = accounted.output.clone().ok_or_else(|| {
                    PlanningError::Validation("probabilistic stage has no output".to_owned())
                })?;
                (accounted, output)
            };
            drop(staged);
            // Gap #56: deterministic commit-only member lint over the
            // rendered decomposition. Violations ride the execution result;
            // the planning machine turns them into the terminal
            // `commit-only-lint` escalation.
            if request.name == StageName::Tickets {
                commit_only_violations =
                    crate::member_lint::lint_decomposition(parent_ticket.as_deref(), &output);
            }
            if request.name == StageName::Revise {
                let diff = plan_revision_diff(
                    store,
                    artifacts.get("plan.v1").map(String::as_str),
                    &output,
                )
                .await?;
                artifacts.insert(
                    PLAN_DIFF_ARTIFACT.to_owned(),
                    put_bytes(store, diff.as_bytes(), MEDIA_TYPE_PLAIN).await?,
                );
            }
            let output_ref = put_bytes(
                store,
                output.as_bytes(),
                stage_output_media_type(request.name)?,
            )
            .await?;
            for logical in &contract.expected_outputs {
                artifacts.insert(logical.clone(), output_ref.clone());
            }
            // Gate findings are stored as a header-wrapped copy: downstream
            // stages learn which gate produced them, and the bytes stay
            // distinct from the verbatim evaluator artifact (the gateway
            // rejects duplicate artifact ids within one invocation).
            if matches!(request.name, StageName::Critique | StageName::HappyGate) {
                let findings = format!(
                    "GATE FINDINGS from the {} stage (verbatim evaluator output follows):\n\n{output}",
                    request.name.as_str()
                );
                artifacts.insert(
                    GATE_FINDINGS_ARTIFACT.to_owned(),
                    put_bytes(store, findings.as_bytes(), MEDIA_TYPE_PLAIN).await?,
                );
            }
            (
                accounted.report,
                vec![output_ref],
                Some(output),
                accounted.model_invocations,
            )
        }
    };
    let _span = telemetry.zip(workflow_span).and_then(|(t, parent)| {
        StageId::from_bytes(*contract.stage_id.as_bytes())
            .map(|id| t.stage_span(parent, request_ref, &StageReference::new(id, contract.name)))
    });
    let defects = output.as_deref().map(named_defects).unwrap_or_default();
    let residual_clarifications = if request.name == StageName::Critique {
        output
            .as_deref()
            .map(residual_clarification_findings)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let record = record(
        &contract,
        report,
        started_at,
        Utc::now(),
        StageRecordContent {
            artifacts: stage_artifacts,
            defects,
            invocations,
            pre_failure: None,
        },
    );
    Ok(StageExecutionResult {
        record,
        artifacts,
        policy_decision: decision,
        classified_risk,
        route_on_hold: contract.verdict_spec.route_on_hold,
        max_loops: contract.verdict_spec.max_loops,
        commit_only_violations,
        residual_clarifications,
    })
}

pub fn fallback_failed_stage(request: &StageExecutionRequest, detail: String) -> FailedStage {
    let deterministic = matches!(
        request.name,
        StageName::IntakeClassify | StageName::ContextSnapshot
    );
    let verdict_kind = match request.name {
        StageName::IntakeClassify | StageName::ContextSnapshot => VerdictKind::PassFail,
        StageName::Product | StageName::Critique | StageName::HappyGate => VerdictKind::GoHold,
        _ => VerdictKind::ReportOnly,
    };
    let started_at = Utc::now();
    FailedStage {
        record: StageRecord {
            stage_id: Uuid::now_v7(),
            name: request.name,
            kind: if deterministic {
                StageKind::Deterministic
            } else {
                StageKind::Probabilistic
            },
            verdict_kind,
            verdict: failing_verdict(verdict_kind),
            defects: Some(vec![detail.clone()]),
            started_at,
            ended_at: Utc::now(),
            attempts: 1,
            format_repairs: (!deterministic).then_some(0),
            execution_plane: None,
            artifacts: Some(Vec::new()),
            pre_invocation_failure: (!deterministic)
                .then_some(contracts::PreInvocationFailure::DispatchTimeout),
            model_invocations: None,
        },
        detail,
    }
}

pub fn failed_stage(
    request: &StageExecutionRequest,
    detail: String,
    accounting: GatewayAccounting,
) -> Result<FailedStage, PlanningError> {
    let mut contract = load_contract(&request.invocation.contract_root, request.name)?;
    contract.request_id = request.invocation.request.request.id;
    contract.stage_id = execution_stage_id(contract.stage_id, request.sequence);
    let verdict = failing_verdict(contract.verdict_spec.kind);
    let started_at = Utc::now();
    // SALSA-3-04: a daily-ceiling refusal is a typed budget admission
    // refusal on the evidence chain (the frozen `pre_invocation_failure`
    // enum is closed; `budget-admission-refused` is its admission class),
    // never a dispatch timeout.
    let pre_failure = (contract.kind == StageKind::Probabilistic
        && accounting.model_invocations.is_empty())
    .then(|| {
        if detail == DAILY_CEILING_DEFECT {
            contracts::PreInvocationFailure::BudgetAdmissionRefused
        } else {
            contracts::PreInvocationFailure::DispatchTimeout
        }
    });
    let report = RunReport {
        verdict,
        attempts: 1,
        format_repairs: 0,
        pre_invocation_budget_refusal: false,
        taxonomy: None,
        output: None,
    };
    let record = record(
        &contract,
        report,
        started_at,
        Utc::now(),
        StageRecordContent {
            artifacts: Vec::new(),
            defects: vec![detail.clone()],
            invocations: accounting.model_invocations,
            pre_failure,
        },
    );
    Ok(FailedStage { record, detail })
}

/// The stage content a `record` call writes onto its [`StageRecord`]
/// besides the contract and run report: emitted artifacts, named defects,
/// model invocations, and any failure the caller determined before
/// invocation. Bundled so `record` keeps a readable, clippy-clean argument
/// list while carrying the two producer timestamps separately.
pub(crate) struct StageRecordContent {
    pub artifacts: Vec<String>,
    pub defects: Vec<String>,
    pub invocations: Vec<contracts::ModelInvocation>,
    pub pre_failure: Option<contracts::PreInvocationFailure>,
}

/// Builds a `StageRecord` with the stage's producer-measured timing.
///
/// `started_at` is captured before the stage runs and `ended_at` after it,
/// so `ended_at - started_at` is the truthful stage elapsed time.
///
/// GATE-1 (MAMBO-8163-01-F1) enumeration result: `workflow::record` is
/// `pub(crate)` and every caller lives in the three owned files
/// (`workflow.rs`, `decomposition.rs`, `program.rs`). `StageRecord` already
/// declares distinct required `started_at` / `ended_at: DateTime<Utc>`
/// fields (in `crates/contracts`, frozen since the v0 evidence schema), so
/// this change does not alter the serialized envelope shape: historical
/// pre-change records always serialized both fields and continue to
/// deserialize without a serde alias/default shim. No out-of-scope source
/// reference blocks the change.
pub(crate) fn record(
    contract: &StageContract,
    report: RunReport,
    started_at: DateTime<Utc>,
    ended_at: DateTime<Utc>,
    content: StageRecordContent,
) -> StageRecord {
    StageRecord {
        stage_id: contract.stage_id,
        name: contract.name,
        kind: contract.kind,
        verdict_kind: contract.verdict_spec.kind,
        verdict: report.verdict,
        defects: (!content.defects.is_empty()).then_some(content.defects),
        started_at,
        ended_at,
        attempts: report.attempts,
        format_repairs: (contract.kind == StageKind::Probabilistic)
            .then_some(report.format_repairs),
        execution_plane: contract.execution_plane.map(|p| p.as_str().to_owned()),
        artifacts: Some(content.artifacts),
        pre_invocation_failure: content.pre_failure.or_else(|| {
            report
                .pre_invocation_budget_refusal
                .then_some(contracts::PreInvocationFailure::BudgetAdmissionRefused)
        }),
        model_invocations: (!content.invocations.is_empty()).then_some(content.invocations),
    }
}
pub(crate) fn deterministic_report(verdict: StageVerdict) -> RunReport {
    RunReport {
        verdict,
        attempts: 1,
        format_repairs: 0,
        pre_invocation_budget_refusal: false,
        taxonomy: None,
        output: None,
    }
}
#[derive(Default)]
pub(crate) struct CaptureEmitter {
    report: Option<RunReport>,
}
impl CaptureEmitter {
    pub(crate) fn take(self) -> Result<RunReport, PlanningError> {
        self.report
            .ok_or_else(|| PlanningError::Validation("stage emitted no terminal report".to_owned()))
    }
}
impl StageEmitter for CaptureEmitter {
    fn emit_stage_end(&mut self, report: &RunReport) {
        self.report = Some(report.clone());
    }
}

pub(crate) fn load_contract(root: &Path, name: StageName) -> Result<StageContract, PlanningError> {
    let path = root.join(format!("{}.v0.json", name.as_str()));
    let bytes = fs::read(&path)
        .map_err(|e| PlanningError::Contract(format!("failed to load {}: {e}", path.display())))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| PlanningError::Contract(format!("invalid {}: {e}", path.display())))
}
pub(crate) fn substitute_inputs(
    contract: &mut StageContract,
    artifacts: &BTreeMap<String, String>,
) -> Result<(), PlanningError> {
    for input in &mut contract.inputs {
        input.artifact_ref = artifacts.get(&input.artifact_ref).cloned().ok_or_else(|| {
            PlanningError::Contract(format!(
                "{} input {} has no concrete artifact",
                contract.name.as_str(),
                input.name
            ))
        })?;
    }
    Ok(())
}
fn exhausted(
    name: StageName,
    route_on_hold: Option<StageName>,
    max_loops: Option<u8>,
    count: u32,
) -> Result<bool, PlanningError> {
    if route_on_hold != Some(StageName::Revise) {
        return Err(PlanningError::Contract(format!(
            "{} HOLD does not route to revise",
            name.as_str()
        )));
    }
    let limit = max_loops.filter(|v| *v > 0).ok_or_else(|| {
        PlanningError::Contract(format!("{} has no positive max_loops", name.as_str()))
    })?;
    Ok(count >= u32::from(limit))
}
pub(crate) fn execution_stage_id(template: Uuid, sequence: u32) -> Uuid {
    let mut bytes = *template.as_bytes();
    bytes[12..16].copy_from_slice(&sequence.to_be_bytes());
    Uuid::from_bytes(bytes)
}
pub(crate) fn named_defects(output: &str) -> Vec<String> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("DEFECT: ").map(str::to_owned))
        .collect()
}
pub(crate) fn failing_verdict(kind: VerdictKind) -> StageVerdict {
    match kind {
        VerdictKind::PassFail => StageVerdict::Fail,
        VerdictKind::GoHold => StageVerdict::Hold,
        VerdictKind::ReportOnly => StageVerdict::Report,
    }
}
pub(crate) fn pending() -> EvidenceOutcome {
    EvidenceOutcome {
        status: OutcomeStatus::Pending,
        acceptance_basis: None,
        measures: None,
        escalation: None,
    }
}
/// SALSA-2-12 N5: gate exhaustion always yields an escalated outcome the
/// frozen schema can represent. When the final critique named no `DEFECT:`
/// lines, the single canonical entry below is synthesized (deterministic,
/// greppable prefix) — the schema's `minItems: 1` is satisfied by evidence
/// of the defect-less exhaustion itself, never by relaxing the schema.
pub(crate) fn escalated(gate: &str, iterations: u32, defects: Vec<String>) -> EvidenceOutcome {
    let defects = if defects.is_empty() {
        vec![format!(
            "exhaustion-without-named-defects: {gate} exhausted after {iterations} iterations"
        )]
    } else {
        defects
    };
    EvidenceOutcome {
        status: OutcomeStatus::Escalated,
        acceptance_basis: None,
        measures: None,
        escalation: Some(EscalationRecord {
            gate: gate.to_owned(),
            iterations,
            defects,
        }),
    }
}
/// A product-stage HOLD is a clarification bounce for the submitter. The
/// defects are the numbered questions (one `DEFECT:` line each). A HOLD that
/// named no questions violates the skill contract; a canonical entry records
/// that so the schema's `minItems: 1` is satisfied by evidence of the
/// defective bounce itself.
pub(crate) fn clarification_escalation(questions: Vec<String>) -> EvidenceOutcome {
    let defects = if questions.is_empty() {
        vec![
            "clarification-without-named-questions: the product stage held the ticket \
             without naming specific questions; amend the ticket with explicit users, \
             success criteria, and scope, then resubmit"
                .to_owned(),
        ]
    } else {
        questions
    };
    EvidenceOutcome {
        status: OutcomeStatus::Escalated,
        acceptance_basis: None,
        measures: None,
        escalation: Some(EscalationRecord {
            gate: PRODUCT_CLARIFICATION_GATE.to_owned(),
            iterations: 1,
            defects,
        }),
    }
}
/// Reads the previous plan from the artifact store and diffs it against the revision.
async fn plan_revision_diff(
    store: &ArtifactStore,
    previous_ref: Option<&str>,
    revised: &str,
) -> Result<String, PlanningError> {
    let Some(reference) = previous_ref else {
        return Ok(FIRST_REVIEW_DIFF.to_owned());
    };
    if !reference.starts_with("sha256:") {
        return Err(PlanningError::Contract(
            "plan artifact is not content addressed".to_owned(),
        ));
    }
    let artifact = store
        .get(reference)
        .await?
        .ok_or_else(|| PlanningError::MissingArtifact(reference.to_owned()))?;
    let previous = String::from_utf8(artifact.content)
        .map_err(|_| PlanningError::Validation("previous plan is not valid UTF-8".to_owned()))?;
    Ok(line_diff(&previous, revised))
}

/// Deterministic LCS line diff: `- ` removed, `+ ` added, hunks separated by
/// `@@` headers carrying one-based old/new line positions. Falls back to a
/// whole-document marker when the inputs are too large to diff.
fn line_diff(previous: &str, revised: &str) -> String {
    const MAX_CELLS: usize = 4_000_000;
    let old: Vec<&str> = previous.lines().collect();
    let new: Vec<&str> = revised.lines().collect();
    if old.len().saturating_mul(new.len()) > MAX_CELLS {
        return "REVISION TOO LARGE TO DIFF: treat the entire revised plan as changed.".to_owned();
    }
    let mut table = vec![vec![0_u32; new.len() + 1]; old.len() + 1];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i][j] = if old[i] == new[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    let mut lines = Vec::new();
    let (mut i, mut j) = (0_usize, 0_usize);
    let mut in_hunk = false;
    while i < old.len() || j < new.len() {
        let take_old = i < old.len()
            && (j >= new.len() || (old[i] != new[j] && table[i + 1][j] >= table[i][j + 1]));
        let take_new = !take_old && j < new.len() && (i >= old.len() || old[i] != new[j]);
        if take_old || take_new {
            if !in_hunk {
                lines.push(format!("@@ old line {} / new line {} @@", i + 1, j + 1));
                in_hunk = true;
            }
            if take_old {
                lines.push(format!("- {}", old[i]));
                i += 1;
            } else {
                lines.push(format!("+ {}", new[j]));
                j += 1;
            }
        } else {
            in_hunk = false;
            i += 1;
            j += 1;
        }
    }
    if lines.is_empty() {
        "REVISION PRODUCED NO TEXTUAL CHANGES.".to_owned()
    } else {
        lines.join("\n")
    }
}

pub(crate) async fn put_json(
    store: &ArtifactStore,
    value: &impl Serialize,
) -> Result<String, PlanningError> {
    let bytes = serde_json::to_vec(value).map_err(|e| PlanningError::Validation(e.to_string()))?;
    put_bytes(store, &bytes, MEDIA_TYPE_JSON).await
}
pub(crate) async fn put_bytes(
    store: &ArtifactStore,
    bytes: &[u8],
    media_type: &str,
) -> Result<String, PlanningError> {
    Ok(store
        .put(bytes, media_type, artifact_store::Provenance::Factory)
        .await?)
}

/// SALSA-2-17 N1: when the terminal envelope's computed `budget_utilization`
/// exceeds 1.0 — the final gateway call's metered cost landed past the budget
/// line, since admission is checked before a call and cost is known only
/// after — record the single budget-overshoot policy exception the frozen
/// schema models, so the evidence stays recordable. Utilization at or below
/// 1.0 returns `None`, keeping non-overshoot envelopes byte-identical to the
/// pre-exception assembly. Nothing is clamped or capped here: utilization
/// above the 2.0 schema ceiling still fails closed in validation (N2).
pub(crate) fn budget_overshoot_exceptions(
    model_spend_usd: f64,
    budget_usd: f64,
    budget_utilization: f64,
    at: DateTime<Utc>,
) -> Option<Vec<PolicyException>> {
    (budget_utilization > 1.0).then(|| {
        vec![PolicyException {
            kind: ExceptionKind::BudgetOvershoot,
            detail: format!(
                "model spend ${model_spend_usd:.2} exceeded budget ${budget_usd:.2} \
                 (utilization {budget_utilization:.4}); final call completed past \
                 the admission check"
            ),
            at,
        }]
    })
}

pub fn validate_terminal_envelope(envelope: &EvidenceEnvelope) -> Result<Vec<u8>, PlanningError> {
    if envelope.provenance.workflow_version != WORKFLOW_VERSION
        || envelope.provenance.policy_version != POLICY_VERSION
    {
        return Err(PlanningError::Validation(
            "incorrect workflow or policy version".to_owned(),
        ));
    }
    for (index, stage) in envelope.stages.iter().enumerate() {
        if stage.name == StageName::HappyGate
            && !index
                .checked_sub(1)
                .and_then(|i| envelope.stages.get(i))
                .is_some_and(|p| p.name == StageName::Critique && p.verdict == StageVerdict::Go)
        {
            return Err(PlanningError::Validation(
                "happy-gate must immediately follow critique GO".to_owned(),
            ));
        }
        if stage.name == StageName::Tickets
            && !index
                .checked_sub(1)
                .and_then(|i| envelope.stages.get(i))
                .is_some_and(|p| p.name == StageName::HappyGate && p.verdict == StageVerdict::Go)
        {
            return Err(PlanningError::Validation(
                "tickets must immediately follow happy-gate GO".to_owned(),
            ));
        }
        if stage.name == StageName::Revise
            && !envelope
                .stages
                .get(index + 1)
                .is_some_and(|s| s.name == StageName::Critique)
            && !(envelope.outcome.status == OutcomeStatus::Abandoned
                && index + 1 == envelope.stages.len())
        {
            return Err(PlanningError::Validation(
                "revise must be followed by critique".to_owned(),
            ));
        }
    }
    let bytes =
        serde_json::to_vec(envelope).map_err(|e| PlanningError::Validation(e.to_string()))?;
    evidence::validate_envelope(&bytes).map_err(|e| PlanningError::Validation(e.to_string()))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{
        EVIDENCE_SCHEMA_VERSION, Economics, EvidenceEnvelope, EvidenceOutcome, ExceptionKind,
        OutcomeStatus, POLICY_VERSION, Phase, PlanResumeSeed, PlanningError, PlanningMachine,
        PlanningRequest, PolicyRecord, Provenance, RequestEnvelope, ResolvedPlanningInvocation,
        RiskTier, StageExecutionResult, StageKind, StageRecord, StageVerdict, TrustedRuntimeConfig,
        VerdictKind, WORKFLOW_VERSION, budget_overshoot_exceptions, ensure_expected_digest,
        escalated, line_diff, stage_output_media_type, validate_terminal_envelope,
    };
    use chrono::{DateTime, Utc};
    use contracts::StageName;
    use serde_json::json;
    use std::{collections::BTreeMap, path::PathBuf};
    use uuid::Uuid;

    /// A fixed assembly timestamp so fixture bytes are deterministic.
    fn assembled_at() -> DateTime<Utc> {
        "2026-11-20T12:00:00Z".parse().expect("fixed timestamp")
    }

    /// MAMBO-8163-01-F1: `workflow::record` persists the caller-supplied
    /// start and end timestamps distinctly, so the recorded elapsed time
    /// (`ended_at - started_at`) is strictly positive — proven with a
    /// deterministic inter-timestamp delta and no `sleep`.
    #[test]
    fn record_persists_distinct_timestamps_with_positive_elapsed() {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repo root");
        let contract =
            super::load_contract(&repo_root.join("contracts/stages"), StageName::Tickets)
                .expect("tickets contract");
        let started_at: DateTime<Utc> = "2026-11-20T12:00:00Z".parse().expect("fixed timestamp");
        let ended_at = started_at + chrono::Duration::milliseconds(250);

        let record = super::record(
            &contract,
            super::deterministic_report(StageVerdict::Pass),
            started_at,
            ended_at,
            super::StageRecordContent {
                artifacts: Vec::new(),
                defects: Vec::new(),
                invocations: Vec::new(),
                pre_failure: None,
            },
        );

        assert_eq!(record.started_at, started_at);
        assert_eq!(record.ended_at, ended_at);
        assert!(record.ended_at - record.started_at > chrono::Duration::zero());
    }

    /// A minimal terminal envelope assembled exactly the way `finish` does:
    /// utilization computed from spend over budget, exceptions populated by
    /// `budget_overshoot_exceptions`, outcome untouched.
    fn terminal_envelope(model_spend_usd: f64, budget_usd: f64) -> EvidenceEnvelope {
        let budget_utilization = if budget_usd == 0.0 {
            0.0
        } else {
            model_spend_usd / budget_usd
        };
        let at = assembled_at();
        EvidenceEnvelope {
            schema_version: EVIDENCE_SCHEMA_VERSION.to_owned(),
            request_id: Uuid::parse_str("01900000-0000-7000-8000-000000000111").unwrap(),
            provenance: Provenance {
                workflow_version: WORKFLOW_VERSION.to_owned(),
                policy_version: POLICY_VERSION.to_owned(),
                skill_versions: None,
                context_sources: None,
                target_refs: None,
            },
            stages: vec![StageRecord {
                stage_id: Uuid::parse_str("01900000-0000-7000-8000-000000000222").unwrap(),
                name: StageName::IntakeClassify,
                kind: StageKind::Deterministic,
                verdict_kind: VerdictKind::ReportOnly,
                verdict: StageVerdict::Report,
                defects: None,
                started_at: at,
                ended_at: at,
                attempts: 1,
                format_repairs: None,
                execution_plane: None,
                artifacts: None,
                pre_invocation_failure: None,
                model_invocations: None,
            }],
            compensations: None,
            checks: None,
            policy: PolicyRecord {
                risk_tier: RiskTier::T0,
                tier_raised: None,
                decisions: Vec::new(),
                exceptions: budget_overshoot_exceptions(
                    model_spend_usd,
                    budget_usd,
                    budget_utilization,
                    at,
                ),
            },
            economics: Economics {
                model_cost_usd: model_spend_usd,
                imputed_cost_usd: None,
                execution_seconds: None,
                human_review_seconds: None,
                budget_utilization,
            },
            decisions: None,
            release: None,
            outcome: EvidenceOutcome {
                status: OutcomeStatus::Abandoned,
                acceptance_basis: None,
                measures: None,
                escalation: None,
            },
        }
    }

    #[test]
    fn overshoot_within_window_emits_one_exception_and_validates() {
        let envelope = terminal_envelope(5.21, 5.00);
        let exceptions = envelope
            .policy
            .exceptions
            .as_ref()
            .expect("overshoot emits exceptions");
        assert_eq!(exceptions.len(), 1);
        assert_eq!(exceptions[0].kind, ExceptionKind::BudgetOvershoot);
        assert_eq!(
            exceptions[0].detail,
            "model spend $5.21 exceeded budget $5.00 (utilization 1.0420); \
             final call completed past the admission check"
        );
        assert_eq!(exceptions[0].at, assembled_at());
        // N3: the exception legalizes the envelope without masking outcome.
        assert_eq!(envelope.outcome.status, OutcomeStatus::Abandoned);
        validate_terminal_envelope(&envelope).expect("overshoot envelope validates");
    }

    #[test]
    fn overshoot_window_top_boundary_validates() {
        let envelope = terminal_envelope(10.0, 5.0);
        assert!((envelope.economics.budget_utilization - 2.0).abs() < f64::EPSILON);
        assert!(envelope.policy.exceptions.is_some());
        validate_terminal_envelope(&envelope).expect("utilization 2.0 is within the window");
    }

    #[test]
    fn non_overshoot_assembly_keeps_exceptions_absent_and_bytes_identical() {
        for (spend, budget) in [(0.0, 0.0), (5.0, 5.0), (0.4, 20.0)] {
            let envelope = terminal_envelope(spend, budget);
            assert!(envelope.policy.exceptions.is_none());
            validate_terminal_envelope(&envelope).expect("non-overshoot envelope validates");
            let bytes = serde_json::to_vec(&envelope).unwrap();
            assert!(!String::from_utf8(bytes).unwrap().contains("exceptions"));
        }
        // Fixture bytes of the policy record match pre-change output exactly:
        // the absent `exceptions` field is never serialized.
        let policy = terminal_envelope(0.4, 20.0).policy;
        assert_eq!(
            serde_json::to_string(&policy).unwrap(),
            r#"{"risk_tier":"T0","decisions":[]}"#
        );
    }

    #[test]
    fn utilization_above_schema_ceiling_still_fails_closed() {
        let envelope = terminal_envelope(12.0, 5.0);
        // The exception is emitted, not clamped away — and the frozen schema
        // ceiling still rejects the envelope.
        assert!(envelope.policy.exceptions.is_some());
        assert!(envelope.economics.budget_utilization > 2.0);
        let error = validate_terminal_envelope(&envelope).expect_err("must fail closed");
        assert!(
            error
                .to_string()
                .contains("economics values are outside schema bounds")
        );
    }

    #[test]
    fn defectless_exhaustion_synthesizes_canonical_defect_and_validates() {
        // N5: a gate that exhausts max_loops with no named DEFECT: lines must
        // still persist an escalated envelope; the canonical synthesized entry
        // satisfies the frozen schema's minItems: 1 escalation shape.
        let outcome = escalated("happy-gate", 3, Vec::new());
        assert_eq!(outcome.status, OutcomeStatus::Escalated);
        let escalation = outcome.escalation.as_ref().expect("escalation recorded");
        assert_eq!(
            (escalation.gate.as_str(), escalation.iterations),
            ("happy-gate", 3)
        );
        assert_eq!(
            escalation.defects,
            ["exhaustion-without-named-defects: happy-gate exhausted after 3 iterations"]
        );
        let mut envelope = terminal_envelope(0.4, 20.0);
        envelope.outcome = outcome;
        validate_terminal_envelope(&envelope)
            .expect("defect-less escalated envelope is schema-valid");
    }

    #[test]
    fn defectful_exhaustion_preserves_named_defects_unchanged() {
        let outcome = escalated(
            "critique",
            3,
            vec!["final critique".to_owned(), "second defect".to_owned()],
        );
        assert_eq!(outcome.status, OutcomeStatus::Escalated);
        let escalation = outcome.escalation.as_ref().expect("escalation recorded");
        assert_eq!(escalation.defects, ["final critique", "second defect"]);
        let mut envelope = terminal_envelope(0.4, 20.0);
        envelope.outcome = outcome;
        validate_terminal_envelope(&envelope).expect("defect-ful escalated envelope validates");
    }

    /// A machine paused exactly where the live defect occurred: critique has
    /// gone GO (so `final_critique_defects` is empty) and two happy-gate
    /// holds have already been spent — the next hold exhausts the gate.
    fn machine_at_final_happy_hold() -> PlanningMachine {
        let request: RequestEnvelope = serde_json::from_value(json!({
            "schema_version": "request-envelope.v0",
            "id": "01900000-0000-7000-8000-000000000333",
            "created_at": "2026-11-20T12:00:00Z",
            "type": "plan",
            "requester": {"principal": "operator", "kind": "human"},
            "purpose": "Plan fixture",
            "targets": [{"repo": "fixture/repo", "ref": "HEAD", "paths": ["src/lib.rs"]}],
            "outcome": "Planning package",
            "risk": {"tier": "T0", "reversibility": "reversible"},
            "authority": {"max_credential_ttl_seconds": 300},
            "budgets": {"wall_time_seconds": 3600, "cost_usd": 20.0},
            "execution_profile": {"plane_requirements": ["linux-container"]},
            "rollout_profile": "plan-only"
        }))
        .expect("typed request");
        PlanningMachine {
            invocation: ResolvedPlanningInvocation {
                request: PlanningRequest {
                    request,
                    target_refs: vec!["fixture/repo@0123456789abcdef".to_owned()],
                    checkout_ref: "fixture".to_owned(),
                    context_budget_bytes: 1_000_000,
                    operator_guidance: None,
                },
                pinned_checkout: PathBuf::new(),
                repository_root: PathBuf::new(),
                contract_root: PathBuf::new(),
            },
            phase: Phase::HappyGate,
            sequence: 8,
            risk: Some(RiskTier::T0),
            artifacts: BTreeMap::new(),
            stages: Vec::new(),
            decisions: Vec::new(),
            critique_holds: 0,
            happy_holds: 2,
            final_critique_defects: Vec::new(),
            final_residual_clarifications: Vec::new(),
            model_spend_usd: 0.0,
            outcome: None,
            resume: None,
        }
    }

    /// The exhausting happy-gate HOLD stage record, carrying the gate's own
    /// named defects (or none).
    fn exhausting_happy_hold(defects: Option<Vec<String>>) -> StageExecutionResult {
        let at = assembled_at();
        StageExecutionResult {
            record: StageRecord {
                stage_id: Uuid::parse_str("01900000-0000-7000-8000-000000000444").unwrap(),
                name: StageName::HappyGate,
                kind: StageKind::Probabilistic,
                verdict_kind: VerdictKind::GoHold,
                verdict: StageVerdict::Hold,
                defects,
                started_at: at,
                ended_at: at,
                attempts: 1,
                format_repairs: None,
                execution_plane: None,
                artifacts: None,
                pre_invocation_failure: None,
                model_invocations: None,
            },
            artifacts: BTreeMap::new(),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: Some(StageName::Revise),
            max_loops: Some(3),
            commit_only_violations: Vec::new(),
            residual_clarifications: Vec::new(),
        }
    }

    /// A completed stage result for `name` with the given verdict and
    /// defects, shaped the way `execute_stage` returns it.
    fn stage_result(
        name: StageName,
        verdict: StageVerdict,
        defects: Option<Vec<String>>,
    ) -> StageExecutionResult {
        let at = assembled_at();
        StageExecutionResult {
            record: StageRecord {
                stage_id: Uuid::parse_str("01900000-0000-7000-8000-000000000555").unwrap(),
                name,
                kind: StageKind::Probabilistic,
                verdict_kind: VerdictKind::GoHold,
                verdict,
                defects,
                started_at: at,
                ended_at: at,
                attempts: 1,
                format_repairs: None,
                execution_plane: None,
                artifacts: None,
                pre_invocation_failure: None,
                model_invocations: None,
            },
            artifacts: BTreeMap::new(),
            policy_decision: None,
            classified_risk: None,
            route_on_hold: None,
            max_loops: None,
            commit_only_violations: Vec::new(),
            residual_clarifications: Vec::new(),
        }
    }

    fn machine_at_phase(phase: Phase) -> PlanningMachine {
        let mut machine = machine_at_final_happy_hold();
        machine.phase = phase;
        machine.happy_holds = 0;
        machine
    }

    #[test]
    fn product_go_proceeds_to_architect() {
        let mut machine = machine_at_phase(Phase::Product);
        machine
            .apply(stage_result(StageName::Product, StageVerdict::Go, None))
            .expect("product GO applies");
        assert_eq!(machine.next_stage(), Some(StageName::Architect));
        assert!(machine.outcome.is_none());
    }

    #[test]
    fn product_hold_terminates_with_clarification_questions() {
        let questions = vec![
            "1. Which user-visible surface should expose the new export?".to_owned(),
            "2. Is CSV the only required format, or is JSON also in scope?".to_owned(),
        ];
        let mut machine = machine_at_phase(Phase::Product);
        machine
            .apply(stage_result(
                StageName::Product,
                StageVerdict::Hold,
                Some(questions.clone()),
            ))
            .expect("product HOLD applies");
        assert!(machine.next_stage().is_none(), "workflow is terminal");
        let outcome = machine.outcome.expect("terminal outcome recorded");
        assert_eq!(outcome.status, OutcomeStatus::Escalated);
        let escalation = outcome.escalation.expect("escalation recorded");
        assert_eq!(
            (escalation.gate.as_str(), escalation.iterations),
            (super::PRODUCT_CLARIFICATION_GATE, 1)
        );
        assert_eq!(escalation.defects, questions);
    }

    #[test]
    fn product_hold_without_questions_synthesizes_a_canonical_entry() {
        let mut machine = machine_at_phase(Phase::Product);
        machine
            .apply(stage_result(StageName::Product, StageVerdict::Hold, None))
            .expect("product HOLD applies");
        let outcome = machine.outcome.expect("terminal outcome recorded");
        let escalation = outcome.escalation.expect("escalation recorded");
        assert_eq!(escalation.defects.len(), 1);
        assert!(
            escalation.defects[0].starts_with("clarification-without-named-questions:"),
            "{:?}",
            escalation.defects
        );
    }

    #[test]
    fn residual_findings_keep_marker_lines_and_drop_defect_lines() {
        let output = "FINDING: naming is unsettled. needs-clarification: which prefix wins?\n\
            DEFECT: needs-clarification: blocking ambiguity in AC2\n\
            ordinary narration line\n\
            \t  FINDING: scope edge. needs-clarification: is the CLI in scope?  \n";
        let residuals = super::residual_clarification_findings(output);
        assert_eq!(
            residuals,
            vec![
                "FINDING: naming is unsettled. needs-clarification: which prefix wins?".to_owned(),
                "FINDING: scope edge. needs-clarification: is the CLI in scope?".to_owned(),
            ]
        );
    }

    /// Gap #74 AC1: the exhaustion escalation batches every residual open
    /// question after the blocking defects, and carries the stored
    /// request-envelope digest as a durable measure.
    #[test]
    fn critique_exhaustion_batches_residuals_and_carries_the_envelope_measure() {
        let blocking =
            vec!["DEFECT: needs-clarification: AC2 contradicts the targets list".to_owned()];
        let residuals = vec![
            "FINDING: naming is unsettled. needs-clarification: which prefix wins?".to_owned(),
        ];
        let mut machine = machine_at_phase(Phase::Critique);
        machine.critique_holds = 3;
        machine.artifacts.insert(
            "request-envelope.v0".to_owned(),
            "sha256:envelope-digest".to_owned(),
        );
        let mut result = stage_result(StageName::Critique, StageVerdict::Hold, Some(blocking));
        result.route_on_hold = Some(StageName::Revise);
        result.max_loops = Some(4);
        result.residual_clarifications = residuals;
        machine.apply(result).expect("exhausting critique applies");
        assert!(machine.next_stage().is_none(), "workflow is terminal");
        let outcome = machine.outcome.expect("terminal outcome recorded");
        assert_eq!(outcome.status, OutcomeStatus::Escalated);
        let escalation = outcome.escalation.expect("escalation recorded");
        assert_eq!(
            (escalation.gate.as_str(), escalation.iterations),
            ("critique", 4)
        );
        assert_eq!(
            escalation.defects,
            vec![
                "DEFECT: needs-clarification: AC2 contradicts the targets list".to_owned(),
                "residual-clarification: FINDING: naming is unsettled. \
                 needs-clarification: which prefix wins?"
                    .to_owned(),
            ]
        );
        assert_eq!(
            outcome.measures,
            Some(vec!["request-envelope: sha256:envelope-digest".to_owned()])
        );
    }

    /// Gap #74 AC3: a resumed snapshot routes to revise (not product) with
    /// the answered findings standing in for the first-review sentinel.
    #[test]
    fn resumed_snapshot_routes_to_revise_with_the_answered_findings() {
        let mut machine = machine_at_phase(Phase::Snapshot);
        machine
            .artifacts
            .insert("plan.v1".to_owned(), "sha256:prior-plan".to_owned());
        machine.resume = Some(super::ResumeState {
            answered_findings_digest: "sha256:answered".to_owned(),
            measures: vec!["resume-basis: HumanVerdict sha256:disposition".to_owned()],
            first_review_sentinels: None,
        });
        let mut result = stage_result(StageName::ContextSnapshot, StageVerdict::Pass, None);
        result.record.kind = StageKind::Deterministic;
        result.record.verdict_kind = VerdictKind::PassFail;
        result.artifacts.insert(
            "gate-findings.v1".to_owned(),
            "sha256:first-review-sentinel".to_owned(),
        );
        machine.apply(result).expect("resumed snapshot applies");
        assert_eq!(machine.next_stage(), Some(StageName::Revise));
        assert_eq!(
            machine
                .artifacts
                .get("gate-findings.v1")
                .map(String::as_str),
            Some("sha256:answered")
        );
        assert_eq!(
            machine.artifacts.get("plan.v1").map(String::as_str),
            Some("sha256:prior-plan")
        );
    }

    /// Gap #74 AC5: the resumed terminal carries the resume measures and
    /// attributes prior spend to the same request.
    #[test]
    fn resumed_terminal_merges_resume_measures_and_prior_spend() {
        let mut machine = machine_at_phase(Phase::Critique);
        machine.critique_holds = 3;
        machine.model_spend_usd = 1.25;
        machine.artifacts.insert(
            "request-envelope.v0".to_owned(),
            "sha256:envelope-digest".to_owned(),
        );
        machine.resume = Some(super::ResumeState {
            answered_findings_digest: "sha256:answered".to_owned(),
            measures: vec![
                "resume-basis: HumanVerdict sha256:disposition".to_owned(),
                "resume-pin: fixture/repo@feedfeedfeedfeed".to_owned(),
            ],
            first_review_sentinels: None,
        });
        let mut result = stage_result(
            StageName::Critique,
            StageVerdict::Hold,
            Some(vec![
                "DEFECT: needs-clarification: still ambiguous".to_owned(),
            ]),
        );
        result.route_on_hold = Some(StageName::Revise);
        result.max_loops = Some(4);
        result.record.model_invocations = Some(vec![contracts::ModelInvocation {
            provider: "fixture".to_owned(),
            model: "fixture-model".to_owned(),
            input_tokens: 10,
            cached_input_tokens: None,
            output_tokens: 10,
            cost_usd: Some(0.50),
            accounting: contracts::Accounting::GatewayMetered,
            imputation_method: None,
        }]);
        machine.apply(result).expect("exhausting critique applies");
        let envelope = machine.finish().expect("terminal envelope assembles");
        assert!((envelope.economics.model_cost_usd - 1.75).abs() < f64::EPSILON);
        assert_eq!(
            envelope.outcome.measures,
            Some(vec![
                "request-envelope: sha256:envelope-digest".to_owned(),
                "resume-basis: HumanVerdict sha256:disposition".to_owned(),
                "resume-pin: fixture/repo@feedfeedfeedfeed".to_owned(),
            ])
        );
    }

    /// A deterministic snapshot result shaped exactly the way
    /// `execute_stage` returns it: repomap, source context, and BOTH
    /// first-review sentinels seeded.
    fn snapshot_result() -> StageExecutionResult {
        let mut result = stage_result(StageName::ContextSnapshot, StageVerdict::Pass, None);
        result.record.kind = StageKind::Deterministic;
        result.record.verdict_kind = VerdictKind::PassFail;
        for (key, digest) in [
            ("repomap.v2", "sha256:repomap"),
            ("source-context.v1", "sha256:source-context"),
            ("gate-findings.v1", "sha256:first-review-findings"),
            ("plan-diff.v1", "sha256:first-review-diff"),
        ] {
            result.artifacts.insert(key.to_owned(), digest.to_owned());
        }
        result
    }

    /// Hill-climbing A4 (plan §3): a revision take's critique input is
    /// identical in shape to a fresh take's. The comparison surface is the
    /// critique CONTRACT's declared inputs (what the stage can actually
    /// read), resolved against each machine's artifact map at the first
    /// critique: every input resolves in both, the scoped re-review inputs
    /// are the SAME first-review sentinels (full review — no lineage
    /// markers), only the plan under review differs, and the
    /// rejection-basis document is visible to the revise stage ONLY.
    #[test]
    fn revision_take_critique_input_is_identical_in_shape_to_a_fresh_takes() {
        // Fresh take driven to its first critique: snapshot → product GO →
        // architect, artifacts shaped the way `execute_stage` inserts them.
        let mut fresh = machine_at_phase(Phase::Snapshot);
        fresh.artifacts.insert(
            "request-envelope.v0".to_owned(),
            "sha256:fresh-envelope".to_owned(),
        );
        fresh.apply(snapshot_result()).expect("snapshot applies");
        let mut product = stage_result(StageName::Product, StageVerdict::Go, None);
        product
            .artifacts
            .insert("product-brief.v1".to_owned(), "sha256:brief".to_owned());
        fresh.apply(product).expect("product GO applies");
        let mut architect = stage_result(StageName::Architect, StageVerdict::Report, None);
        architect.record.verdict_kind = VerdictKind::ReportOnly;
        architect
            .artifacts
            .insert("plan.v1".to_owned(), "sha256:fresh-plan".to_owned());
        fresh.apply(architect).expect("architect applies");
        let fresh_critique = fresh.stage_request().expect("fresh critique request");
        assert_eq!(fresh_critique.name, StageName::Critique);

        // Revision take: a machine resumed from a rejected draft's seed,
        // through the public constructor the PlanWorkflow uses.
        let runtime = TrustedRuntimeConfig {
            checkout_root: PathBuf::from("/tmp/checkouts"),
            repository_root: PathBuf::from("/tmp/repository"),
            contract_root: PathBuf::from("/tmp/contracts"),
            artifact_database_url: "postgres://unused/unused".to_owned(),
            local_publish_repository: None,
        };
        let request = PlanningRequest {
            request: envelope_with_ticket_path("src/lib.rs"),
            target_refs: vec!["fixture/repo@bbbbbbbbbbbbbbbb".to_owned()],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
            operator_guidance: None,
        };
        let seed = PlanResumeSeed {
            plan_digest: "sha256:rejected-draft".to_owned(),
            request_envelope_digest: "sha256:revision-envelope".to_owned(),
            answered_findings_digest: "sha256:rejection-basis".to_owned(),
            risk_tier: RiskTier::T0,
            prior_model_spend_usd: 0.0,
            resume_measures: vec![
                "revision-basis: sha256:rejected-terminal".to_owned(),
                "resume-pin: fixture/repo@bbbbbbbbbbbbbbbb".to_owned(),
            ],
        };
        let mut revision =
            PlanningMachine::resume(request, &runtime, seed).expect("resumed machine");
        revision.apply(snapshot_result()).expect("snapshot applies");
        // ONLY the revise stage sees the basis document.
        let revise = revision.stage_request().expect("revise request");
        assert_eq!(revise.name, StageName::Revise);
        assert_eq!(
            revise.artifacts.get("gate-findings.v1").map(String::as_str),
            Some("sha256:rejection-basis"),
            "the revise stage is briefed with the rejection basis"
        );
        let mut revised = stage_result(StageName::Revise, StageVerdict::Report, None);
        revised.record.verdict_kind = VerdictKind::ReportOnly;
        revised
            .artifacts
            .insert("plan.v1".to_owned(), "sha256:revised-plan".to_owned());
        revised.artifacts.insert(
            "plan-diff.v1".to_owned(),
            "sha256:real-revision-diff".to_owned(),
        );
        revision.apply(revised).expect("revise applies");
        let revision_critique = revision.stage_request().expect("revision critique request");
        assert_eq!(revision_critique.name, StageName::Critique);

        // The critique stage's input surface is its contract's declared
        // inputs; read the REAL pinned contract so this test and the stage
        // can never disagree about what critique consumes.
        let contract: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../contracts/stages/critique.v0.json"),
            )
            .expect("critique contract reads"),
        )
        .expect("critique contract parses");
        let input_keys: Vec<&str> = contract["inputs"]
            .as_array()
            .expect("contract inputs")
            .iter()
            .map(|input| input["artifact_ref"].as_str().expect("artifact_ref"))
            .collect();
        assert!(
            input_keys.contains(&"gate-findings.v1") && input_keys.contains(&"plan-diff.v1"),
            "the critique contract consumes the scoped re-review inputs: {input_keys:?}"
        );
        for key in &input_keys {
            let fresh_digest = fresh_critique.artifacts.get(*key);
            let revision_digest = revision_critique.artifacts.get(*key);
            assert!(
                fresh_digest.is_some() && revision_digest.is_some(),
                "both machines must supply critique input {key}"
            );
            if *key == "plan.v1" {
                continue; // the draft under review legitimately differs
            }
            assert_eq!(
                fresh_digest, revision_digest,
                "critique input {key} must be identical across fresh and revision takes"
            );
        }
        // The scoped re-review inputs are the standard first-review
        // sentinels: a full review, never the basis document or a
        // revision-revealing diff.
        assert_eq!(
            revision_critique
                .artifacts
                .get("gate-findings.v1")
                .map(String::as_str),
            Some("sha256:first-review-findings")
        );
        assert_eq!(
            revision_critique
                .artifacts
                .get("plan-diff.v1")
                .map(String::as_str),
            Some("sha256:first-review-diff")
        );
        // The basis document is unreachable on the critique surface, and a
        // revision take's stage requests attribute no ancestry spend.
        assert!(
            !revision_critique
                .artifacts
                .values()
                .any(|digest| digest == "sha256:rejection-basis"),
            "no critique input may resolve to the rejection-basis document"
        );
        assert_eq!(revision_critique.prior_model_spend_usd, 0.0);
    }

    #[test]
    fn snapshot_completion_routes_to_the_product_stage() {
        let mut machine = machine_at_phase(Phase::Snapshot);
        let mut result = stage_result(StageName::ContextSnapshot, StageVerdict::Pass, None);
        result.record.kind = StageKind::Deterministic;
        result.record.verdict_kind = VerdictKind::PassFail;
        machine.apply(result).expect("snapshot applies");
        assert_eq!(machine.next_stage(), Some(StageName::Product));
    }

    #[test]
    fn tickets_with_commit_only_violations_terminates_escalated() {
        let violations = vec![
            "member LIB-1-01-02: operator-held artifact required: matched \"operator-held\""
                .to_owned(),
        ];
        let mut machine = machine_at_phase(Phase::Tickets);
        let mut result = stage_result(StageName::Tickets, StageVerdict::Report, None);
        result.record.verdict_kind = VerdictKind::ReportOnly;
        result.commit_only_violations = violations.clone();
        machine.apply(result).expect("tickets applies");
        assert!(machine.next_stage().is_none(), "workflow is terminal");
        let outcome = machine.outcome.expect("terminal outcome recorded");
        assert_eq!(outcome.status, OutcomeStatus::Escalated);
        let escalation = outcome.escalation.expect("escalation recorded");
        assert_eq!(
            (escalation.gate.as_str(), escalation.iterations),
            (super::COMMIT_ONLY_LINT_GATE, 1)
        );
        assert_eq!(escalation.defects, violations);
    }

    #[test]
    fn tickets_without_violations_stays_pending() {
        let mut machine = machine_at_phase(Phase::Tickets);
        let mut result = stage_result(StageName::Tickets, StageVerdict::Report, None);
        result.record.verdict_kind = VerdictKind::ReportOnly;
        machine.apply(result).expect("tickets applies");
        let outcome = machine.outcome.expect("terminal outcome recorded");
        assert_eq!(outcome.status, OutcomeStatus::Pending);
    }

    #[test]
    fn happy_gate_exhaustion_escalates_with_the_gates_own_named_defects() {
        // SALSA-2-18 AC1: when the final happy-gate hold names defects, the
        // escalated outcome carries them verbatim — not the (empty) final
        // critique defects masked by the synthesized N5 entry.
        let named = vec![
            "missing rollback plan".to_owned(),
            "unpinned digest".to_owned(),
        ];
        let mut machine = machine_at_final_happy_hold();
        machine
            .apply(exhausting_happy_hold(Some(named.clone())))
            .expect("exhausting hold applies");
        assert!(machine.next_stage().is_none(), "workflow is terminal");
        let outcome = machine.outcome.expect("terminal outcome recorded");
        assert_eq!(outcome.status, OutcomeStatus::Escalated);
        let escalation = outcome.escalation.expect("escalation recorded");
        assert_eq!(
            (escalation.gate.as_str(), escalation.iterations),
            ("happy-gate", 3)
        );
        assert_eq!(escalation.defects, named);
    }

    #[test]
    fn happy_gate_exhaustion_with_defectless_final_hold_still_synthesizes() {
        // SALSA-2-18 AC2: the N5 synthesis rule is unchanged — it applies
        // only when the exhausting gate's final hold truly named no defects.
        let mut machine = machine_at_final_happy_hold();
        machine
            .apply(exhausting_happy_hold(None))
            .expect("exhausting hold applies");
        let outcome = machine.outcome.expect("terminal outcome recorded");
        let escalation = outcome.escalation.expect("escalation recorded");
        assert_eq!(
            escalation.defects,
            ["exhaustion-without-named-defects: happy-gate exhausted after 3 iterations"]
        );
    }

    #[test]
    fn budget_overshoot_exceptions_absent_at_or_below_the_line() {
        for (spend, budget) in [(0.0, 5.0), (4.99, 5.0), (5.0, 5.0)] {
            let utilization = spend / budget;
            assert!(
                budget_overshoot_exceptions(spend, budget, utilization, assembled_at()).is_none()
            );
        }
    }

    #[test]
    fn ensure_expected_digest_accepts_matching_digests() {
        assert!(ensure_expected_digest("sha256:ab", "sha256:ab").is_ok());
    }

    #[test]
    fn ensure_expected_digest_reports_both_digests_on_mismatch() {
        let error = ensure_expected_digest("sha256:aa", "sha256:bb")
            .expect_err("mismatch must be an error");
        assert!(matches!(error, PlanningError::DigestMismatch { .. }));
        let message = error.to_string();
        assert!(message.contains("sha256:aa") && message.contains("sha256:bb"));
    }

    #[test]
    fn stage_output_media_types_are_explicit_per_stage() {
        for stage in [
            StageName::Product,
            StageName::Architect,
            StageName::Revise,
            StageName::Tickets,
        ] {
            assert_eq!(stage_output_media_type(stage).unwrap(), "text/markdown");
        }
        for stage in [StageName::Critique, StageName::HappyGate] {
            assert_eq!(stage_output_media_type(stage).unwrap(), "text/plain");
        }
        for stage in [StageName::IntakeClassify, StageName::ContextSnapshot] {
            assert!(stage_output_media_type(stage).is_err());
        }
    }

    #[test]
    fn line_diff_reports_removed_added_and_positions() {
        let diff = line_diff("alpha\nbeta\ngamma\n", "alpha\nBETA\ngamma\ndelta\n");
        assert_eq!(
            diff,
            "@@ old line 2 / new line 2 @@\n- beta\n+ BETA\n\
             @@ old line 4 / new line 4 @@\n+ delta"
        );
    }

    #[test]
    fn line_diff_marks_identical_revisions() {
        assert_eq!(
            line_diff("same\n", "same\n"),
            "REVISION PRODUCED NO TEXTUAL CHANGES."
        );
    }

    #[test]
    fn line_diff_falls_back_when_documents_are_too_large() {
        let huge = "x\n".repeat(3000);
        assert!(line_diff(&huge, &huge).starts_with("REVISION TOO LARGE TO DIFF"));
    }

    fn envelope_with_ticket_path(path: &str) -> RequestEnvelope {
        serde_json::from_value(json!({
            "schema_version": "request-envelope.v0",
            "id": "01900000-0000-7000-8000-000000000333",
            "created_at": "2026-11-20T12:00:00Z",
            "type": "plan",
            "requester": {"principal": "operator", "kind": "human"},
            "purpose": "Plan fixture",
            "targets": [{"repo": "fixture/repo", "ref": "HEAD", "paths": [path]}],
            "outcome": "Planning package",
            "risk": {"tier": "T0", "reversibility": "reversible"},
            "authority": {"max_credential_ttl_seconds": 300},
            "budgets": {"wall_time_seconds": 3600, "cost_usd": 20.0},
            "execution_profile": {"plane_requirements": ["linux-container"]},
            "rollout_profile": "plan-only"
        }))
        .expect("typed request")
    }

    #[test]
    fn parent_ticket_identifier_mirrors_the_dispatcher_derivation() {
        let conventional =
            envelope_with_ticket_path("docs/tickets/phase-2/SALSA-2-15-T1-salsa-version-verb.md");
        assert_eq!(
            super::parent_ticket_identifier(&conventional).as_deref(),
            Some("SALSA-2-15")
        );
        let unconventional = envelope_with_ticket_path("notes/some-ticket.md");
        assert_eq!(
            super::parent_ticket_identifier(&unconventional).as_deref(),
            Some("some-ticket")
        );
        let mut pathless = envelope_with_ticket_path("x.md");
        pathless.targets[0].paths = None;
        assert_eq!(super::parent_ticket_identifier(&pathless), None);
    }

    #[test]
    fn tickets_decomposition_validation_uses_the_admission_parser() {
        let conformant = "# SALSA-2-15: Features\n\n\
                          # SALSA-2-15-F1: Version feature\n\
                          ## Deliverable paths\n- crates/app/src/version.rs\n\
                          ## Seams\n### Provides\n- version: reports version\n### Consumes\n- cli: command entry point\n\
                          ## Bar intents\n- Running the command reports the version.\n";
        super::validate_tickets_decomposition("SALSA-2-15", conformant)
            .expect("feature ticket passes");
        let missing_preamble = "# SALSA-2-15-F1: Version feature\n";
        let error = super::validate_tickets_decomposition("SALSA-2-15", missing_preamble)
            .expect_err("missing preamble fails closed");
        assert!(error.to_string().contains("member grammar"));
    }

    #[test]
    fn tickets_decomposition_validation_checks_every_member_not_just_first() {
        let two_members_with_verdict = "# SALSA-2-15: Features\n\n\
            # SALSA-2-15-F1: First feature\n\
            ## Deliverable paths\n- crates/app/src/a.rs\n\
            ## Seams\n### Provides\n- a: provides a\n### Consumes\n- base: consumes base\n\
            ## Bar intents\n- First feature works.\n\n\
            # SALSA-2-15-F2: Second feature\n\
            ## Deliverable paths\n- crates/app/src/b.rs\n\
            ## Seams\n### Provides\n- b: provides b\n### Consumes\n- a: consumes a\n\
            ## Bar intents\n- Second feature works.\n\n\
            ```verdict\nREPORT\n```\n";
        super::validate_tickets_decomposition("SALSA-2-15", two_members_with_verdict)
            .expect("valid two-member decomposition with trailing verdict fence passes");

        let bad_second_member = "# SALSA-2-15: Features\n\n\
            # SALSA-2-15-F1: First feature\n\
            ## Deliverable paths\n- crates/app/src/a.rs\n\
            ## Seams\n### Provides\n- a: provides a\n### Consumes\n- base: consumes base\n\
            ## Bar intents\n- First feature works.\n\n\
            # SALSA-2-15-F2: Second feature\n\
            ## Deliverable paths\n- crates/app/src/b.rs\n\
            ## Seams\n### Provides\n- b: provides b\n### Consumes\n- a: consumes a\n\
            ## Bar intents\nnot a bullet\n";
        let error = super::validate_tickets_decomposition("SALSA-2-15", bad_second_member)
            .expect_err("malformed second member must fail closed");
        assert!(error.to_string().contains("SALSA-2-15-F2"));
    }

    #[test]
    fn tickets_grammar_invoker_appends_the_instruction_verbatim() {
        struct Capture {
            prompt: Option<String>,
        }
        impl stage_runner::GatewayInvoker for Capture {
            fn invoke(
                &mut self,
                prompt: &str,
            ) -> Result<stage_runner::GatewayReply, stage_runner::InvocationFailure> {
                self.prompt = Some(prompt.to_owned());
                Ok(stage_runner::GatewayReply {
                    output: "ok".to_owned(),
                })
            }
        }
        let mut capture = Capture { prompt: None };
        let mut invoker = super::PromptInstructionInvoker {
            inner: &mut capture,
            instruction: super::tickets_grammar_instruction("SALSA-2-15"),
        };
        use stage_runner::GatewayInvoker as _;
        invoker.invoke("BASE PROMPT").expect("delegated invoke");
        let prompt = capture.prompt.expect("captured prompt");
        assert!(prompt.starts_with("BASE PROMPT"));
        assert!(prompt.contains("# SALSA-2-15-<FEATURE>: <feature title>"));
        assert!(prompt.contains("## Deliverable paths"));
        assert!(prompt.contains("### Provides"));
        assert!(prompt.contains("### Consumes"));
        assert!(prompt.contains("## Bar intents"));
        assert!(prompt.contains("not executable probe scripts"));
    }

    /// SALSA-3-04: a stage failed by the daily ceiling types the refusal as
    /// `budget-admission-refused` on the evidence chain and carries the
    /// greppable `factory-daily-ceiling:` defect; every other no-invocation
    /// failure keeps the dispatch-timeout classification.
    #[test]
    fn daily_ceiling_failed_stage_is_typed_as_a_budget_admission_refusal() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repository root");
        let request_envelope: RequestEnvelope = serde_json::from_value(json!({
            "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-000000000333",
            "created_at":"2026-11-17T12:00:00Z", "type":"plan", "requester":{"principal":"operator","kind":"human"},
            "purpose":"Daily ceiling fixture", "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],
            "outcome":"Planning package", "risk":{"tier":"T0","reversibility":"reversible"},
            "authority":{"max_credential_ttl_seconds":300}, "budgets":{"wall_time_seconds":3600,"cost_usd":20.0},
            "execution_profile":{"plane_requirements":["linux-container"]}, "rollout_profile":"plan-only"
        }))
        .expect("request envelope fixture");
        let request = super::StageExecutionRequest {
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
            name: StageName::Critique,
            sequence: 0,
            artifacts: BTreeMap::new(),
            risk_tier: None,
            prior_model_spend_usd: 0.0,
        };

        let refused = super::failed_stage(
            &request,
            super::DAILY_CEILING_DEFECT.to_owned(),
            stage_runner::GatewayAccounting::default(),
        )
        .expect("failed stage assembles");
        assert_eq!(
            refused.record.pre_invocation_failure,
            Some(contracts::PreInvocationFailure::BudgetAdmissionRefused)
        );
        assert_eq!(
            refused.record.defects,
            Some(vec![super::DAILY_CEILING_DEFECT.to_owned()])
        );

        let other = super::failed_stage(
            &request,
            "probabilistic stage has no output".to_owned(),
            stage_runner::GatewayAccounting::default(),
        )
        .expect("failed stage assembles");
        assert_eq!(
            other.record.pre_invocation_failure,
            Some(contracts::PreInvocationFailure::DispatchTimeout)
        );
    }

    /// SALSA-3-04: the daily-ceiling planning error renders the exact
    /// greppable defect string.
    #[test]
    fn daily_ceiling_planning_error_displays_the_greppable_defect() {
        let rendered = PlanningError::DailyCeiling.to_string();
        assert_eq!(rendered, super::DAILY_CEILING_DEFECT);
        assert!(rendered.starts_with("factory-daily-ceiling: "));
    }

    struct SequenceGateway {
        outputs: std::collections::VecDeque<String>,
        prompts: Vec<String>,
    }

    impl stage_runner::GatewayInvoker for SequenceGateway {
        fn invoke(
            &mut self,
            prompt: &str,
        ) -> Result<stage_runner::GatewayReply, stage_runner::InvocationFailure> {
            self.prompts.push(prompt.to_owned());
            let output = self
                .outputs
                .pop_front()
                .expect("test queued enough outputs");
            Ok(stage_runner::GatewayReply { output })
        }
    }

    impl stage_runner::AccountedGatewayInvoker for SequenceGateway {
        fn take_accounting(&mut self) -> stage_runner::GatewayAccounting {
            stage_runner::GatewayAccounting::default()
        }
    }

    fn tickets_repair_fixture() -> (
        tempfile::TempDir,
        stage_runner::RunnerConfig,
        contracts::StageContract,
    ) {
        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("repo root");
        let dir = tempfile::tempdir().expect("tempdir");
        let mut contract =
            super::load_contract(&repo_root.join("contracts/stages"), StageName::Tickets)
                .expect("tickets contract");
        for (idx, input) in contract.inputs.iter_mut().enumerate() {
            let body = format!("input-{idx}");
            let full_digest = artifact_store::digest(body.as_bytes());
            let hex = full_digest
                .strip_prefix("sha256:")
                .expect("sha256 digest prefix");
            std::fs::write(dir.path().join(hex), body).expect("stage input");
            input.artifact_ref = full_digest;
        }
        let config = stage_runner::RunnerConfig {
            artifact_root: dir.path().to_path_buf(),
            repository_root: repo_root,
        };
        (dir, config, contract)
    }

    #[test]
    fn tickets_grammar_repair_succeeds_after_initial_preamble_miss() {
        let (_dir, config, contract) = tickets_repair_fixture();
        let bad = "# MAMBO-25273-01-F1: Foundation\n\n```verdict\nREPORT\n```\n";
        let good = "# MAMBO-25273-01: Features\n\n\
                    # MAMBO-25273-01-F1: Foundation\n\
                    ## Deliverable paths\n- products/app/src/index.ts\n\
                    ## Seams\n### Provides\n- app: entry\n### Consumes\n- none: standalone\n\
                    ## Bar intents\n- App builds and passes tests.\n\n\
                    ## Verdict\n\n\
                    ```verdict\nREPORT\n```\n";
        let mut gateway = SequenceGateway {
            outputs: [bad.to_owned(), good.to_owned()].into(),
            prompts: Vec::new(),
        };
        let mut emitter = super::CaptureEmitter::default();

        let (accounted, output) = super::run_tickets_with_grammar_repair(
            &config,
            &contract,
            "MAMBO-25273-01",
            &mut gateway,
            &mut emitter,
        )
        .expect("second attempt repairs preamble miss");

        assert_eq!(output, good);
        assert_eq!(gateway.prompts.len(), 2);
        assert_eq!(accounted.report.attempts, 2);
        assert_eq!(accounted.report.format_repairs, 1);
        assert!(gateway.prompts[0].contains("# MAMBO-25273-01: Features"));
        assert!(gateway.prompts[1].contains("FORMAT REPAIR REQUIRED"));
        assert!(gateway.prompts[1].contains("decomposition preamble heading"));
    }

    #[test]
    fn tickets_grammar_repair_fails_closed_after_max_repairs() {
        let (_dir, config, contract) = tickets_repair_fixture();
        let bad = "# MAMBO-25273-01-F1: Foundation\n\n```verdict\nREPORT\n```\n";
        let mut gateway = SequenceGateway {
            outputs: [bad.to_owned(), bad.to_owned(), bad.to_owned()].into(),
            prompts: Vec::new(),
        };
        let mut emitter = super::CaptureEmitter::default();

        let err = super::run_tickets_with_grammar_repair(
            &config,
            &contract,
            "MAMBO-25273-01",
            &mut gateway,
            &mut emitter,
        )
        .expect_err("must fail closed after exhausting bounded repairs");

        assert_eq!(
            gateway.prompts.len(),
            usize::try_from(1 + super::TICKETS_GRAMMAR_MAX_REPAIRS).unwrap()
        );
        assert!(err.to_string().contains("decomposition preamble heading"));
    }
}
