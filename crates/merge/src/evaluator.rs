//! The deterministic merge-policy evaluator.
//!
//! ADR-0011 decision 1: a merge verdict is a pure function of recorded
//! evidence and an operator-authored bar. [`evaluate`] takes data and
//! returns a verdict. It performs no I/O, consults no model, reads no
//! clock, and never touches a working tree — so the same inputs always
//! produce the same verdict, and a verdict recorded in the chain can be
//! replayed and disputed.
//!
//! Every gate below *lowers* autonomy. There is no path through this
//! module that raises it: the operator's bar is a ceiling, and the
//! engine's job is to find the honest floor beneath it.

use contracts::RiskTier;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::bars::{Autonomy, MergeBars, WorkflowType};
use crate::predicates::{EvidenceFacts, Predicate};
use crate::ratchet::TrackRecord;
use crate::revert::RevertReadiness;
use crate::sampling::SamplingPosition;
use crate::tier::{higher, rank};

/// What the engine decided to do with a published result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeDecision {
    /// Merge now, under tripwires alone.
    Merge,
    /// Merge now and queue the result for post-hoc human review.
    SampleMerge,
    /// Do not merge; park for a human with named reasons.
    HoldForHuman,
}

impl MergeDecision {
    /// The canonical evidence spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::SampleMerge => "sample-merge",
            Self::HoldForHuman => "hold-for-human",
        }
    }

    /// Whether this decision mutates the target repository.
    #[must_use]
    pub const fn merges(self) -> bool {
        matches!(self, Self::Merge | Self::SampleMerge)
    }
}

impl std::fmt::Display for MergeDecision {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Everything a verdict is a function of.
#[derive(Debug, Clone, Copy)]
pub struct MergeInputs<'a> {
    /// The request whose published result is being decided.
    pub request_id: Uuid,
    /// The workflow type the bar and track record are keyed by.
    pub workflow: WorkflowType,
    /// The tier the request declared at intake.
    pub declared_tier: RiskTier,
    /// The tier recomputed from the paths the result actually changed.
    pub actual_tier: RiskTier,
    /// The operator-authored bar.
    pub bars: &'a MergeBars,
    /// The recorded facts the predicates read.
    pub facts: &'a EvidenceFacts,
    /// The track record derived from the chain for the governing cell.
    pub track_record: &'a TrackRecord,
    /// Whether revert automation is available and passing.
    pub revert_readiness: &'a RevertReadiness,
    /// Where the governing cell stands against the sampling floor.
    pub sampling: SamplingPosition,
}

/// The recorded verdict.
///
/// This is the document the engine appends to the evidence chain before
/// it touches a repository, and the document a human approval is bound
/// to by digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeVerdict {
    /// The request decided.
    pub request_id: Uuid,
    /// The workflow type.
    pub workflow: String,
    /// The decision.
    pub decision: MergeDecision,
    /// The tier the request declared.
    pub declared_tier: RiskTier,
    /// The tier recomputed from actual changed paths.
    pub actual_tier: RiskTier,
    /// The governing tier: the higher of the two.
    pub effective_tier: RiskTier,
    /// The autonomy the bar grants the governing cell.
    pub declared_autonomy: Autonomy,
    /// The autonomy left after every gate lowered it.
    pub effective_autonomy: Autonomy,
    /// Predicates the bar required that hold, in canonical order.
    pub satisfied: Vec<Predicate>,
    /// Predicates the bar required that do not hold, in canonical order.
    pub unmet: Vec<Predicate>,
    /// Named, machine-readable reasons the autonomy was lowered or the
    /// result was parked. Empty for an unconstrained merge.
    pub reasons: Vec<String>,
    /// Whether this merge enters the human-sampling queue.
    pub sampled: bool,
    /// Whether the operator could promote this cell by editing the bar.
    /// Reported only; the engine never promotes itself.
    pub promotion_eligible: bool,
    /// The bar-file version the verdict was computed against.
    pub bars_version: String,
    /// The digest of the exact bar-file bytes.
    pub bars_digest: String,
    /// The digest of this verdict's canonical form. An approval
    /// releasing a parked result is bound to this digest, so a verdict
    /// cannot be approved and then quietly changed.
    pub verdict_digest: String,
}

impl MergeVerdict {
    /// Recomputes the canonical digest of this verdict, ignoring the
    /// digest field itself. A verdict read back from the chain whose
    /// recomputed digest differs has been tampered with.
    #[must_use]
    pub fn recomputed_digest(&self) -> String {
        let mut bare = self.clone();
        bare.verdict_digest = String::new();
        let canonical = serde_json::to_vec(&bare).unwrap_or_default();
        let mut hasher = Sha256::new();
        hasher.update(&canonical);
        // The house digest form, so an approval can bind to it directly.
        format!("sha256:{:x}", hasher.finalize())
    }

    /// Whether the recorded digest matches the verdict's content.
    #[must_use]
    pub fn digest_is_intact(&self) -> bool {
        self.recomputed_digest() == self.verdict_digest
    }
}

/// The reason prefix of every named autonomy-lowering or parking reason.
pub const REASON_PREFIX: &str = "merge.";

/// Evaluates a published result against the bar. Pure: no I/O, no clock,
/// no randomness.
#[must_use]
pub fn evaluate(inputs: &MergeInputs<'_>) -> MergeVerdict {
    let effective_tier = higher(inputs.declared_tier, inputs.actual_tier);
    let mut reasons: Vec<String> = Vec::new();

    if rank(inputs.actual_tier) > rank(inputs.declared_tier) {
        reasons.push(format!(
            "{REASON_PREFIX}tier-raised:{}->{}",
            inputs.declared_tier.as_str(),
            inputs.actual_tier.as_str()
        ));
    }

    let Some(bar) = inputs.bars.bar(inputs.workflow, effective_tier) else {
        // No bar means no grant. An unspelled cell is not an implicit
        // permission.
        reasons.push(format!(
            "{REASON_PREFIX}bar-absent:{}/{}",
            inputs.workflow.as_str(),
            effective_tier.as_str()
        ));
        return finish(
            inputs,
            effective_tier,
            Autonomy::Mandatory,
            Autonomy::Mandatory,
            Vec::new(),
            Vec::new(),
            reasons,
            false,
        );
    };

    let mut satisfied = Vec::new();
    let mut unmet = Vec::new();
    for predicate in &bar.required {
        if predicate.holds(inputs.facts) {
            satisfied.push(*predicate);
        } else {
            unmet.push(*predicate);
        }
    }

    let declared_autonomy = bar.autonomy;
    let mut autonomy = declared_autonomy;

    // Gate 1 — the n=1 honesty bound. One operator cannot supervise a
    // fleet, so tier 3 never merges without a human and tier 2 never
    // exceeds sampled review, however the bar file is edited.
    if effective_tier == RiskTier::T3 {
        if autonomy > Autonomy::Mandatory {
            reasons.push(format!("{REASON_PREFIX}tier-3-requires-human"));
        }
        autonomy = autonomy.min(Autonomy::Mandatory);
    } else if effective_tier == RiskTier::T2 {
        if autonomy > Autonomy::Sampled {
            reasons.push(format!(
                "{REASON_PREFIX}n1-honesty-bound:T2-caps-at-sampled"
            ));
        }
        autonomy = autonomy.min(Autonomy::Sampled);
    }

    // Gate 2 — reversibility. An outcome the factory cannot undo without
    // a human is not an outcome the factory may take without a human.
    if !inputs.revert_readiness.ready && autonomy > Autonomy::Mandatory {
        reasons.push(format!(
            "{REASON_PREFIX}revert-automation-unavailable:{}",
            inputs.revert_readiness.detail
        ));
        autonomy = Autonomy::Mandatory;
    }

    // Gate 3 — automatic demotion. A revert or policy violation in the
    // window restores the stricter gate immediately.
    if inputs.track_record.demoted && autonomy > Autonomy::Mandatory {
        let stricter = stricter(autonomy);
        if stricter != autonomy {
            for reason in &inputs.track_record.demotion_reasons {
                reasons.push(format!("{REASON_PREFIX}{reason}"));
            }
        }
        autonomy = autonomy.min(stricter);
    }

    // Gate 4 — `auto` must be earned by the trailing window, not merely
    // granted. Without the window the cell falls back to sampled review.
    if autonomy == Autonomy::Auto && !inputs.track_record.justifies_auto {
        reasons.push(format!(
            "{REASON_PREFIX}track-record-short:{}/{} accepted",
            inputs.track_record.accepted, inputs.track_record.considered
        ));
        autonomy = Autonomy::Sampled;
    }

    // Any unmet predicate parks the result whatever the autonomy.
    if !unmet.is_empty() {
        for predicate in &unmet {
            reasons.push(format!("{REASON_PREFIX}predicate-unmet:{predicate}"));
        }
        return finish(
            inputs,
            effective_tier,
            declared_autonomy,
            Autonomy::Mandatory,
            satisfied,
            unmet,
            reasons,
            false,
        );
    }

    if autonomy == Autonomy::Mandatory {
        reasons.push(format!("{REASON_PREFIX}autonomy:mandatory-review"));
    }

    let sampled = autonomy != Autonomy::Mandatory && inputs.sampling.must_sample();
    finish(
        inputs,
        effective_tier,
        declared_autonomy,
        autonomy,
        satisfied,
        unmet,
        reasons,
        sampled,
    )
}

const fn stricter(autonomy: Autonomy) -> Autonomy {
    match autonomy {
        Autonomy::Auto => Autonomy::Sampled,
        Autonomy::Sampled | Autonomy::Mandatory => Autonomy::Mandatory,
    }
}

#[allow(clippy::too_many_arguments)]
fn finish(
    inputs: &MergeInputs<'_>,
    effective_tier: RiskTier,
    declared_autonomy: Autonomy,
    effective_autonomy: Autonomy,
    satisfied: Vec<Predicate>,
    unmet: Vec<Predicate>,
    mut reasons: Vec<String>,
    sampled: bool,
) -> MergeVerdict {
    let decision = match effective_autonomy {
        Autonomy::Auto => MergeDecision::Merge,
        Autonomy::Sampled => MergeDecision::SampleMerge,
        Autonomy::Mandatory => MergeDecision::HoldForHuman,
    };
    reasons.sort();
    reasons.dedup();
    let mut verdict = MergeVerdict {
        request_id: inputs.request_id,
        workflow: inputs.workflow.as_str().to_owned(),
        decision,
        declared_tier: inputs.declared_tier,
        actual_tier: inputs.actual_tier,
        effective_tier,
        declared_autonomy,
        effective_autonomy,
        satisfied,
        unmet,
        reasons,
        sampled,
        promotion_eligible: inputs.track_record.promotion_eligible,
        bars_version: inputs.bars.version().to_owned(),
        bars_digest: inputs.bars.digest().to_owned(),
        verdict_digest: String::new(),
    };
    verdict.verdict_digest = verdict.recomputed_digest();
    verdict
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bars::MergeBars;

    const BARS: &str = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T0]
autonomy = "sampled"
required = ["chain-verified", "terminal-outcome-accepted"]

[bars.execution-loop.T1]
autonomy = "auto"
required = ["chain-verified"]

[bars.execution-loop.T2]
autonomy = "auto"
required = ["chain-verified"]

[bars.execution-loop.T3]
autonomy = "auto"
required = ["chain-verified"]
"#;

    fn facts() -> EvidenceFacts {
        EvidenceFacts {
            terminal_outcome_accepted: true,
            result_tree_digest: Some("a".repeat(64)),
            chain_verified: true,
            publication_digest_agreement: true,
            path_agreement: true,
            policy_exceptions: Vec::new(),
            test_stage_pass: true,
            review_stage_go: true,
            review_identities: ["reviewer".to_owned()].into_iter().collect(),
            code_identities: ["coder".to_owned()].into_iter().collect(),
            budget_compliant: true,
        }
    }

    fn ready() -> RevertReadiness {
        RevertReadiness::ready_for_test()
    }

    fn earned() -> TrackRecord {
        TrackRecord {
            considered: 30,
            accepted: 30,
            soaking: 0,
            reverts: 0,
            policy_violations: 0,
            demoted: false,
            demotion_reasons: Vec::new(),
            justifies_auto: true,
            promotion_eligible: true,
        }
    }

    struct Fixture {
        bars: MergeBars,
        facts: EvidenceFacts,
        track: TrackRecord,
        revert: RevertReadiness,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                bars: MergeBars::parse(BARS).expect("bars parse"),
                facts: facts(),
                track: earned(),
                revert: ready(),
            }
        }

        fn verdict(&self, tier: RiskTier) -> MergeVerdict {
            self.verdict_with(tier, tier, SamplingPosition::default())
        }

        fn verdict_with(
            &self,
            declared: RiskTier,
            actual: RiskTier,
            sampling: SamplingPosition,
        ) -> MergeVerdict {
            evaluate(&MergeInputs {
                request_id: Uuid::from_u128(7),
                workflow: WorkflowType::ExecutionLoop,
                declared_tier: declared,
                actual_tier: actual,
                bars: &self.bars,
                facts: &self.facts,
                track_record: &self.track,
                revert_readiness: &self.revert,
                sampling,
            })
        }
    }

    #[test]
    fn identical_inputs_produce_an_identical_verdict() {
        let fixture = Fixture::new();
        let first = fixture.verdict(RiskTier::T1);
        let second = fixture.verdict(RiskTier::T1);
        assert_eq!(first, second);
        assert_eq!(first.verdict_digest, second.verdict_digest);
        assert!(first.digest_is_intact());
    }

    #[test]
    fn an_earned_auto_bar_merges() {
        let fixture = Fixture::new();
        let verdict = fixture.verdict(RiskTier::T1);
        assert_eq!(verdict.decision, MergeDecision::Merge);
        assert_eq!(verdict.effective_autonomy, Autonomy::Auto);
    }

    #[test]
    fn a_sampled_bar_sample_merges() {
        let fixture = Fixture::new();
        let verdict = fixture.verdict(RiskTier::T0);
        assert_eq!(verdict.decision, MergeDecision::SampleMerge);
        assert!(verdict.sampled, "the first merge of a cell is sampled");
    }

    #[test]
    fn an_unmet_predicate_parks_the_result_and_names_it() {
        let mut fixture = Fixture::new();
        fixture.facts.chain_verified = false;
        let verdict = fixture.verdict(RiskTier::T1);
        assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
        assert_eq!(verdict.unmet, vec![Predicate::ChainVerified]);
        assert!(
            verdict
                .reasons
                .contains(&"merge.predicate-unmet:chain-verified".to_owned()),
            "{:?}",
            verdict.reasons
        );
        assert!(!verdict.sampled, "a parked result is not a sampled merge");
    }

    #[test]
    fn tier_three_never_merges_however_the_bar_is_written() {
        let fixture = Fixture::new();
        let verdict = fixture.verdict(RiskTier::T3);
        assert_eq!(verdict.declared_autonomy, Autonomy::Auto);
        assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
        assert!(
            verdict
                .reasons
                .contains(&"merge.tier-3-requires-human".to_owned())
        );
    }

    #[test]
    fn tier_two_never_exceeds_sampled_review() {
        let fixture = Fixture::new();
        let verdict = fixture.verdict(RiskTier::T2);
        assert_eq!(verdict.decision, MergeDecision::SampleMerge);
        assert!(
            verdict
                .reasons
                .contains(&"merge.n1-honesty-bound:T2-caps-at-sampled".to_owned())
        );
    }

    #[test]
    fn actual_paths_raise_the_governing_tier_and_the_bar_with_it() {
        let fixture = Fixture::new();
        let verdict = fixture.verdict_with(RiskTier::T0, RiskTier::T3, SamplingPosition::default());
        assert_eq!(verdict.effective_tier, RiskTier::T3);
        assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
        assert!(
            verdict
                .reasons
                .contains(&"merge.tier-raised:T0->T3".to_owned())
        );
    }

    #[test]
    fn a_declared_tier_can_raise_but_never_lower_the_bar() {
        let fixture = Fixture::new();
        let verdict = fixture.verdict_with(RiskTier::T3, RiskTier::T0, SamplingPosition::default());
        assert_eq!(verdict.effective_tier, RiskTier::T3);
        assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
    }

    #[test]
    fn missing_revert_automation_parks_everything() {
        let mut fixture = Fixture::new();
        fixture.revert = RevertReadiness::unavailable("no revert path for repo class");
        let verdict = fixture.verdict(RiskTier::T1);
        assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
        assert!(
            verdict
                .reasons
                .iter()
                .any(|reason| reason.starts_with("merge.revert-automation-unavailable:")),
            "{:?}",
            verdict.reasons
        );
    }

    #[test]
    fn a_short_track_record_falls_back_from_auto_to_sampled() {
        let mut fixture = Fixture::new();
        fixture.track = TrackRecord::empty();
        let verdict = fixture.verdict(RiskTier::T1);
        assert_eq!(verdict.decision, MergeDecision::SampleMerge);
        assert!(
            verdict
                .reasons
                .contains(&"merge.track-record-short:0/0 accepted".to_owned()),
            "{:?}",
            verdict.reasons
        );
    }

    #[test]
    fn a_demotion_restores_the_stricter_gate() {
        let mut fixture = Fixture::new();
        fixture.track = TrackRecord {
            demoted: true,
            demotion_reasons: vec!["ratchet.revert:abc".to_owned()],
            justifies_auto: false,
            promotion_eligible: false,
            ..earned()
        };
        // auto → sampled (one step), and the short window keeps it there.
        let auto_cell = fixture.verdict(RiskTier::T1);
        assert_eq!(auto_cell.decision, MergeDecision::SampleMerge);
        assert!(
            auto_cell
                .reasons
                .contains(&"merge.ratchet.revert:abc".to_owned())
        );
        // sampled → mandatory (one step).
        let sampled_cell = fixture.verdict(RiskTier::T0);
        assert_eq!(sampled_cell.decision, MergeDecision::HoldForHuman);
    }

    #[test]
    fn an_absent_bar_cell_is_not_an_implicit_grant() {
        let minimal = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T0]
autonomy = "sampled"
required = []
"#;
        let fixture = Fixture {
            bars: MergeBars::parse(minimal).expect("bars parse"),
            ..Fixture::new()
        };
        let verdict = fixture.verdict(RiskTier::T2);
        assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
        assert!(
            verdict
                .reasons
                .contains(&"merge.bar-absent:execution-loop/T2".to_owned())
        );
    }

    #[test]
    fn a_changed_bar_changes_the_verdict_without_a_code_change() {
        let fixture = Fixture::new();
        let before = fixture.verdict(RiskTier::T0);
        assert_eq!(before.decision, MergeDecision::SampleMerge);

        let stricter_bars = BARS.replace(
            "[bars.execution-loop.T0]\nautonomy = \"sampled\"",
            "[bars.execution-loop.T0]\nautonomy = \"mandatory\"",
        );
        let stricter_fixture = Fixture {
            bars: MergeBars::parse(&stricter_bars).expect("bars parse"),
            ..Fixture::new()
        };
        let after = stricter_fixture.verdict(RiskTier::T0);
        assert_eq!(after.decision, MergeDecision::HoldForHuman);
        assert_ne!(before.bars_digest, after.bars_digest);
    }

    #[test]
    fn adding_a_predicate_to_a_bar_can_park_a_previously_merging_result() {
        let mut fixture = Fixture::new();
        fixture.facts.review_stage_go = false;
        assert_eq!(
            fixture.verdict(RiskTier::T0).decision,
            MergeDecision::SampleMerge
        );

        let raised = BARS.replace(
            r#"required = ["chain-verified", "terminal-outcome-accepted"]"#,
            r#"required = ["chain-verified", "terminal-outcome-accepted", "review-stage-go"]"#,
        );
        let raised_fixture = Fixture {
            bars: MergeBars::parse(&raised).expect("bars parse"),
            facts: fixture.facts.clone(),
            track: earned(),
            revert: ready(),
        };
        let verdict = raised_fixture.verdict(RiskTier::T0);
        assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
        assert_eq!(verdict.unmet, vec![Predicate::ReviewStageGo]);
    }

    #[test]
    fn the_sampling_floor_is_applied_to_merge_decisions() {
        let fixture = Fixture::new();
        let mut position = SamplingPosition::default();
        let mut sampled = 0_u32;
        for _ in 0..30 {
            let verdict = fixture.verdict_with(RiskTier::T0, RiskTier::T0, position);
            assert_eq!(verdict.decision, MergeDecision::SampleMerge);
            sampled += u32::from(verdict.sampled);
            position = position.advanced(verdict.sampled);
        }
        assert!(sampled * 100 >= 30 * 10, "{sampled} of 30 sampled");
    }

    #[test]
    fn tampering_with_a_recorded_verdict_breaks_its_digest() {
        let fixture = Fixture::new();
        let mut verdict = fixture.verdict(RiskTier::T0);
        assert!(verdict.digest_is_intact());
        verdict.decision = MergeDecision::Merge;
        assert!(!verdict.digest_is_intact());
    }

    #[test]
    fn reasons_are_sorted_and_deduplicated() {
        let mut fixture = Fixture::new();
        fixture.facts.chain_verified = false;
        fixture.facts.terminal_outcome_accepted = false;
        let verdict = fixture.verdict(RiskTier::T0);
        let mut sorted = verdict.reasons.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(verdict.reasons, sorted);
    }
}
