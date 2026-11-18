//! Typed views of SALSA's canonical JSON envelopes.
//!
//! The JSON Schemas in `contracts/schemas/` remain the source of truth. The
//! types here deliberately preserve their optionality and closed enums, while
//! conformance tests continuously compare the Rust view with those schemas.
//! [`chrono`] is used for timestamps because its serde support validates and
//! round-trips RFC 3339 values without introducing a second wire format.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const REQUEST_SCHEMA_VERSION: &str = "request-envelope.v0";
pub const STAGE_SCHEMA_VERSION: &str = "stage-contract.v0";
pub const EVIDENCE_SCHEMA_VERSION: &str = "evidence-envelope.v0";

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
    Architect => "architect",
    Critique => "critique",
    Revise => "revise",
    HappyGate => "happy-gate",
    Tickets => "tickets",
    Scaffold => "scaffold",
    Code => "code",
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
