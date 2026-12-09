//! The closed evidence-predicate vocabulary and the facts it reads.
//!
//! ADR-0011 decision 1: a merge verdict is a pure function of recorded
//! evidence. Every predicate here answers a question about *facts already
//! in the chain* (plus the two engine-computed facts the chain cannot
//! hold: whether whole-chain verification was clean, and whether a
//! durable publication exists at the same result tree). No predicate
//! re-derives anything from a working tree, asks a model, or looks at the
//! clock.

use std::collections::BTreeSet;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The closed predicate vocabulary. The bar file names predicates by
/// these strings; an unknown name refuses the whole bar file.
///
/// The ordering is the canonical reporting order of satisfied and unmet
/// lists, so verdict digests do not depend on bar authoring order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Predicate {
    /// The request's terminal evidence record is an accepted outcome.
    TerminalOutcomeAccepted,
    /// That record binds a result-tree digest.
    ResultTreeBound,
    /// Whole-chain verification was clean at evaluation time.
    ChainVerified,
    /// A durable publication record exists for the request at the same
    /// result-tree digest the terminal record binds.
    PublicationDigestAgreement,
    /// The actual changed paths do not classify above the declared tier.
    PathAgreement,
    /// The terminal record carries no policy exception.
    NoPolicyExceptions,
    /// A test stage ran and passed.
    TestStagePass,
    /// A review stage ran and returned `go`.
    ReviewStageGo,
    /// The review stage's identity set is non-empty and disjoint from the
    /// code stage's, so the reviewer is not grading its own work.
    ReviewIndependentOfCode,
    /// Budget utilization is within the declared envelope.
    BudgetCompliance,
}

impl Predicate {
    /// The canonical bar-file and evidence spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TerminalOutcomeAccepted => "terminal-outcome-accepted",
            Self::ResultTreeBound => "result-tree-bound",
            Self::ChainVerified => "chain-verified",
            Self::PublicationDigestAgreement => "publication-digest-agreement",
            Self::PathAgreement => "path-agreement",
            Self::NoPolicyExceptions => "no-policy-exceptions",
            Self::TestStagePass => "test-stage-pass",
            Self::ReviewStageGo => "review-stage-go",
            Self::ReviewIndependentOfCode => "review-independent-of-code",
            Self::BudgetCompliance => "budget-compliance",
        }
    }

    /// Parses a bar-file predicate id; fail-closed on anything else.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.as_str() == name)
    }

    /// Every predicate, in canonical order.
    pub const ALL: [Self; 10] = [
        Self::TerminalOutcomeAccepted,
        Self::ResultTreeBound,
        Self::ChainVerified,
        Self::PublicationDigestAgreement,
        Self::PathAgreement,
        Self::NoPolicyExceptions,
        Self::TestStagePass,
        Self::ReviewStageGo,
        Self::ReviewIndependentOfCode,
        Self::BudgetCompliance,
    ];

    /// Evaluates this predicate against the recorded facts.
    #[must_use]
    pub fn holds(self, facts: &EvidenceFacts) -> bool {
        match self {
            Self::TerminalOutcomeAccepted => facts.terminal_outcome_accepted,
            Self::ResultTreeBound => facts
                .result_tree_digest
                .as_deref()
                .is_some_and(|digest| !digest.is_empty()),
            Self::ChainVerified => facts.chain_verified,
            Self::PublicationDigestAgreement => facts.publication_digest_agreement,
            Self::PathAgreement => facts.path_agreement,
            Self::NoPolicyExceptions => facts.policy_exceptions.is_empty(),
            Self::TestStagePass => facts.test_stage_pass,
            Self::ReviewStageGo => facts.review_stage_go,
            Self::ReviewIndependentOfCode => {
                !facts.review_identities.is_empty()
                    && facts.review_identities.is_disjoint(&facts.code_identities)
            }
            Self::BudgetCompliance => facts.budget_compliant,
        }
    }
}

impl fmt::Display for Predicate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The recorded facts a verdict is a function of.
///
/// Every field is derived from the evidence chain, the publication
/// ledger, or chain verification — never from a working tree. The
/// evaluator takes this by reference and touches nothing else, which is
/// what makes a verdict replayable (ADR-0011 decision 6).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceFacts {
    /// The terminal record's outcome is `accepted`.
    pub terminal_outcome_accepted: bool,
    /// The result-tree digest the terminal record binds, if any.
    pub result_tree_digest: Option<String>,
    /// Whole-chain verification was clean.
    pub chain_verified: bool,
    /// A durable publication record exists at the same result tree.
    pub publication_digest_agreement: bool,
    /// The actual changed paths classify no higher than the declared tier.
    pub path_agreement: bool,
    /// Policy exception kinds recorded on the terminal record.
    pub policy_exceptions: Vec<String>,
    /// A test stage ran and passed.
    pub test_stage_pass: bool,
    /// A review stage ran and returned `go`.
    pub review_stage_go: bool,
    /// The opaque identity set behind the review stage: its accountable
    /// principal plus the identity of every invocation it recorded.
    pub review_identities: BTreeSet<String>,
    /// The same identity set for the code stage.
    pub code_identities: BTreeSet<String>,
    /// Budget utilization is within the declared envelope.
    pub budget_compliant: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn satisfied() -> EvidenceFacts {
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

    #[test]
    fn names_round_trip_and_are_unique() {
        let mut seen = BTreeSet::new();
        for predicate in Predicate::ALL {
            assert_eq!(Predicate::from_name(predicate.as_str()), Some(predicate));
            assert!(seen.insert(predicate.as_str()), "{predicate} is duplicated");
        }
        assert_eq!(Predicate::from_name("merge-please"), None);
        assert_eq!(Predicate::from_name(""), None);
    }

    #[test]
    fn all_predicates_hold_on_satisfied_facts() {
        let facts = satisfied();
        for predicate in Predicate::ALL {
            assert!(predicate.holds(&facts), "{predicate} should hold");
        }
    }

    /// A named defect: the predicate it should break, and the single
    /// edit to otherwise-satisfied facts that breaks it.
    type Defect = (Predicate, fn(&mut EvidenceFacts));

    #[test]
    fn each_predicate_fails_on_its_own_defect() {
        let defects: [Defect; 10] = [
            (Predicate::TerminalOutcomeAccepted, |f| {
                f.terminal_outcome_accepted = false;
            }),
            (Predicate::ResultTreeBound, |f| {
                f.result_tree_digest = None;
            }),
            (Predicate::ChainVerified, |f| f.chain_verified = false),
            (Predicate::PublicationDigestAgreement, |f| {
                f.publication_digest_agreement = false;
            }),
            (Predicate::PathAgreement, |f| f.path_agreement = false),
            (Predicate::NoPolicyExceptions, |f| {
                f.policy_exceptions = vec!["budget-overshoot".to_owned()];
            }),
            (Predicate::TestStagePass, |f| f.test_stage_pass = false),
            (Predicate::ReviewStageGo, |f| f.review_stage_go = false),
            (Predicate::ReviewIndependentOfCode, |f| {
                f.review_identities = f.code_identities.clone();
            }),
            (Predicate::BudgetCompliance, |f| f.budget_compliant = false),
        ];
        for (predicate, break_it) in defects {
            let mut facts = satisfied();
            break_it(&mut facts);
            assert!(!predicate.holds(&facts), "{predicate} should fail");
        }
    }

    #[test]
    fn independence_requires_a_non_empty_review_set() {
        let mut facts = satisfied();
        facts.review_identities.clear();
        assert!(
            !Predicate::ReviewIndependentOfCode.holds(&facts),
            "an absent reviewer is not an independent reviewer"
        );
    }

    #[test]
    fn an_empty_result_tree_digest_is_not_bound() {
        let mut facts = satisfied();
        facts.result_tree_digest = Some(String::new());
        assert!(!Predicate::ResultTreeBound.holds(&facts));
    }
}
