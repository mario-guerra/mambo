//! Versioned policy decisions and risk-tier state for SALSA.

use std::{error::Error, fmt};

use chrono::{DateTime, Utc};
use contracts::{
    ExceptionKind, PolicyDecision, PolicyDecisionValue, PolicyException, RiskTier, StageName,
};
use serde::{Deserialize, Serialize};

/// The policy-of-record version attached to every decision rule.
pub const POLICY_VERSION: &str = "risk-tiers.v0";

/// The canonical principal that signs policy auto-approvals.
///
/// Declared in `config/identity.v1.toml` with the `approve` grant only.
/// The name encodes the policy of record (risk-tiers.v0) in the frozen
/// `kind/name` principal grammar, which permits hyphens but not dots.
pub const POLICY_PRINCIPAL: &str = "policy/risk-tiers-v0";

/// The planning-loop stages governed by the Phase 1 policy subset.
pub const PLANNING_LOOP_STAGES: [StageName; 6] = [
    StageName::Product,
    StageName::Architect,
    StageName::Critique,
    StageName::Revise,
    StageName::HappyGate,
    StageName::Tickets,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkflowType {
    PlanningLoop,
}

#[derive(Debug, Clone, Copy)]
pub struct PolicyRule {
    pub id: &'static str,
    pub section_anchor: &'static str,
    pub decision: PolicyDecisionValue,
}

/// Stable rule ids and their policy-of-record anchors.
pub const POLICY_RULES: [PolicyRule; 5] = [
    PolicyRule {
        id: "planning-loop.continue",
        section_anchor: "#design-stance",
        decision: PolicyDecisionValue::AutoProceed,
    },
    PolicyRule {
        id: "planning-loop.plan-approval.t0",
        section_anchor: "#tier-definitions",
        decision: PolicyDecisionValue::AutoProceed,
    },
    PolicyRule {
        id: "planning-loop.plan-approval.t1",
        section_anchor: "#tier-definitions",
        decision: PolicyDecisionValue::AutoProceed,
    },
    PolicyRule {
        id: "planning-loop.plan-approval.t2",
        section_anchor: "#tier-definitions",
        decision: PolicyDecisionValue::AutoProceed,
    },
    PolicyRule {
        id: "planning-loop.plan-approval.t3",
        section_anchor: "#tier-definitions",
        decision: PolicyDecisionValue::HumanApprovalRequired,
    },
];

const CONTINUE_PLANNING: PolicyRule = POLICY_RULES[0];
const T0_PLAN_APPROVAL: PolicyRule = POLICY_RULES[1];
const T1_PLAN_APPROVAL: PolicyRule = POLICY_RULES[2];
const T2_PLAN_APPROVAL: PolicyRule = POLICY_RULES[3];
const T3_PLAN_APPROVAL: PolicyRule = POLICY_RULES[4];

/// Returned when Phase 1 has no policy rule for the requested stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnsupportedStage(pub StageName);

impl fmt::Display for UnsupportedStage {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "stage `{}` is not in the planning loop",
            self.0.as_str()
        )
    }
}

impl Error for UnsupportedStage {}

/// Evaluates the Phase 1 planning-loop policy and returns an evidence-ready record.
///
/// T3 approval is required at the transition into ticket production, after the
/// plan has passed the machine happy gate. Earlier stages remain automatic so
/// that the plan can be produced and independently evaluated.
pub fn evaluate(
    workflow: WorkflowType,
    tier: RiskTier,
    stage: StageName,
    at: DateTime<Utc>,
) -> Result<PolicyDecision, UnsupportedStage> {
    match workflow {
        WorkflowType::PlanningLoop => evaluate_planning_loop(tier, stage, at),
    }
}

fn evaluate_planning_loop(
    tier: RiskTier,
    stage: StageName,
    at: DateTime<Utc>,
) -> Result<PolicyDecision, UnsupportedStage> {
    if !PLANNING_LOOP_STAGES.contains(&stage) {
        return Err(UnsupportedStage(stage));
    }

    let rule = if stage == StageName::Tickets {
        match tier {
            RiskTier::T0 => T0_PLAN_APPROVAL,
            RiskTier::T1 => T1_PLAN_APPROVAL,
            RiskTier::T2 => T2_PLAN_APPROVAL,
            RiskTier::T3 => T3_PLAN_APPROVAL,
        }
    } else {
        CONTINUE_PLANNING
    };

    Ok(decision_record(rule, at))
}

/// The plan-approval decision for a converged plan at `tier`.
///
/// Per `docs/policies/risk-tiers.md`, plan approval is Auto for tiers T0,
/// T1, and T2 and human-only for T3. Callers must pass the request's
/// current tier: tiers are never lowered mid-flight, so a raised tier
/// (see [`TierState::raise`]) drives the decision.
#[must_use]
pub const fn plan_approval_decision(tier: RiskTier) -> PolicyDecisionValue {
    match tier {
        RiskTier::T0 | RiskTier::T1 | RiskTier::T2 => PolicyDecisionValue::AutoProceed,
        RiskTier::T3 => PolicyDecisionValue::HumanApprovalRequired,
    }
}

fn decision_record(rule: PolicyRule, at: DateTime<Utc>) -> PolicyDecision {
    PolicyDecision {
        decision: rule.decision,
        rule: format!("{}@{POLICY_VERSION}", rule.id),
        at,
    }
}

/// Error returned when an exception detail violates the evidence schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmptyExceptionDetail;

impl fmt::Display for EmptyExceptionDetail {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("policy exception detail must not be empty")
    }
}

impl Error for EmptyExceptionDetail {}

fn exception(
    kind: ExceptionKind,
    detail: impl Into<String>,
    at: DateTime<Utc>,
) -> Result<PolicyException, EmptyExceptionDetail> {
    let detail = detail.into();
    if detail.is_empty() {
        return Err(EmptyExceptionDetail);
    }

    Ok(PolicyException { kind, detail, at })
}

pub fn budget_overshoot(
    detail: impl Into<String>,
    at: DateTime<Utc>,
) -> Result<PolicyException, EmptyExceptionDetail> {
    exception(ExceptionKind::BudgetOvershoot, detail, at)
}

pub fn policy_waiver(
    detail: impl Into<String>,
    at: DateTime<Utc>,
) -> Result<PolicyException, EmptyExceptionDetail> {
    exception(ExceptionKind::PolicyWaiver, detail, at)
}

pub fn manual_override(
    detail: impl Into<String>,
    at: DateTime<Utc>,
) -> Result<PolicyException, EmptyExceptionDetail> {
    exception(ExceptionKind::ManualOverride, detail, at)
}

pub fn tooling_defect(
    detail: impl Into<String>,
    at: DateTime<Utc>,
) -> Result<PolicyException, EmptyExceptionDetail> {
    exception(ExceptionKind::ToolingDefect, detail, at)
}

pub fn other_exception(
    detail: impl Into<String>,
    at: DateTime<Utc>,
) -> Result<PolicyException, EmptyExceptionDetail> {
    exception(ExceptionKind::Other, detail, at)
}

/// Monotonic risk-tier state for a request in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierState {
    current: RiskTier,
    tier_raised: bool,
}

impl TierState {
    #[must_use]
    pub const fn new(tier: RiskTier) -> Self {
        Self {
            current: tier,
            tier_raised: false,
        }
    }

    #[must_use]
    pub const fn current(self) -> RiskTier {
        self.current
    }

    #[must_use]
    pub const fn tier_raised(self) -> bool {
        self.tier_raised
    }

    pub fn raise(&mut self, to: RiskTier) -> Result<(), TierLoweringError> {
        if tier_rank(to) < tier_rank(self.current) {
            return Err(TierLoweringError {
                current: self.current,
                requested: to,
            });
        }
        if to != self.current {
            self.current = to;
            self.tier_raised = true;
        }
        Ok(())
    }
}

const fn tier_rank(tier: RiskTier) -> u8 {
    match tier {
        RiskTier::T0 => 0,
        RiskTier::T1 => 1,
        RiskTier::T2 => 2,
        RiskTier::T3 => 3,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierLoweringError {
    pub current: RiskTier,
    pub requested: RiskTier,
}

impl fmt::Display for TierLoweringError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "risk tier cannot be lowered from {} to {} mid-flight",
            self.current.as_str(),
            self.requested.as_str()
        )
    }
}

impl Error for TierLoweringError {}

/// Identity of a WorkflowType×Tier track-record entity.
///
/// This is intentionally data only. Ratchet evaluation is deferred until its
/// integrity and evaluator-independence preconditions exist. See
/// `docs/policies/risk-tiers.md#the-ratchet`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrackRecord {
    pub workflow_type: WorkflowType,
    pub tier: RiskTier,
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, fs, path::PathBuf};

    use chrono::TimeZone;
    use contracts::{ExceptionKind, PolicyDecisionValue, RiskTier, StageName};

    use super::{
        PLANNING_LOOP_STAGES, POLICY_RULES, POLICY_VERSION, TierState, TrackRecord, WorkflowType,
        budget_overshoot, evaluate, manual_override, other_exception, policy_waiver,
        tooling_defect,
    };

    fn timestamp() -> chrono::DateTime<chrono::Utc> {
        chrono::Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap()
    }

    #[test]
    fn every_tier_and_planning_stage_has_the_documented_decision() {
        for tier in RiskTier::ALL {
            for stage in PLANNING_LOOP_STAGES {
                let record = evaluate(WorkflowType::PlanningLoop, *tier, stage, timestamp())
                    .expect("planning-loop stage must have a rule");
                let expected = if *tier == RiskTier::T3 && stage == StageName::Tickets {
                    PolicyDecisionValue::HumanApprovalRequired
                } else {
                    PolicyDecisionValue::AutoProceed
                };
                assert_eq!(
                    record.decision,
                    expected,
                    "{} at {}",
                    tier.as_str(),
                    stage.as_str()
                );
                assert!(record.rule.ends_with(POLICY_VERSION));
                assert_eq!(record.at, timestamp());
            }
        }
    }

    #[test]
    fn unrelated_stage_is_rejected() {
        assert!(
            evaluate(
                WorkflowType::PlanningLoop,
                RiskTier::T0,
                StageName::Code,
                timestamp()
            )
            .is_err()
        );
    }

    #[test]
    fn tiers_can_only_stay_equal_or_raise() {
        for initial in RiskTier::ALL {
            for target in RiskTier::ALL {
                let mut state = TierState::new(*initial);
                let result = state.raise(*target);
                if super::tier_rank(*target) < super::tier_rank(*initial) {
                    assert!(result.is_err());
                    assert_eq!(state.current(), *initial);
                } else {
                    result.expect("equal and higher tiers must be accepted");
                    assert_eq!(state.current(), *target);
                    assert_eq!(state.tier_raised(), target != initial);
                }
            }
        }
    }

    #[test]
    fn every_exception_kind_requires_non_empty_detail() {
        let constructors: [fn(String, chrono::DateTime<chrono::Utc>) -> Result<_, _>; 5] = [
            budget_overshoot,
            policy_waiver,
            manual_override,
            tooling_defect,
            other_exception,
        ];
        let kinds = [
            ExceptionKind::BudgetOvershoot,
            ExceptionKind::PolicyWaiver,
            ExceptionKind::ManualOverride,
            ExceptionKind::ToolingDefect,
            ExceptionKind::Other,
        ];

        for (constructor, kind) in constructors.into_iter().zip(kinds) {
            assert!(constructor(String::new(), timestamp()).is_err());
            let record = constructor("reason".to_owned(), timestamp())
                .expect("non-empty detail must be accepted");
            assert_eq!(record.kind, kind);
            assert_eq!(record.detail, "reason");
        }
    }

    #[test]
    fn track_record_is_serde_data_without_evaluation() {
        let record = TrackRecord {
            workflow_type: WorkflowType::PlanningLoop,
            tier: RiskTier::T2,
        };
        assert_eq!(
            serde_json::to_value(record).unwrap(),
            serde_json::json!({"workflow_type": "planning-loop", "tier": "T2"})
        );
    }

    #[test]
    fn rule_ids_and_tier_decisions_conform_to_policy_of_record() {
        let policy_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/policies/risk-tiers.md");
        let policy = fs::read_to_string(policy_path).expect("policy of record must be readable");
        assert!(policy.contains("envelopes cite it as `risk-tiers.v0`"));

        let anchors: HashSet<String> = policy
            .lines()
            .filter_map(|line| line.strip_prefix("## "))
            .map(|heading| {
                format!(
                    "#{}",
                    heading
                        .to_ascii_lowercase()
                        .replace(|character: char| !character.is_ascii_alphanumeric(), "-")
                        .trim_matches('-')
                )
            })
            .collect();
        let mut ids = HashSet::new();
        for rule in POLICY_RULES {
            assert!(ids.insert(rule.id), "duplicate policy rule id: {}", rule.id);
            assert!(anchors.contains(rule.section_anchor));
        }

        for (tier, plan_approval) in [
            ("T0", "Auto"),
            ("T1", "Auto"),
            ("T2", "Auto"),
            ("T3", "**Human approval of the plan**"),
        ] {
            let row = policy
                .lines()
                .find(|line| line.starts_with(&format!("| **{tier}**")))
                .unwrap_or_else(|| panic!("missing policy row for {tier}"));
            let cells: Vec<_> = row.split('|').map(str::trim).collect();
            assert_eq!(cells[4], plan_approval, "plan approval drift for {tier}");
        }
    }

    #[test]
    fn plan_approval_decision_is_auto_for_t0_t1_t2_and_human_for_t3() {
        for tier in [RiskTier::T0, RiskTier::T1, RiskTier::T2] {
            assert_eq!(
                super::plan_approval_decision(tier),
                PolicyDecisionValue::AutoProceed,
                "{} plan approval must be Auto per risk-tiers.v0",
                tier.as_str()
            );
        }
        assert_eq!(
            super::plan_approval_decision(RiskTier::T3),
            PolicyDecisionValue::HumanApprovalRequired,
            "T3 plan approval must remain human-only per risk-tiers.v0"
        );
    }

    #[test]
    fn plan_approval_decision_follows_a_raised_tier() {
        // A request classified T1 and raised to T3 mid-flight must use the
        // raised tier: the decision flips from Auto to human-only.
        let mut state = TierState::new(RiskTier::T1);
        assert_eq!(
            super::plan_approval_decision(state.current()),
            PolicyDecisionValue::AutoProceed
        );
        state.raise(RiskTier::T3).expect("raising is always lawful");
        assert!(state.tier_raised());
        assert_eq!(
            super::plan_approval_decision(state.current()),
            PolicyDecisionValue::HumanApprovalRequired
        );
        // Raises that stay within the auto band keep the auto decision.
        let mut state = TierState::new(RiskTier::T0);
        state.raise(RiskTier::T2).expect("raising is always lawful");
        assert_eq!(
            super::plan_approval_decision(state.current()),
            PolicyDecisionValue::AutoProceed
        );
    }

    #[test]
    fn policy_principal_is_a_canonical_principal() {
        assert!(identity::is_principal(super::POLICY_PRINCIPAL));
        assert!(super::POLICY_PRINCIPAL.starts_with("policy/"));
    }
}
