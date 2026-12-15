//! Merge events as evidence records.
//!
//! ADR-0011 decision 6: every merge decision, every merge, every
//! sampled-review verdict, and every revert is appended to the
//! hash-chained evidence store *before or immediately after* the act it
//! describes, in the house idiom — derive an envelope from the request's
//! latest record (provenance, policy, and economics carry forward), leave
//! `stages` empty because the record narrates an event rather than
//! re-asserting work, and set the outcome.
//!
//! The envelope schema is frozen, so merge events are expressed in shapes
//! the schema already has: the decision is a `policy.decisions` entry, the
//! merge is a `release`, the sampling choice is `decisions.sampling`, the
//! parked result is an `escalated` outcome with named defects (which is
//! what puts it in the existing escalation queue for free), and the
//! engine's own structured detail rides in `outcome.measures` under a
//! `merge.` key prefix — the same convention publication uses for
//! `admission.ticket_digest=`.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use contracts::{
    AcceptanceBasis, EVIDENCE_SCHEMA_VERSION_V2, EvidenceApprovalV1, EvidenceEnvelopeV2,
    EvidenceOutcomeV2, EvidenceRequestTypeV1, OutcomeStatus, PolicyDecision, PolicyDecisionValue,
    Release, ReleaseStrategy, RiskTier, RollbackStatus, SamplingDecision, SamplingVerdict,
    StageNameV1, StageRecordV1, StageVerdict,
};
use evidence::EvidenceRecord;
use uuid::Uuid;

use crate::bars::{Autonomy, WorkflowType};
use crate::evaluator::{MergeDecision, MergeVerdict};
use crate::predicates::EvidenceFacts;
use crate::ratchet::MergeObservation;
use crate::revert::RevertOutcome;
use crate::sampling::SamplingPosition;

/// The measure-key prefix of every field the merge engine records.
pub const MEASURE_PREFIX: &str = "merge.";

/// The gate a parked merge escalates at, and the gate an approval that
/// releases it is reserved under.
pub const MERGE_GATE: &str = "merge-policy";

/// The gate a sampled post-hoc review is approved at.
pub const SAMPLED_REVIEW_GATE: &str = "merge-sampled-review";

/// The policy-decision rule prefix merge decisions are recorded under.
pub const DECISION_RULE_PREFIX: &str = "merge-bars.v1.";

/// The kinds of merge event a record can narrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeEvent {
    /// The engine decided. Nothing has touched a repository yet.
    Verdict,
    /// The engine merged.
    Performed,
    /// A human reviewed a sampled merge after the fact.
    SampledReview,
    /// A merge was undone.
    Reverted,
}

impl MergeEvent {
    /// The canonical evidence spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verdict => "verdict",
            Self::Performed => "performed",
            Self::SampledReview => "sampled-review",
            Self::Reverted => "reverted",
        }
    }

    /// Parses a recorded event name.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "verdict" => Some(Self::Verdict),
            "performed" => Some(Self::Performed),
            "sampled-review" => Some(Self::SampledReview),
            "reverted" => Some(Self::Reverted),
            _ => None,
        }
    }
}

/// Formats one `merge.<key>=<value>` measure.
#[must_use]
pub fn measure(key: &str, value: &str) -> String {
    format!("{MEASURE_PREFIX}{key}={value}")
}

/// The `merge.<key>=` prefix itself. A reader that wants to find merge
/// records without decoding every envelope (the alerter tripwire) needs
/// the exact byte string the writer stamps, not a second copy of it.
#[must_use]
pub fn measure_key_prefix(key: &str) -> String {
    format!("{MEASURE_PREFIX}{key}=")
}

/// The single value of a `merge.<key>=` measure, if exactly one exists.
#[must_use]
pub fn measure_value<'a>(measures: &'a [String], key: &str) -> Option<&'a str> {
    let prefix = format!("{MEASURE_PREFIX}{key}=");
    let mut found = measures
        .iter()
        .filter_map(|measure| measure.strip_prefix(prefix.as_str()));
    let first = found.next()?;
    if found.next().is_some() {
        // Ambiguity is never resolved by picking one.
        return None;
    }
    Some(first)
}

/// Every value of a repeated `merge.<key>=` measure, in record order.
#[must_use]
pub fn measure_values<'a>(measures: &'a [String], key: &str) -> Vec<&'a str> {
    let prefix = format!("{MEASURE_PREFIX}{key}=");
    measures
        .iter()
        .filter_map(|measure| measure.strip_prefix(prefix.as_str()))
        .collect()
}

fn measures_of(envelope: &EvidenceEnvelopeV2) -> &[String] {
    envelope.outcome.measures.as_deref().unwrap_or_default()
}

/// The merge event a record narrates, if any.
#[must_use]
pub fn event_of(envelope: &EvidenceEnvelopeV2) -> Option<MergeEvent> {
    measure_value(measures_of(envelope), "event").and_then(MergeEvent::from_name)
}

/// Extracts the recorded facts the predicates read from the terminal
/// execute envelope, plus the three facts the envelope cannot hold:
/// whether the chain verified clean, whether a durable publication
/// agrees with the bound result tree, and whether the actual paths
/// agreed with the declared tier.
#[must_use]
pub fn evidence_facts(
    envelope: &EvidenceEnvelopeV2,
    chain_verified: bool,
    publication_digest_agreement: bool,
    path_agreement: bool,
) -> EvidenceFacts {
    EvidenceFacts {
        terminal_outcome_accepted: envelope.outcome.status == OutcomeStatus::Accepted,
        result_tree_digest: consistency::execution::terminal_result_tree(envelope),
        chain_verified,
        publication_digest_agreement,
        path_agreement,
        policy_exceptions: envelope
            .policy
            .exceptions
            .iter()
            .flatten()
            .map(|exception| exception.kind.as_str().to_owned())
            .collect(),
        test_stage_pass: has_stage(envelope, StageNameV1::Test, StageVerdict::Pass),
        review_stage_go: has_stage(envelope, StageNameV1::Review, StageVerdict::Go),
        review_identities: stage_identities(envelope, StageNameV1::Review),
        code_identities: stage_identities(envelope, StageNameV1::Code),
        budget_compliant: envelope.economics.budget_utilization <= 1.0,
    }
}

fn has_stage(envelope: &EvidenceEnvelopeV2, name: StageNameV1, verdict: StageVerdict) -> bool {
    envelope
        .stages
        .iter()
        .any(|stage| stage.name == name && stage.verdict == verdict)
}

/// The opaque identity set behind a stage: the model set that performed
/// it (one identity string per recorded invocation), per the bar file's
/// documented `review-independent-of-code` semantics. Only when a stage
/// recorded no model invocations does its accountable principal stand in,
/// so a service-performed stage still fails closed against itself. The
/// accountable principal is never mixed into a model-performed stage's
/// set: every stage is accountable to the same orchestration service, so
/// including it would make distinct-model review indistinguishable from
/// self-review. The strings are compared, never interpreted — the engine
/// only asks whether two sets overlap.
fn stage_identities(envelope: &EvidenceEnvelopeV2, name: StageNameV1) -> BTreeSet<String> {
    named_stage_identities(&envelope.stages, name)
}

fn named_stage_identities(stages: &[StageRecordV1], name: StageNameV1) -> BTreeSet<String> {
    let mut identities = BTreeSet::new();
    let mut accountable = BTreeSet::new();
    for stage in stages.iter().filter(|stage| stage.name == name) {
        if let Some(actor) = &stage.actor {
            accountable.insert(format!("actor:{}", actor.accountable));
        }
        for invocation in stage.model_invocations.iter().flatten() {
            identities.insert(format!(
                "invocation:{}/{}",
                invocation.provider, invocation.model
            ));
        }
    }
    if identities.is_empty() {
        return accountable;
    }
    identities
}

/// The latest declared-v2 execute envelope of a request, selected by the
/// same rule publication admission uses.
#[must_use]
pub fn terminal_execute_envelope(
    request_id: Uuid,
    records: &[EvidenceRecord],
) -> Option<EvidenceEnvelopeV2> {
    // Merge records are themselves execute envelopes, so they would
    // otherwise become the "terminal" record the moment the first verdict
    // is appended and the engine would re-evaluate against its own
    // narration instead of the work. Merge-bearing records are excluded
    // here, leaving the publication's terminal selection to `gh` rather
    // than reimplementing it.
    let bytes: Vec<Vec<u8>> = records
        .iter()
        .filter(|record| !is_merge_record(&record.envelope))
        .map(|record| record.envelope.clone())
        .collect();
    gh::publish::terminal_execute_envelope(request_id, &bytes).ok()
}

/// Whether a raw envelope is a merge narration rather than work evidence.
fn is_merge_record(bytes: &[u8]) -> bool {
    serde_json::from_slice::<EvidenceEnvelopeV2>(bytes)
        .ok()
        .is_some_and(|envelope| event_of(&envelope).is_some())
}

/// The envelope a merge record is derived from: the request's latest
/// record of any merge-relevant kind. Carrying provenance, policy, and
/// economics forward keeps a merge record a continuation of the request's
/// story rather than a free-floating assertion.
#[must_use]
fn derive(source: &EvidenceEnvelopeV2, outcome: EvidenceOutcomeV2) -> EvidenceEnvelopeV2 {
    EvidenceEnvelopeV2 {
        schema_version: EVIDENCE_SCHEMA_VERSION_V2.to_owned(),
        request_id: source.request_id,
        // Unlike the plan-approval derivation, the request type is
        // preserved: a merge narrates an execute request and must not
        // silently reclassify it as planning.
        request_type: source.request_type,
        provenance: source.provenance.clone(),
        // A merge record narrates an event; it never re-asserts the
        // stages that produced the result.
        stages: Vec::new(),
        compensations: None,
        checks: None,
        policy: source.policy.clone(),
        economics: source.economics.clone(),
        decisions: None,
        approvals: None,
        consumptions: None,
        pull_request: None,
        release: None,
        outcome,
    }
}

fn policy_value(decision: MergeDecision) -> PolicyDecisionValue {
    match decision {
        MergeDecision::Merge => PolicyDecisionValue::AutoProceed,
        MergeDecision::SampleMerge => PolicyDecisionValue::SampledReview,
        MergeDecision::HoldForHuman => PolicyDecisionValue::HumanApprovalRequired,
    }
}

/// The policy-decision entry a merge event appends. The `at` timestamp is
/// what the ratchet later reads as the moment of the decision — the
/// envelope has no other clock.
#[must_use]
pub fn policy_decision(
    decision: MergeDecision,
    workflow: WorkflowType,
    tier: RiskTier,
    at: DateTime<Utc>,
) -> PolicyDecision {
    PolicyDecision {
        decision: policy_value(decision),
        rule: format!(
            "{DECISION_RULE_PREFIX}{}.{}.{}",
            workflow.as_str(),
            tier.as_str(),
            decision.as_str()
        ),
        at,
    }
}

/// The common `merge.` measures every merge record carries.
fn verdict_measures(verdict: &MergeVerdict, event: MergeEvent) -> Vec<String> {
    let mut measures = vec![
        measure("event", event.as_str()),
        measure("decision", verdict.decision.as_str()),
        measure("workflow", &verdict.workflow),
        measure("declared_tier", verdict.declared_tier.as_str()),
        measure("actual_tier", verdict.actual_tier.as_str()),
        measure("effective_tier", verdict.effective_tier.as_str()),
        measure("declared_autonomy", verdict.declared_autonomy.as_str()),
        measure("effective_autonomy", verdict.effective_autonomy.as_str()),
        measure("sampled", bool_str(verdict.sampled)),
        measure("promotion_eligible", bool_str(verdict.promotion_eligible)),
        measure("bars_version", &verdict.bars_version),
        measure("bars_digest", &verdict.bars_digest),
        measure("verdict_digest", &verdict.verdict_digest),
    ];
    for predicate in &verdict.unmet {
        measures.push(measure("unmet", predicate.as_str()));
    }
    for reason in &verdict.reasons {
        measures.push(measure("reason", reason));
    }
    measures
}

const fn bool_str(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}

/// Builds the verdict record: what the engine decided, and why, recorded
/// *before* anything touches a repository.
///
/// A `hold-for-human` verdict is recorded as an escalated outcome whose
/// named defects are the unmet predicates and the lowering reasons. That
/// is not decoration: the landed escalation queue lists exactly the
/// requests whose latest record is escalated with a non-empty diagnosis,
/// so a parked merge appears in `mambo escalation list` without the
/// merge engine owning a queue of its own.
#[must_use]
pub fn verdict_envelope(
    source: &EvidenceEnvelopeV2,
    verdict: &MergeVerdict,
    at: DateTime<Utc>,
) -> EvidenceEnvelopeV2 {
    let measures = verdict_measures(verdict, MergeEvent::Verdict);
    let outcome = if verdict.decision == MergeDecision::HoldForHuman {
        let mut defects: Vec<String> = verdict
            .unmet
            .iter()
            .map(|predicate| format!("merge-predicate-unmet:{predicate}"))
            .collect();
        defects.extend(verdict.reasons.iter().cloned());
        if defects.is_empty() {
            defects.push("merge.autonomy:mandatory-review".to_owned());
        }
        EvidenceOutcomeV2 {
            status: OutcomeStatus::Escalated,
            acceptance_basis: None,
            measures: Some(measures),
            escalation: Some(contracts::EscalationRecordV1 {
                gate: MERGE_GATE.to_owned(),
                iterations: 1,
                defects,
                disposition: None,
            }),
            disposition: None,
        }
    } else {
        EvidenceOutcomeV2 {
            // The merge has been decided but not performed: pending is
            // the honest status until the repository actually changed.
            status: OutcomeStatus::Pending,
            acceptance_basis: None,
            measures: Some(measures),
            escalation: None,
            disposition: None,
        }
    };
    let mut envelope = derive(source, outcome);
    envelope.policy.decisions.push(policy_decision(
        verdict.decision,
        WorkflowType::ExecutionLoop,
        verdict.effective_tier,
        at,
    ));
    if verdict.effective_tier != verdict.declared_tier {
        envelope.policy.risk_tier = verdict.effective_tier;
        envelope.policy.tier_raised = Some(true);
    }
    if verdict.decision != MergeDecision::HoldForHuman {
        envelope.decisions = Some(contracts::DecisionsV1 {
            sampling: Some(SamplingDecision {
                sampled: Some(verdict.sampled),
                verdict: None,
                reasons: None,
            }),
        });
    }
    envelope
}

/// What a performed merge did, for the record that narrates it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeFacts {
    /// The merge commit now at the target head.
    pub merge_commit: String,
    /// The publication head that was merged.
    pub publication_head: String,
    /// The branch merged into.
    pub target_branch: String,
    /// The publication target (`local` or `github`).
    pub target: String,
    /// The tree the target now has.
    pub merged_tree: String,
    /// The result-tree digest the terminal record bound.
    pub result_tree_digest: String,
    /// The paths the merge actually changed.
    pub changed_paths: Vec<String>,
    /// Named services whose source changed and therefore need a redeploy.
    pub redeploy_obligations: Vec<String>,
}

/// Builds the merge-performed record.
///
/// `acceptance_basis` claims only what is objectively true at merge time:
/// the result merged unmodified, and CI was green on it. It deliberately
/// does *not* claim `no-revert-window` — that is only knowable after the
/// soak window, and the ratchet derives it from elapsed chain time rather
/// than from a claim made at the moment of the merge.
#[must_use]
pub fn merge_envelope(
    source: &EvidenceEnvelopeV2,
    verdict: &MergeVerdict,
    facts: &MergeFacts,
    ci_green: bool,
    at: DateTime<Utc>,
) -> EvidenceEnvelopeV2 {
    let mut measures = verdict_measures(verdict, MergeEvent::Performed);
    measures.push(measure("commit", &facts.merge_commit));
    measures.push(measure("publication_head", &facts.publication_head));
    measures.push(measure("target_branch", &facts.target_branch));
    measures.push(measure("target", &facts.target));
    measures.push(measure("merged_tree", &facts.merged_tree));
    measures.push(measure("result_tree_digest", &facts.result_tree_digest));
    for path in &facts.changed_paths {
        measures.push(measure("changed_path", path));
    }
    for service in &facts.redeploy_obligations {
        measures.push(format!("redeploy.obligation={service}"));
    }
    let mut basis = vec![AcceptanceBasis::MergedUnmodified];
    if ci_green {
        basis.push(AcceptanceBasis::CiGreen);
    }
    let outcome = EvidenceOutcomeV2 {
        status: OutcomeStatus::Accepted,
        acceptance_basis: Some(basis),
        measures: Some(measures),
        escalation: None,
        disposition: None,
    };
    let mut envelope = derive(source, outcome);
    envelope.release = Some(Release {
        strategy: Some(match verdict.effective_autonomy {
            Autonomy::Auto => ReleaseStrategy::AutoMerged,
            Autonomy::Sampled | Autonomy::Mandatory => ReleaseStrategy::Merged,
        }),
        // Deliberately absent: a local merge has no pull-request URI, and
        // the schema requires a real URI when the field is present.
        pr_url: None,
        rollback_status: Some(RollbackStatus::NotNeeded),
    });
    envelope.decisions = Some(contracts::DecisionsV1 {
        sampling: Some(SamplingDecision {
            sampled: Some(verdict.sampled),
            verdict: None,
            reasons: None,
        }),
    });
    envelope.policy.decisions.push(policy_decision(
        verdict.decision,
        WorkflowType::ExecutionLoop,
        verdict.effective_tier,
        at,
    ));
    envelope.policy.risk_tier = verdict.effective_tier;
    envelope
}

/// Builds the record for a human's post-hoc verdict on a sampled merge.
///
/// This is the labelled data the sampling floor exists to produce: a
/// human's accept or reject on a merge the engine already made, bound by
/// digest to the exact verdict they reviewed. A rejection is recorded as
/// a policy violation measure, which the ratchet reads as a demotion
/// trigger — the engine is graded by the humans who check it.
#[must_use]
pub fn sampled_review_envelope(
    source: &EvidenceEnvelopeV2,
    verdict: &MergeVerdict,
    reviewer: &str,
    review: SamplingVerdict,
    reasons: &[String],
    granted_at: DateTime<Utc>,
) -> EvidenceEnvelopeV2 {
    let mut measures = verdict_measures(verdict, MergeEvent::SampledReview);
    measures.push(measure("review_verdict", review.as_str()));
    measures.push(measure("reviewer", reviewer));
    if review == SamplingVerdict::Reject {
        measures.push(measure(
            "policy_violation",
            "sampled-review-rejected-the-merge",
        ));
    }
    let accepted = review == SamplingVerdict::Accept;
    let outcome = if accepted {
        EvidenceOutcomeV2 {
            status: OutcomeStatus::Accepted,
            acceptance_basis: Some(vec![AcceptanceBasis::HumanVerdict]),
            measures: Some(measures),
            escalation: None,
            disposition: None,
        }
    } else {
        let mut defects = vec!["merge-sampled-review-rejected".to_owned()];
        defects.extend(reasons.iter().cloned());
        EvidenceOutcomeV2 {
            status: OutcomeStatus::Escalated,
            acceptance_basis: None,
            measures: Some(measures),
            escalation: Some(contracts::EscalationRecordV1 {
                gate: SAMPLED_REVIEW_GATE.to_owned(),
                iterations: 1,
                defects,
                disposition: None,
            }),
            disposition: None,
        }
    };
    let mut envelope = derive(source, outcome);
    envelope.decisions = Some(contracts::DecisionsV1 {
        sampling: Some(SamplingDecision {
            sampled: Some(true),
            verdict: Some(review),
            reasons: if reasons.is_empty() {
                None
            } else {
                Some(reasons.to_vec())
            },
        }),
    });
    envelope.approvals = Some(vec![EvidenceApprovalV1 {
        gate: SAMPLED_REVIEW_GATE.to_owned(),
        approver: reviewer.to_owned(),
        approved_digest: verdict.verdict_digest.clone(),
        granted_at,
    }]);
    envelope
}

/// Builds the record for a reverted merge.
///
/// The record sets `release.rollback_status = reverted`, which is what
/// the ratchet reads when it resets the trailing window. A revert is not
/// a failure to hide; it is the single most valuable signal the track
/// record has.
#[must_use]
pub fn revert_envelope(
    source: &EvidenceEnvelopeV2,
    verdict: &MergeVerdict,
    outcome: &RevertOutcome,
    reason: &str,
    actor: &str,
    at: DateTime<Utc>,
) -> EvidenceEnvelopeV2 {
    let mut measures = verdict_measures(verdict, MergeEvent::Reverted);
    // `commit` names the merge being undone, matching the `commit`
    // measure the performed record carries. That shared key is what lets
    // the ratchet pair a revert with the merge it reverses without a
    // mutable table; `revert_commit` names the new commit separately.
    measures.push(measure("commit", &outcome.reverted_merge));
    measures.push(measure("reverted_merge", &outcome.reverted_merge));
    measures.push(measure("revert_commit", &outcome.revert_commit));
    measures.push(measure("restored_tree", &outcome.restored_tree));
    measures.push(measure("target_branch", &outcome.branch));
    measures.push(measure("revert_reason", reason));
    measures.push(measure("revert_actor", actor));
    let envelope_outcome = EvidenceOutcomeV2 {
        status: OutcomeStatus::Rejected,
        acceptance_basis: None,
        measures: Some(measures),
        escalation: None,
        disposition: None,
    };
    let mut envelope = derive(source, envelope_outcome);
    envelope.release = Some(Release {
        strategy: Some(ReleaseStrategy::Merged),
        pr_url: None,
        rollback_status: Some(RollbackStatus::Reverted),
    });
    envelope.policy.decisions.push(PolicyDecision {
        decision: PolicyDecisionValue::Denied,
        rule: format!("{DECISION_RULE_PREFIX}revert.{reason}"),
        at,
    });
    envelope
}

/// A merge event read back out of the chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedEvent {
    /// The chain sequence number of the record.
    pub seq: i64,
    /// The request the record belongs to.
    pub request_id: Uuid,
    /// The kind of event.
    pub event: MergeEvent,
    /// The decision recorded.
    pub decision: Option<MergeDecision>,
    /// The workflow type.
    pub workflow: Option<WorkflowType>,
    /// The effective tier.
    pub tier: Option<RiskTier>,
    /// The effective autonomy.
    pub autonomy: Option<Autonomy>,
    /// The verdict digest the record carries.
    pub verdict_digest: Option<String>,
    /// Whether the merge was sampled.
    pub sampled: bool,
    /// Whether the record asserts a policy violation.
    pub policy_violation: bool,
    /// Whether the record claims CI was green.
    pub ci_green: bool,
    /// Whether the record claims the result merged unmodified.
    pub merged_unmodified: bool,
    /// The merge commit, for performed and reverted events.
    pub commit: Option<String>,
    /// When the event's policy decision was recorded.
    pub at: Option<DateTime<Utc>>,
}

/// Reads every merge event out of a chain slice, in sequence order.
///
/// Records that do not declare v2 or carry no `merge.event=` measure are
/// skipped rather than guessed at.
#[must_use]
pub fn scan_events(records: &[EvidenceRecord]) -> Vec<ScannedEvent> {
    let mut events = Vec::new();
    for record in records {
        let Ok(envelope) = serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope) else {
            continue;
        };
        if !contracts::declares_v2_shape(&envelope.schema_version) {
            continue;
        }
        let Some(event) = event_of(&envelope) else {
            continue;
        };
        let measures = measures_of(&envelope);
        let basis = envelope.outcome.acceptance_basis.as_deref().unwrap_or(&[]);
        events.push(ScannedEvent {
            seq: record.seq,
            request_id: envelope.request_id,
            event,
            decision: measure_value(measures, "decision").and_then(decision_from_name),
            workflow: measure_value(measures, "workflow").and_then(WorkflowType::from_name),
            tier: measure_value(measures, "effective_tier").and_then(tier_from_name),
            autonomy: measure_value(measures, "effective_autonomy").and_then(Autonomy::from_name),
            verdict_digest: measure_value(measures, "verdict_digest").map(str::to_owned),
            sampled: measure_value(measures, "sampled") == Some("true"),
            policy_violation: measure_value(measures, "policy_violation").is_some(),
            ci_green: basis.contains(&AcceptanceBasis::CiGreen),
            merged_unmodified: basis.contains(&AcceptanceBasis::MergedUnmodified),
            commit: measure_value(measures, "commit").map(str::to_owned),
            at: latest_merge_decision_at(&envelope),
        });
    }
    events.sort_by_key(|event| event.seq);
    events
}

fn latest_merge_decision_at(envelope: &EvidenceEnvelopeV2) -> Option<DateTime<Utc>> {
    envelope
        .policy
        .decisions
        .iter()
        .filter(|decision| decision.rule.starts_with(DECISION_RULE_PREFIX))
        .map(|decision| decision.at)
        .next_back()
}

fn decision_from_name(name: &str) -> Option<MergeDecision> {
    match name {
        "merge" => Some(MergeDecision::Merge),
        "sample-merge" => Some(MergeDecision::SampleMerge),
        "hold-for-human" => Some(MergeDecision::HoldForHuman),
        _ => None,
    }
}

fn tier_from_name(name: &str) -> Option<RiskTier> {
    RiskTier::ALL.iter().copied().find(|t| t.as_str() == name)
}

/// Turns scanned events into the merge observations the ratchet reads.
///
/// A merge is marked reverted when a later revert event names it, and
/// marked a policy violation when a later sampled review rejected it —
/// both of which are facts the chain already holds, so the ratchet never
/// needs a mutable table to remember them.
#[must_use]
pub fn observations(events: &[ScannedEvent]) -> Vec<MergeObservation> {
    let reverted: BTreeSet<&str> = events
        .iter()
        .filter(|event| event.event == MergeEvent::Reverted)
        .filter_map(|event| event.commit.as_deref())
        .collect();
    let violated: BTreeSet<Uuid> = events
        .iter()
        .filter(|event| event.policy_violation)
        .map(|event| event.request_id)
        .collect();
    events
        .iter()
        .filter(|event| event.event == MergeEvent::Performed)
        .filter_map(|event| {
            Some(MergeObservation {
                request_id: event.request_id,
                workflow: event.workflow?,
                tier: event.tier?,
                merged_at: event.at?,
                autonomy: event.autonomy?,
                merged_unmodified: event.merged_unmodified,
                ci_green: event.ci_green,
                reverted: event
                    .commit
                    .as_deref()
                    .is_some_and(|commit| reverted.contains(commit)),
                policy_violation: violated.contains(&event.request_id),
                sampled: event.sampled,
            })
        })
        .collect()
}

/// Where a (workflow × tier) cell stands against the sampling floor,
/// counted from the merges already performed.
#[must_use]
pub fn sampling_position(
    observations: &[MergeObservation],
    workflow: WorkflowType,
    tier: RiskTier,
) -> SamplingPosition {
    let cell = observations
        .iter()
        .filter(|observation| observation.workflow == workflow && observation.tier == tier);
    let mut position = SamplingPosition::default();
    for observation in cell {
        position = position.advanced(observation.sampled);
    }
    position
}

/// The chain sequences of verdict records that do not carry a
/// well-formed verdict digest.
///
/// In-chain tampering is already the chain check's job: the record hash
/// covers every byte, so an edited verdict record breaks verification.
/// What this reader catches is the different defect of a verdict record
/// that never bound a usable digest in the first place — nothing a later
/// approval or merge record could honestly refer back to. Records this
/// reader cannot decode are left alone; an undecodable record is the
/// chain check's business, not a silent "consistent".
#[must_use]
pub fn undigested_verdict_seqs(records: &[EvidenceRecord]) -> Vec<i64> {
    let mut defective = Vec::new();
    for record in records {
        let Ok(envelope) = serde_json::from_slice::<EvidenceEnvelopeV2>(&record.envelope) else {
            continue;
        };
        if event_of(&envelope) != Some(MergeEvent::Verdict) {
            continue;
        }
        let bound = measure_value(measures_of(&envelope), "verdict_digest")
            .is_some_and(approvals::is_digest);
        if !bound {
            defective.push(record.seq);
        }
    }
    defective
}

/// The verdict a parked merge was parked under, read back from the
/// request's latest merge verdict record. An approval releasing the park
/// is bound to this verdict's digest, so an operator can never approve
/// one verdict and have a different one acted on.
#[must_use]
pub fn latest_verdict_digest(records: &[EvidenceRecord], request_id: Uuid) -> Option<String> {
    scan_events(records)
        .into_iter()
        .rfind(|event| event.request_id == request_id && event.event == MergeEvent::Verdict)
        .and_then(|event| event.verdict_digest)
}

/// Adds the operator's digest-bound release approval to a merge record.
/// Mirrors the plan-approval idiom: the grant is a first-class
/// `approvals[]` entry naming the gate, the approver, and the exact
/// digest they approved.
pub fn with_release_approval(
    envelope: &mut EvidenceEnvelopeV2,
    approver: &str,
    approved_digest: &str,
    granted_at: DateTime<Utc>,
) {
    let mut approvals = envelope.approvals.take().unwrap_or_default();
    approvals.push(EvidenceApprovalV1 {
        gate: MERGE_GATE.to_owned(),
        approver: approver.to_owned(),
        approved_digest: approved_digest.to_owned(),
        granted_at,
    });
    envelope.approvals = Some(approvals);
}

/// The request type a merge record must preserve. Exposed so callers can
/// refuse a request that is not an execution result before deciding it.
#[must_use]
pub const fn is_execute(envelope: &EvidenceEnvelopeV2) -> bool {
    matches!(envelope.request_type, EvidenceRequestTypeV1::Execute)
}

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::{
        EvidenceActorV1, ModelInvocation, PerformerKindV1, PerformerV1, StageKind, VerdictKind,
    };

    fn stage(
        name: StageNameV1,
        verdict: StageVerdict,
        accountable: &str,
        models: &[(&str, &str)],
    ) -> StageRecordV1 {
        let now = Utc::now();
        StageRecordV1 {
            stage_id: Uuid::new_v4(),
            name,
            kind: StageKind::Probabilistic,
            actor: Some(EvidenceActorV1 {
                performer: PerformerV1 {
                    kind: PerformerKindV1::Model,
                    id: models
                        .first()
                        .map_or("service", |(_, model)| model)
                        .to_owned(),
                },
                accountable: accountable.to_owned(),
            }),
            verdict_kind: VerdictKind::ReportOnly,
            verdict,
            defects: None,
            started_at: now,
            ended_at: now,
            attempts: 1,
            format_repairs: None,
            execution_plane: None,
            inputs: None,
            artifacts: None,
            digest_lineage: None,
            pre_invocation_failure: None,
            model_invocations: Some(
                models
                    .iter()
                    .map(|(provider, model)| ModelInvocation {
                        provider: (*provider).to_owned(),
                        model: (*model).to_owned(),
                        input_tokens: 1,
                        cached_input_tokens: None,
                        output_tokens: 1,
                        cost_usd: None,
                        accounting: contracts::Accounting::GatewayMetered,
                        imputation_method: None,
                    })
                    .collect(),
            ),
        }
    }

    #[test]
    fn distinct_models_under_one_accountable_service_are_disjoint() {
        // Both stages are accountable to the orchestration service — the
        // shared principal must not alias a distinct-model review into
        // self-review (the predicate compares model sets, per the bar file).
        let stages = vec![
            stage(
                StageNameV1::Code,
                StageVerdict::Report,
                "service/orchestration",
                &[("provider-a", "model-alpha")],
            ),
            stage(
                StageNameV1::Review,
                StageVerdict::Go,
                "service/orchestration",
                &[("provider-b", "model-beta")],
            ),
        ];
        let code = named_stage_identities(&stages, StageNameV1::Code);
        let review = named_stage_identities(&stages, StageNameV1::Review);
        assert!(!review.is_empty());
        assert!(review.is_disjoint(&code));
    }

    #[test]
    fn the_same_model_reviewing_its_own_code_still_overlaps() {
        let stages = vec![
            stage(
                StageNameV1::Code,
                StageVerdict::Report,
                "service/orchestration",
                &[("provider-a", "model-alpha")],
            ),
            stage(
                StageNameV1::Review,
                StageVerdict::Go,
                "service/orchestration",
                &[("provider-a", "model-alpha")],
            ),
        ];
        let code = named_stage_identities(&stages, StageNameV1::Code);
        let review = named_stage_identities(&stages, StageNameV1::Review);
        assert!(!review.is_disjoint(&code));
    }

    #[test]
    fn a_stage_without_invocations_falls_back_to_its_accountable_principal() {
        let mut review = stage(
            StageNameV1::Review,
            StageVerdict::Go,
            "service/orchestration",
            &[],
        );
        review.model_invocations = None;
        let code = stage(
            StageNameV1::Code,
            StageVerdict::Report,
            "service/orchestration",
            &[("provider-a", "model-alpha")],
        );
        let stages = vec![code, review];
        let review_ids = named_stage_identities(&stages, StageNameV1::Review);
        assert_eq!(
            review_ids.into_iter().collect::<Vec<_>>(),
            vec!["actor:service/orchestration".to_owned()]
        );
    }
}
