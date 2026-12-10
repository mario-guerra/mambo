//! Typed views of MAMBO's canonical JSON envelopes.
//!
//! The JSON Schemas in `contracts/schemas/` remain the source of truth. The
//! types here deliberately preserve their optionality and closed enums, while
//! conformance tests continuously compare the Rust view with those schemas.
//! [`chrono`] is used for timestamps because its serde support validates and
//! round-trips RFC 3339 values without introducing a second wire format.

pub mod prd_lint;
pub mod program_dag;
pub mod ticket_lint;
pub mod ticket_shape;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const REQUEST_SCHEMA_VERSION: &str = "request-envelope.v0";
pub const STAGE_SCHEMA_VERSION: &str = "stage-contract.v0";
pub const EVIDENCE_SCHEMA_VERSION: &str = "evidence-envelope.v0";
pub const EVIDENCE_SCHEMA_VERSION_V1: &str = "evidence-envelope.v1";
pub const EVIDENCE_SCHEMA_VERSION_V2: &str = "evidence-envelope.v2";
/// MAMBO-8-03: v2 plus exactly one addition — `outcome.disposition.summary`,
/// the author's one-line reason, required on every v3 disposition.
pub const EVIDENCE_SCHEMA_VERSION_V3: &str = "evidence-envelope.v3";

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $wire:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        pub enum $name {
            $(#[serde(rename = $wire)] $variant),+
        }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $wire),+
                }
            }
        }
    };
}

string_enum!(RequestType {
    Plan => "plan",
    Implement => "implement",
    Review => "review",
    Fix => "fix",
    Investigate => "investigate",
    Maintenance => "maintenance",
});
string_enum!(RequesterKind {
    Human => "human",
    System => "system",
    Workflow => "workflow",
});
string_enum!(RiskTier {
    T0 => "T0",
    T1 => "T1",
    T2 => "T2",
    T3 => "T3",
});
string_enum!(Reversibility {
    Reversible => "reversible",
    Compensatable => "compensatable",
    Irreversible => "irreversible",
});
string_enum!(ExecutionPlane {
    LinuxContainer => "linux-container",
    Macos => "macos",
});
string_enum!(EvidenceProfile {
    Standard => "standard",
    SecurityExtended => "security-extended",
});
string_enum!(RolloutProfile {
    PlanOnly => "plan-only",
    DraftPr => "draft-pr",
    AutoMergeEligible => "auto-merge-eligible",
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestEnvelope {
    pub schema_version: String,
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    #[serde(rename = "type")]
    pub request_type: RequestType,
    pub requester: Requester,
    pub purpose: String,
    pub targets: Vec<RequestTarget>,
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance_refs: Option<Vec<String>>,
    pub risk: RequestRisk,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<DataClassification>,
    pub authority: Authority,
    pub budgets: RequestBudgets,
    pub execution_profile: ExecutionProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence_profile: Option<EvidenceProfile>,
    pub rollout_profile: RolloutProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rollback_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requester {
    pub principal: String,
    pub kind: RequesterKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_request_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestTarget {
    pub repo: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    /// Declared repo-relative paths (schema amendment 2026-11-17). Requester
    /// assertion that sets the tier floor at intake; `None` classifies
    /// fail-closed to T3. Actual changed paths may only raise the tier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestRisk {
    pub tier: RiskTier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blast_radius: Option<String>,
    pub reversibility: Reversibility,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataClassification {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classifications: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Authority {
    pub max_credential_ttl_seconds: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub github: Option<GitHubAuthority>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitHubAuthority {
    pub installation_id: u64,
    pub scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestBudgets {
    pub wall_time_seconds: u64,
    pub cost_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub llm_calls: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionProfile {
    pub plane_requirements: Vec<ExecutionPlane>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

string_enum!(StageName {
    IntakeClassify => "intake-classify",
    ContextSnapshot => "context-snapshot",
    Product => "product",
    Architect => "architect",
    Critique => "critique",
    Revise => "revise",
    HappyGate => "happy-gate",
    Tickets => "tickets",
    Scaffold => "scaffold",
    Code => "code",
    Verify => "verify",
    Review => "review",
    Fix => "fix",
    Test => "test",
    SecurityReview => "security-review",
    PackagePr => "package-pr",
    PolicyDecision => "policy-decision",
});
string_enum!(StageKind {
    Deterministic => "deterministic",
    Probabilistic => "probabilistic",
});
string_enum!(ModelTier {
    Cheap => "cheap",
    Standard => "standard",
    Strong => "strong",
    Codegen => "codegen",
});
string_enum!(Independence {
    None => "none",
    FreshContext => "fresh-context",
    DifferentModel => "different-model",
});
string_enum!(VerdictKind {
    PassFail => "pass-fail",
    GoHold => "go-hold",
    ReportOnly => "report-only",
});
string_enum!(RetryClass {
    TransportOnly => "transport-only",
    None => "none",
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageContract {
    pub schema_version: String,
    pub stage_id: Uuid,
    pub request_id: Uuid,
    pub name: StageName,
    pub kind: StageKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_ref: Option<SkillReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_route: Option<ModelRoute>,
    pub inputs: Vec<StageInput>,
    pub expected_outputs: Vec<String>,
    pub verdict_spec: VerdictSpec,
    pub budgets: StageBudgets,
    pub retry: RetryPolicy,
    pub idempotency_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_allowlist: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_plane: Option<ExecutionPlane>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillReference {
    pub path: String,
    pub content_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRoute {
    pub tier: ModelTier,
    pub independence: Independence,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageInput {
    pub name: String,
    pub artifact_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerdictSpec {
    pub kind: VerdictKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route_on_hold: Option<StageName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_loops: Option<u8>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageBudgets {
    pub wall_time_seconds: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_agent_turns: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetryPolicy {
    pub class: RetryClass,
    pub max_attempts: u8,
    pub max_format_repairs: u8,
}

string_enum!(CheckResultValue {
    Pass => "pass",
    Fail => "fail",
});
string_enum!(StageVerdict {
    Pass => "pass",
    Fail => "fail",
    Go => "go",
    Hold => "hold",
    Report => "report",
});
string_enum!(PreInvocationFailure {
    BudgetAdmissionRefused => "budget-admission-refused",
    CredentialMintFailed => "credential-mint-failed",
    DispatchTimeout => "dispatch-timeout",
});
string_enum!(Accounting {
    GatewayMetered => "gateway-metered",
    AgentReconciled => "agent-reconciled",
    SubscriptionImputed => "subscription-imputed",
});
string_enum!(CompensationResult {
    Compensated => "compensated",
    Failed => "failed",
    ManualInterventionRequired => "manual-intervention-required",
});
string_enum!(PolicyDecisionValue {
    AutoProceed => "auto-proceed",
    SampledReview => "sampled-review",
    HumanApprovalRequired => "human-approval-required",
    Denied => "denied",
    Escalated => "escalated",
});
string_enum!(ExceptionKind {
    BudgetOvershoot => "budget-overshoot",
    PolicyWaiver => "policy-waiver",
    ManualOverride => "manual-override",
    ToolingDefect => "tooling-defect",
    Other => "other",
});
string_enum!(ApprovalSurface {
    GitHubReview => "github-review",
    PlanApproval => "plan-approval",
    ExceptionQueue => "exception-queue",
});
string_enum!(SamplingVerdict {
    Accept => "accept",
    Reject => "reject",
});
string_enum!(ReleaseStrategy {
    PlanOnly => "plan-only",
    DraftPr => "draft-pr",
    Merged => "merged",
    AutoMerged => "auto-merged",
});
string_enum!(RollbackStatus {
    NotNeeded => "not-needed",
    Reverted => "reverted",
    Compensated => "compensated",
});
string_enum!(OutcomeStatus {
    Pending => "pending",
    Accepted => "accepted",
    Rejected => "rejected",
    Abandoned => "abandoned",
    Escalated => "escalated",
});
string_enum!(AcceptanceBasis {
    HumanVerdict => "human-verdict",
    MergedUnmodified => "merged-unmodified",
    NoRevertWindow => "no-revert-window",
    CiGreen => "ci-green",
    AcceptanceTests => "acceptance-tests",
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceEnvelope {
    pub schema_version: String,
    pub request_id: Uuid,
    pub provenance: Provenance,
    pub stages: Vec<StageRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compensations: Option<Vec<CompensationRecord>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    pub policy: PolicyRecord,
    pub economics: Economics,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decisions: Option<Decisions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<Release>,
    pub outcome: EvidenceOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub workflow_version: String,
    pub policy_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skill_versions: Option<Vec<SkillReference>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_sources: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_refs: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageRecord {
    pub stage_id: Uuid,
    pub name: StageName,
    pub kind: StageKind,
    pub verdict_kind: VerdictKind,
    pub verdict: StageVerdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defects: Option<Vec<String>>,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub attempts: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_repairs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_plane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_invocation_failure: Option<PreInvocationFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_invocations: Option<Vec<ModelInvocation>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelInvocation {
    pub provider: String,
    pub model: String,
    pub input_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    pub accounting: Accounting,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imputation_method: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompensationRecord {
    pub stage_id: Uuid,
    pub mutation_ref: String,
    pub action: String,
    pub result: CompensationResult,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub name: String,
    pub result: CheckResultValue,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checks {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deterministic: Option<Vec<CheckResult>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probabilistic: Option<Vec<CheckResult>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub independent: Option<Vec<CheckResult>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyRecord {
    pub risk_tier: RiskTier,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier_raised: Option<bool>,
    pub decisions: Vec<PolicyDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exceptions: Option<Vec<PolicyException>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyDecision {
    pub decision: PolicyDecisionValue,
    pub rule: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyException {
    pub kind: ExceptionKind,
    pub detail: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Economics {
    pub model_cost_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imputed_cost_usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub human_review_seconds: Option<u64>,
    pub budget_utilization: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decisions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approvals: Option<Vec<Approval>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sampling: Option<SamplingDecision>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub approver: String,
    pub surface: ApprovalSurface,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SamplingDecision {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sampled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<SamplingVerdict>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasons: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strategy: Option<ReleaseStrategy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rollback_status: Option<RollbackStatus>,
}

/// Diagnosis material for a terminal escalated outcome (ref-arch §12
/// Amendment A1): the gate whose loop bound exhausted, its iteration
/// count, and the final critique's named defects verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationRecord {
    pub gate: String,
    pub iterations: u32,
    pub defects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceOutcome {
    pub status: OutcomeStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance_basis: Option<Vec<AcceptanceBasis>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measures: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation: Option<EscalationRecord>,
}

// ---------------------------------------------------------------------------
// evidence-envelope.v1 (SALSA-2-01): additive parallel version. The v0 types
// above stay frozen; the chain is version-agnostic and v0/v1 records coexist
// (defect-7 resolution). Shapes unchanged from v0 reuse the v0 structs.
// ---------------------------------------------------------------------------

/// Deserialize-only probe for declared-version dispatch: reads
/// `schema_version` and deliberately ignores every other field (no
/// `deny_unknown_fields`), so a complete envelope of any version can be
/// probed before typed validation routes it. Dispatch is by declared version
/// only — never by guessing.
#[derive(Debug, Clone, Deserialize)]
pub struct EvidenceSchemaVersionProbe {
    pub schema_version: String,
}

string_enum!(StageNameV1 {
    IntakeClassify => "intake-classify",
    ContextSnapshot => "context-snapshot",
    Architect => "architect",
    Critique => "critique",
    Revise => "revise",
    HappyGate => "happy-gate",
    Tickets => "tickets",
    Code => "code",
    Review => "review",
    Fix => "fix",
    Test => "test",
});

impl StageNameV1 {
    /// Execution-loop names (D3 scope: code → review → fix → test), valid
    /// only when the envelope's `request_type` is `execute`.
    #[must_use]
    pub const fn is_execution(self) -> bool {
        matches!(self, Self::Code | Self::Review | Self::Fix | Self::Test)
    }
}

string_enum!(EvidenceRequestTypeV1 {
    Plan => "plan",
    Execute => "execute",
});
string_enum!(PerformerKindV1 {
    Model => "model",
    Human => "human",
    Service => "service",
});
string_enum!(DispositionRulingV1 {
    Approve => "approve",
    Reject => "reject",
});

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceEnvelopeV1 {
    pub schema_version: String,
    pub request_id: Uuid,
    pub request_type: EvidenceRequestTypeV1,
    pub provenance: Provenance,
    pub stages: Vec<StageRecordV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compensations: Option<Vec<CompensationRecord>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    pub policy: PolicyRecord,
    pub economics: Economics,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decisions: Option<DecisionsV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approvals: Option<Vec<EvidenceApprovalV1>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PullRequestV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<Release>,
    pub outcome: EvidenceOutcomeV1,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageRecordV1 {
    /// Unique within an envelope — a v1 invariant JSON Schema cannot
    /// express; enforced by the coded validator in `crates/evidence`.
    pub stage_id: Uuid,
    pub name: StageNameV1,
    pub kind: StageKind,
    /// Required on every probabilistic stage; optional on deterministic.
    /// All identity rules bind on `actor.accountable`, never on `performer`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<EvidenceActorV1>,
    pub verdict_kind: VerdictKind,
    pub verdict: StageVerdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defects: Option<Vec<String>>,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub attempts: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_repairs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_plane: Option<String>,
    /// Artifact inputs the stage consumed; every element is a digest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inputs: Option<Vec<String>>,
    /// Intentional v1 tightening: every element is a digest
    /// (`sha256:` + 64 lowercase hex), never an arbitrary string.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest_lineage: Option<Vec<DigestLineageV1>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_invocation_failure: Option<PreInvocationFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_invocations: Option<Vec<ModelInvocation>>,
}

/// Who did the work vs who answers for it: `performer` is what executed
/// (e.g. a model); `accountable` is the principal answerable for the output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceActorV1 {
    pub performer: PerformerV1,
    pub accountable: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerformerV1 {
    pub kind: PerformerKindV1,
    pub id: String,
}

/// Defect-4 resolution: any post-digest mutation re-digests with lineage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DigestLineageV1 {
    pub current_digest: String,
    pub previous_digest: String,
    pub reason: String,
}

/// v1 `decisions` defines only `sampling`: v0's `decisions.approvals` is
/// removed — the top-level digest-bound `approvals[]` is its sole successor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecisionsV1 {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sampling: Option<SamplingDecision>,
}

/// One approval shape for all approvals, always digest-bound (defect-8
/// three-way binding). The producers-never-approve-their-own-output
/// invariant binds `approver` against stage `actor.accountable` values and
/// is enforced by the coded validator in `crates/evidence`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceApprovalV1 {
    pub gate: String,
    pub approver: String,
    pub approved_digest: String,
    pub granted_at: DateTime<Utc>,
}

/// Permitted only when `request_type` is `execute`. `url` is a plain
/// non-empty string on both the schema and Rust sides — no URI parsing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PullRequestV1 {
    pub repo: String,
    pub number: u64,
    pub url: String,
}

/// The Seed 3 escalation-disposition protocol as a schema shape
/// (consumed by SALSA-2-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationDispositionV1 {
    pub text: String,
    pub author: String,
    pub ruling: DispositionRulingV1,
    pub defect_digests: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EscalationRecordV1 {
    pub gate: String,
    pub iterations: u32,
    pub defects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disposition: Option<EscalationDispositionV1>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceOutcomeV1 {
    pub status: OutcomeStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance_basis: Option<Vec<AcceptanceBasis>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measures: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation: Option<EscalationRecordV1>,
}

// ---------------------------------------------------------------------------
// evidence-envelope.v2 (SALSA-2-14, T3 authorization E2-16)
//
// v2 is v1 plus two authorized additions: `outcome.disposition` (E2-16),
// the typed linkage that records an operator's escalation-disposition
// resolution as a first-class, digest-identified artifact, and the optional
// top-level `consumptions` array (SALSA-2-08, E2-18), the consumption leg
// of the defect-8 three-way digest binding. Every other v1 shape carries
// forward unchanged (the v1 types are reused directly). A record is treated
// as v2 only when it explicitly declares `schema_version` =
// `evidence-envelope.v2` — never by shape inference; v0 and v1 stay frozen.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceEnvelopeV2 {
    pub schema_version: String,
    pub request_id: Uuid,
    pub request_type: EvidenceRequestTypeV1,
    pub provenance: Provenance,
    pub stages: Vec<StageRecordV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compensations: Option<Vec<CompensationRecord>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    pub policy: PolicyRecord,
    pub economics: Economics,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decisions: Option<DecisionsV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approvals: Option<Vec<EvidenceApprovalV1>>,
    /// SALSA-2-08, T3 authorization E2-18 (additive amendment): the
    /// consumption leg of the defect-8 three-way digest binding. Optional —
    /// v2 records without `consumptions` remain valid.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consumptions: Option<Vec<EvidenceConsumptionV2>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PullRequestV1>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<Release>,
    pub outcome: EvidenceOutcomeV2,
}

/// One consumption narration (E2-18): `approval_id` is the immutable
/// consumption-event identity; exactly one semantic narration exists per
/// consumed approval. Append-or-return and the conflicting-reuse integrity
/// failure are enforced by the event-scoped append in `crates/evidence` —
/// the approvals row remains authoritative for consumption state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceConsumptionV2 {
    pub approval_id: Uuid,
    pub gate: String,
    pub approved_digest: String,
    pub consumer_key: String,
    pub consumed_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceOutcomeV2 {
    pub status: OutcomeStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance_basis: Option<Vec<AcceptanceBasis>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measures: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation: Option<EscalationRecordV1>,
    /// Present exactly on disposition-resolution records (accepted or
    /// rejected); forbidden on every other outcome status. Enforced by the
    /// v2 schema conditionals and the coded validator in `crates/evidence`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disposition: Option<DispositionResolutionV2>,
}

/// The §4.3 disposition-resolution linkage: the disposition document itself
/// lives in the CAS under `artifact_digest` (operator-authored provenance);
/// the envelope carries only the digest, the authoring principal, and the
/// exact escalated evidence record this disposition resolves — global chain
/// sequence number plus record hash (64 lowercase hex, unprefixed, matching
/// the store's chain columns). Resolution semantics (same request, escalated
/// outcome, immediately preceding record, fail closed on any mismatch) are
/// enforced by the coded validator and the store's conditional append.
///
/// MAMBO-8-03 adds `summary` — the author's own one-line reason, required
/// on every `evidence-envelope.v3` disposition and absent from every
/// earlier one. `None` therefore means *pre-v3 record*, never "the author
/// declined to say why": historical dispositions are never backfilled.
/// The declared schema version decides which of the two is legal; the
/// typed view carries both because v3 is v2 plus this one field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispositionResolutionV2 {
    pub artifact_digest: String,
    pub author: String,
    pub resolves_evidence_seq: u64,
    pub resolves_record_hash: String,
    /// `Some` exactly on v3 records (required there); `None` on v2.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// The typed view of an `evidence-envelope.v3` record. v3 is v2 plus
/// `outcome.disposition.summary`, so the shapes are one type; dispatch is
/// by the declared `schema_version` string alone, never by shape.
pub type EvidenceEnvelopeV3 = EvidenceEnvelopeV2;

/// The v3 outcome — the v2 outcome, whose disposition now carries the
/// author's one-line summary.
pub type EvidenceOutcomeV3 = EvidenceOutcomeV2;

/// The v3 disposition-resolution linkage (see [`DispositionResolutionV2`]);
/// on a v3 record its `summary` is required.
pub type DispositionResolutionV3 = DispositionResolutionV2;

/// Whether a declared `schema_version` is read through the v2 typed
/// envelope view. v3 is v2 plus one additive field, so both declared
/// versions parse into [`EvidenceEnvelopeV2`] — readers that already
/// understood v2 keep working on v3 records instead of going blind.
/// Dispatch stays on the declared string: shape is never inferred, and
/// an unknown future version still falls through.
#[must_use]
pub fn declares_v2_shape(schema_version: &str) -> bool {
    schema_version == EVIDENCE_SCHEMA_VERSION_V2 || schema_version == EVIDENCE_SCHEMA_VERSION_V3
}

/// The longest disposition summary a v3 record may carry (MAMBO-8-03
/// §2.1), in characters.
pub const DISPOSITION_SUMMARY_MAX_CHARS: usize = 200;

/// Words that only restate the ruling the record already carries, plus
/// the labels an author puts in front of one. A summary made of nothing
/// but these says why nothing (MAMBO-8-03 §2.2's semantic floor).
const RULING_ONLY_WORDS: [&str; 16] = [
    "accept",
    "accepted",
    "accepts",
    "approve",
    "approved",
    "abandon",
    "abandoned",
    "reject",
    "rejected",
    "rejects",
    "decision",
    "disposition",
    "outcome",
    "ruling",
    "status",
    "verdict",
];

/// MAMBO-8-03 §2.1/§2.2 — the shape and the honesty floor of a v3
/// disposition summary, shared by every writer and by the envelope
/// validator so the CLI, the MCP tool and the evidence store refuse the
/// same text for the same stated reason.
///
/// Shape: one physical line of plain text (no line breaks, no control
/// characters), at most [`DISPOSITION_SUMMARY_MAX_CHARS`] characters, and
/// not blank once trimmed. Floor: it must say more than the ruling —
/// `"reject"` or `"Decision: reject"` carry no reason, and a record that
/// repeats its own verdict in the reason slot is refused.
///
/// # Errors
///
/// Returns the operator-facing message explaining what to fix.
pub fn validate_disposition_summary(summary: &str) -> Result<(), String> {
    let trimmed = summary.trim();
    if trimmed.is_empty() {
        return Err(
            "disposition summary must not be empty: state, in one line, why this \
                    ruling was made"
                .to_owned(),
        );
    }
    if summary.chars().any(char::is_control) {
        return Err(
            "disposition summary must be a single line of plain text: remove the line \
             breaks and keep the reason to one sentence"
                .to_owned(),
        );
    }
    let length = summary.chars().count();
    if length > DISPOSITION_SUMMARY_MAX_CHARS {
        return Err(format!(
            "disposition summary must be at most {DISPOSITION_SUMMARY_MAX_CHARS} characters, \
             not {length}: the full accounting belongs in the rationale document"
        ));
    }
    let says_more_than_the_ruling = trimmed
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .any(|word| !RULING_ONLY_WORDS.contains(&word.to_lowercase().as_str()));
    if !says_more_than_the_ruling {
        return Err(format!(
            "disposition summary {trimmed:?} only repeats the ruling: state the reason \
             (what was wrong, or what made this acceptable), not the decision"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Program layer (SALSA-3-34, ADR-0012 Decision items 1-2): additive parallel
// contract family. The planning/execution types above stay frozen; the
// program layer mirrors their shapes with its own schema_version constants
// and stage vocabulary. Dispatch is by declared schema_version only.
// ---------------------------------------------------------------------------

pub const PROGRAM_REQUEST_SCHEMA_VERSION: &str = "program-request.v0";
pub const PROGRAM_STAGE_SCHEMA_VERSION: &str = "program-stage-contract.v0";
pub const PROGRAM_EVIDENCE_SCHEMA_VERSION: &str = "program-evidence.v0";

string_enum!(ProgramRequestType {
    Program => "program",
});
string_enum!(ProgramStageName {
    IntakeClassify => "intake-classify",
    ContextSnapshot => "context-snapshot",
    Pm => "pm",
    Critique => "critique",
    Revise => "revise",
    PrdLint => "prd-lint",
});

/// Qualified program-level intent: shape-identical to [`RequestEnvelope`]
/// except the schema version and request type are pinned to the program
/// layer. `targets[0].paths[0]` names the epic brief inside the pinned repo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramRequestEnvelope {
    pub schema_version: String,
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    #[serde(rename = "type")]
    pub request_type: ProgramRequestType,
    pub requester: Requester,
    pub purpose: String,
    pub targets: Vec<RequestTarget>,
    pub outcome: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acceptance_refs: Option<Vec<String>>,
    pub risk: RequestRisk,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<DataClassification>,
    pub authority: Authority,
    pub budgets: RequestBudgets,
    pub execution_profile: ExecutionProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence_profile: Option<EvidenceProfile>,
    pub rollout_profile: RolloutProfile,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rollback_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback: Option<String>,
}

impl ProgramRequestEnvelope {
    /// Derives the planning-shaped view of this program request: identical
    /// envelope with `type: plan` under the frozen request schema. The
    /// shared planning-class stages (context-snapshot, critique, revise)
    /// consume this view so their frozen contracts resolve unchanged.
    #[must_use]
    pub fn derived_plan_envelope(&self) -> RequestEnvelope {
        RequestEnvelope {
            schema_version: REQUEST_SCHEMA_VERSION.to_owned(),
            id: self.id,
            created_at: self.created_at,
            request_type: RequestType::Plan,
            requester: self.requester.clone(),
            purpose: self.purpose.clone(),
            targets: self.targets.clone(),
            outcome: self.outcome.clone(),
            spec_ref: self.spec_ref.clone(),
            acceptance_refs: self.acceptance_refs.clone(),
            risk: self.risk.clone(),
            data: self.data.clone(),
            authority: self.authority.clone(),
            budgets: self.budgets.clone(),
            execution_profile: self.execution_profile.clone(),
            evidence_profile: self.evidence_profile,
            rollout_profile: self.rollout_profile,
            rollback_ref: self.rollback_ref.clone(),
            callback: self.callback.clone(),
        }
    }
}

/// One executed program-layer stage: [`StageRecord`] with the program stage
/// vocabulary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramStageRecord {
    pub stage_id: Uuid,
    pub name: ProgramStageName,
    pub kind: StageKind,
    pub verdict_kind: VerdictKind,
    pub verdict: StageVerdict,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defects: Option<Vec<String>>,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub attempts: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_repairs: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_plane: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pre_invocation_failure: Option<PreInvocationFailure>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_invocations: Option<Vec<ModelInvocation>>,
}

impl ProgramStageRecord {
    /// Reclassifies a planning-stage record into the program vocabulary
    /// under the given program stage name (shared planning-class stages
    /// keep their own name; the PM stage re-labels its authoring record).
    #[must_use]
    pub fn from_planning(record: StageRecord, name: ProgramStageName) -> Self {
        Self {
            stage_id: record.stage_id,
            name,
            kind: record.kind,
            verdict_kind: record.verdict_kind,
            verdict: record.verdict,
            defects: record.defects,
            started_at: record.started_at,
            ended_at: record.ended_at,
            attempts: record.attempts,
            format_repairs: record.format_repairs,
            execution_plane: record.execution_plane,
            artifacts: record.artifacts,
            pre_invocation_failure: record.pre_invocation_failure,
            model_invocations: record.model_invocations,
        }
    }
}

/// Append-only evidence for one program-layer request: the v0 envelope
/// shape with the program stage vocabulary plus the digest-bound approvals
/// and consumptions arrays (Gate P: PRD ratification).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramEvidenceEnvelope {
    pub schema_version: String,
    pub request_id: Uuid,
    pub provenance: Provenance,
    pub stages: Vec<ProgramStageRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compensations: Option<Vec<CompensationRecord>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Checks>,
    pub policy: PolicyRecord,
    pub economics: Economics,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approvals: Option<Vec<EvidenceApprovalV1>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consumptions: Option<Vec<EvidenceConsumptionV2>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decisions: Option<Decisions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release: Option<Release>,
    pub outcome: EvidenceOutcome,
}
