//! The merge-policy engine's decision properties, proved without a
//! database or a repository (SALSA-3-26 ACs 1, 2, 3, 6).
//!
//! These exercise the pure seam deliberately: the evaluator takes
//! recorded facts and an operator-authored bar and returns a verdict,
//! with no clock, no network, and no working tree in the path. That is
//! what makes "same inputs, same verdict" a property rather than a hope,
//! and it is why the durable tests in `merge_postgres.rs` only have to
//! prove ordering and durability, not decision logic.

use std::collections::BTreeSet;

use contracts::RiskTier;
use merge::bars::MergeBars;
use merge::evaluator::{MergeDecision, MergeInputs, evaluate};
use merge::predicates::{EvidenceFacts, Predicate};
use merge::ratchet::TrackRecord;
use merge::revert::RevertReadiness;
use merge::sampling::SamplingPosition;
use merge::tier;
use uuid::Uuid;

/// The bar file the factory actually ships. Every test that is making a
/// claim about the *shipped posture* reads this, not a fixture.
fn shipped_bars() -> MergeBars {
    MergeBars::load_from_root(&repo_root()).expect("the shipped bar file must load")
}

fn repo_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Evidence that satisfies every predicate in the closed vocabulary.
fn clean_facts() -> EvidenceFacts {
    EvidenceFacts {
        terminal_outcome_accepted: true,
        result_tree_digest: Some(format!("sha256:{}", "1".repeat(64))),
        chain_verified: true,
        publication_digest_agreement: true,
        path_agreement: true,
        policy_exceptions: Vec::new(),
        test_stage_pass: true,
        review_stage_go: true,
        review_identities: ["reviewer-a".to_owned()].into_iter().collect(),
        code_identities: ["coder-a".to_owned()].into_iter().collect(),
        budget_compliant: true,
    }
}

/// A ready revert path, as the gated round-trip test proves on a real
/// repository.
fn ready() -> RevertReadiness {
    RevertReadiness::ready_for_test()
}

struct Case {
    request_id: Uuid,
    declared: RiskTier,
    actual: RiskTier,
    facts: EvidenceFacts,
    track_record: TrackRecord,
    revert: RevertReadiness,
    sampling: SamplingPosition,
}

impl Case {
    fn new(tier: RiskTier) -> Self {
        Self {
            request_id: Uuid::from_u128(1),
            declared: tier,
            actual: tier,
            facts: clean_facts(),
            track_record: TrackRecord::empty(),
            revert: ready(),
            sampling: SamplingPosition::default(),
        }
    }

    fn decide(&self, bars: &MergeBars) -> merge::evaluator::MergeVerdict {
        evaluate(&MergeInputs {
            request_id: self.request_id,
            workflow: merge::WorkflowType::ExecutionLoop,
            declared_tier: self.declared,
            actual_tier: self.actual,
            bars,
            facts: &self.facts,
            track_record: &self.track_record,
            revert_readiness: &self.revert,
            sampling: self.sampling,
        })
    }
}

// ---------------------------------------------------------------------
// AC1 — determinism.
// ---------------------------------------------------------------------

#[test]
fn the_same_evidence_fixture_always_produces_the_same_verdict() {
    let bars = shipped_bars();
    let case = Case::new(RiskTier::T1);
    let first = case.decide(&bars);
    for _ in 0..64 {
        let again = case.decide(&bars);
        assert_eq!(
            again, first,
            "the evaluator must be a pure function of its inputs"
        );
        assert_eq!(again.verdict_digest, first.verdict_digest);
    }
    assert!(
        first.digest_is_intact(),
        "a verdict's digest must recompute from its own contents"
    );
}

#[test]
fn a_verdict_digest_changes_when_any_decided_field_changes() {
    let bars = shipped_bars();
    let base = Case::new(RiskTier::T1).decide(&bars);

    let mut tier_changed = Case::new(RiskTier::T1);
    tier_changed.declared = RiskTier::T2;
    tier_changed.actual = RiskTier::T2;
    assert_ne!(
        tier_changed.decide(&bars).verdict_digest,
        base.verdict_digest
    );

    let mut defective = Case::new(RiskTier::T1);
    defective.facts.test_stage_pass = false;
    assert_ne!(defective.decide(&bars).verdict_digest, base.verdict_digest);

    let mut other_request = Case::new(RiskTier::T1);
    other_request.request_id = Uuid::from_u128(2);
    assert_ne!(
        other_request.decide(&bars).verdict_digest,
        base.verdict_digest
    );
}

// ---------------------------------------------------------------------
// AC2 — the bar file drives the verdict; no code change changes a bar.
// ---------------------------------------------------------------------

/// Writes a bar file into a temporary root and loads it, so a test can
/// state a policy in data and watch the verdict follow.
fn bars_from(toml: &str) -> (tempfile::TempDir, MergeBars) {
    let root = tempfile::tempdir().expect("temp root");
    std::fs::create_dir_all(root.path().join("config")).expect("config dir");
    std::fs::write(
        root.path().join("config/merge-bars.v1.toml"),
        toml.as_bytes(),
    )
    .expect("write bar file");
    let bars = MergeBars::load_from_root(root.path()).expect("the fixture bar file must load");
    (root, bars)
}

const PERMISSIVE_T1: &str = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T1]
autonomy = "sampled"
required = ["chain-verified"]
"#;

const STRICT_T1: &str = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T1]
autonomy = "sampled"
required = ["chain-verified", "review-independent-of-code"]
"#;

const PARKING_T1: &str = r#"
version = "merge-bars.v1"
target_branch = "main"

[bars.execution-loop.T1]
autonomy = "mandatory"
required = ["chain-verified"]
"#;

#[test]
fn changing_only_the_bar_file_changes_the_verdict() {
    // One fixture: evidence where the reviewer is the same identity that
    // wrote the code. Nothing about it changes across the three runs.
    let mut case = Case::new(RiskTier::T1);
    case.facts.review_identities = ["same-identity".to_owned()].into_iter().collect();
    case.facts.code_identities = ["same-identity".to_owned()].into_iter().collect();

    let (_permissive_root, permissive) = bars_from(PERMISSIVE_T1);
    let (_strict_root, strict) = bars_from(STRICT_T1);
    let (_parking_root, parking) = bars_from(PARKING_T1);

    // A bar that does not require reviewer independence merges it.
    let lenient = case.decide(&permissive);
    assert_eq!(lenient.decision, MergeDecision::SampleMerge);
    assert!(lenient.unmet.is_empty());

    // The same evidence, under a bar that does require it, parks — with
    // the predicate named.
    let demanding = case.decide(&strict);
    assert_eq!(demanding.decision, MergeDecision::HoldForHuman);
    assert_eq!(demanding.unmet, vec![Predicate::ReviewIndependentOfCode]);

    // And an operator who simply wants a human on every T1 merge writes
    // that, with no change to the required predicates.
    let withheld = case.decide(&parking);
    assert_eq!(withheld.decision, MergeDecision::HoldForHuman);
    assert!(
        withheld.unmet.is_empty(),
        "parking by granted autonomy is not a predicate failure"
    );
}

#[test]
fn a_cell_the_bar_file_does_not_name_merges_nothing() {
    let (_root, bars) = bars_from(PERMISSIVE_T1);
    // T0 is simply absent from this bar file.
    let verdict = Case::new(RiskTier::T0).decide(&bars);
    assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
    assert!(
        verdict
            .reasons
            .iter()
            .any(|reason| reason.contains("bar-absent")),
        "an unnamed cell must say so: {:?}",
        verdict.reasons
    );
}

#[test]
fn an_unparseable_bar_file_grants_nothing() {
    let root = tempfile::tempdir().expect("temp root");
    std::fs::create_dir_all(root.path().join("config")).expect("config dir");
    for bad in [
        // An unknown predicate id.
        "version = \"merge-bars.v1\"\ntarget_branch = \"main\"\n\
         [bars.execution-loop.T1]\nautonomy = \"sampled\"\nrequired = [\"vibes-good\"]\n",
        // An unknown autonomy word.
        "version = \"merge-bars.v1\"\ntarget_branch = \"main\"\n\
         [bars.execution-loop.T1]\nautonomy = \"yolo\"\nrequired = []\n",
        // An unknown workflow type.
        "version = \"merge-bars.v1\"\ntarget_branch = \"main\"\n\
         [bars.vibes-loop.T1]\nautonomy = \"sampled\"\nrequired = []\n",
        // An unknown tier.
        "version = \"merge-bars.v1\"\ntarget_branch = \"main\"\n\
         [bars.execution-loop.T9]\nautonomy = \"sampled\"\nrequired = []\n",
        // A version this engine does not speak.
        "version = \"merge-bars.v2\"\ntarget_branch = \"main\"\n",
    ] {
        std::fs::write(root.path().join("config/merge-bars.v1.toml"), bad).expect("write");
        assert!(
            MergeBars::load_from_root(root.path()).is_err(),
            "the loader must fail closed on: {bad}"
        );
    }
}

// ---------------------------------------------------------------------
// AC3 — tier recomputed from the paths the merge would actually change.
// ---------------------------------------------------------------------

/// A root carrying a `.lockedfiles` of its own, so the test states the
/// frozen globs it is testing against instead of depending on the
/// factory's current list.
fn root_with_locked(globs: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("temp root");
    std::fs::write(root.path().join(".lockedfiles"), globs).expect("write .lockedfiles");
    root
}

#[test]
fn a_result_touching_a_locked_glob_is_tier_three_whatever_the_envelope_said() {
    let root = root_with_locked("contracts/schemas/**\ndocs/architecture/adr/**\n");
    let actual = tier::classify_actual(
        "mario-guerra/mambo",
        "refs/heads/main",
        &[
            "docs/reports/phase-3/note.md".to_owned(),
            "contracts/schemas/evidence-envelope.v2.schema.json".to_owned(),
        ],
        root.path(),
    )
    .expect("classification");
    assert_eq!(actual.tier, RiskTier::T3);
    assert!(actual.rule.contains("locked-path"), "rule: {}", actual.rule);

    // The envelope claimed a trivial docs change; the engine takes the
    // max and parks.
    let bars = shipped_bars();
    let mut case = Case::new(RiskTier::T0);
    case.actual = actual.tier;
    case.facts.path_agreement = false;
    let verdict = case.decide(&bars);
    assert_eq!(verdict.declared_tier, RiskTier::T0);
    assert_eq!(verdict.effective_tier, RiskTier::T3);
    assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
    assert!(
        verdict.unmet.contains(&Predicate::PathAgreement),
        "the disagreement must be named: {:?}",
        verdict.unmet
    );
}

#[test]
fn tier_three_parks_even_with_flawless_evidence_and_a_permissive_bar() {
    // The honesty bound of ADR-0011 §8 is in code, not in the bar file,
    // so no bar edit can talk the engine into an unattended tier-3 merge.
    let (_root, bars) = bars_from(
        "version = \"merge-bars.v1\"\ntarget_branch = \"main\"\n\
         [bars.execution-loop.T3]\nautonomy = \"auto\"\nrequired = []\n",
    );
    let mut case = Case::new(RiskTier::T3);
    case.track_record = perfect_record();
    let verdict = case.decide(&bars);
    assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
    assert_eq!(verdict.effective_autonomy, merge::Autonomy::Mandatory);
}

#[test]
fn an_empty_change_set_fails_closed_to_tier_three() {
    let root = root_with_locked("contracts/schemas/**\n");
    let actual = tier::classify_actual("mario-guerra/mambo", "refs/heads/main", &[], root.path())
        .expect("classification");
    assert_eq!(actual.tier, RiskTier::T3);
}

// ---------------------------------------------------------------------
// AC6 — the mechanical sampling floor, over a population.
// ---------------------------------------------------------------------

/// A track record that would satisfy any ratchet condition, used to show
/// that the floor is not something a good history buys its way out of.
fn perfect_record() -> TrackRecord {
    TrackRecord {
        considered: merge::ratchet::WINDOW as u32,
        accepted: merge::ratchet::WINDOW as u32,
        soaking: 0,
        reverts: 0,
        policy_violations: 0,
        demoted: false,
        demotion_reasons: Vec::new(),
        justifies_auto: true,
        promotion_eligible: true,
    }
}

#[test]
fn at_least_a_tenth_of_merged_results_are_queued_for_review() {
    let bars = shipped_bars();
    let mut sampling = SamplingPosition::default();
    let mut merged = 0_u32;
    let mut sampled = 0_u32;

    for index in 0..500_u128 {
        let mut case = Case::new(RiskTier::T1);
        case.request_id = Uuid::from_u128(index);
        case.track_record = perfect_record();
        case.sampling = sampling;
        let verdict = case.decide(&bars);
        assert_eq!(
            verdict.decision,
            MergeDecision::SampleMerge,
            "the shipped T1 bar merges clean evidence under review"
        );
        merged += 1;
        if verdict.sampled {
            sampled += 1;
        }
        sampling = sampling.advanced(verdict.sampled);

        // The floor holds at every prefix, not merely at the end: an
        // operator who stops reading on any day has still seen a tenth.
        assert!(
            u64::from(sampled) * 100 >= u64::from(merged) * 10,
            "after {merged} merges only {sampled} were sampled"
        );
    }
    assert!(sampled >= 50, "{sampled} of {merged} sampled");
}

#[test]
fn the_floor_applies_per_cell_and_not_across_cells() {
    // A cell with a long clean history does not inherit another cell's
    // sampling credit: each (workflow, tier) carries its own position.
    let bars = shipped_bars();
    for tier in [RiskTier::T0, RiskTier::T1, RiskTier::T2] {
        let mut case = Case::new(tier);
        case.track_record = perfect_record();
        case.sampling = SamplingPosition::default();
        let verdict = case.decide(&bars);
        assert!(
            verdict.sampled,
            "the first merge of the {} cell must be sampled",
            tier.as_str()
        );
    }
}

// ---------------------------------------------------------------------
// The shipped posture (ADR-0011 §8).
// ---------------------------------------------------------------------

#[test]
fn the_shipped_bars_grant_no_unattended_merge_in_any_cell() {
    let bars = shipped_bars();
    for workflow in merge::WorkflowType::ALL {
        for tier in RiskTier::ALL {
            let Some(bar) = bars.bar(*workflow, *tier) else {
                continue;
            };
            assert_ne!(
                bar.autonomy,
                merge::Autonomy::Auto,
                "the shipped posture grants `auto` to {}/{}",
                workflow.as_str(),
                tier.as_str()
            );
        }
    }
}

#[test]
fn an_absent_revert_path_withdraws_every_grant() {
    let bars = shipped_bars();
    for tier in [RiskTier::T0, RiskTier::T1, RiskTier::T2] {
        let mut case = Case::new(tier);
        case.track_record = perfect_record();
        case.revert = RevertReadiness::unavailable("git is unavailable");
        let verdict = case.decide(&bars);
        assert_eq!(
            verdict.decision,
            MergeDecision::HoldForHuman,
            "{} merged with no proven way back",
            tier.as_str()
        );
        assert!(
            verdict
                .reasons
                .iter()
                .any(|reason| reason.contains("revert")),
            "the reason must name reversibility: {:?}",
            verdict.reasons
        );
    }
}

#[test]
fn every_unmet_predicate_is_named_on_the_verdict() {
    let bars = shipped_bars();
    let mut case = Case::new(RiskTier::T2);
    case.facts.test_stage_pass = false;
    case.facts.review_stage_go = false;
    case.facts.budget_compliant = false;
    case.facts.review_identities = BTreeSet::new();
    let verdict = case.decide(&bars);
    assert_eq!(verdict.decision, MergeDecision::HoldForHuman);
    for expected in [
        Predicate::TestStagePass,
        Predicate::ReviewStageGo,
        Predicate::ReviewIndependentOfCode,
        Predicate::BudgetCompliance,
    ] {
        assert!(
            verdict.unmet.contains(&expected),
            "{expected} is unmet but unnamed: {:?}",
            verdict.unmet
        );
    }
    // And a parked verdict still carries the digest an approval binds to.
    assert!(merge::approvals_digest_shape(&verdict.verdict_digest));
}
