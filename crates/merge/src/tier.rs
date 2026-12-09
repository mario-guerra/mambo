//! Tier recomputation from the *actual* changed paths.
//!
//! ADR-0011 decision 3: the tier a request declared at intake is a
//! requester assertion. The tier that governs a merge is recomputed from
//! the paths the result actually changed, and the governing tier is the
//! higher of the two — a declared tier may raise the bar it faces, never
//! lower it. A result that touches a `.lockedfiles` path lands at tier 3
//! and parks for a human whatever it declared.
//!
//! The recomputation reuses the landed intake classifier verbatim
//! ([`intake::classify_landed_request_with_root`]) rather than
//! reimplementing path classification: two classifiers that can disagree
//! are worse than one that can be wrong.

use std::path::Path;

use contracts::{RequestTarget, RequestType, RiskTier};

/// The classification of a result's actual changed paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActualClassification {
    /// The tier the changed paths classify to.
    pub tier: RiskTier,
    /// The classifier rule that produced it, recorded on the verdict.
    pub rule: String,
    /// The changed paths that were classified, sorted.
    pub paths: Vec<String>,
}

/// Why tier recomputation failed. A failure is never "assume the
/// declared tier" — the caller parks the result for a human.
#[derive(Debug)]
pub enum TierError {
    /// `.lockedfiles` could not be read from the trusted root.
    LockedFiles(String),
}

impl std::fmt::Display for TierError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::LockedFiles(detail) => {
                write!(formatter, "locked-path policy is not loadable: {detail}")
            }
        }
    }
}

impl std::error::Error for TierError {}

/// The ordinal of a tier, lowest risk first. Used to order tiers and as
/// the bar-table key; [`RiskTier`] itself is a frozen contract enum with
/// no ordering of its own.
#[must_use]
pub const fn rank(tier: RiskTier) -> u8 {
    match tier {
        RiskTier::T0 => 0,
        RiskTier::T1 => 1,
        RiskTier::T2 => 2,
        RiskTier::T3 => 3,
    }
}

/// The tier of a given ordinal.
#[must_use]
pub const fn of_rank(rank: u8) -> RiskTier {
    match rank {
        0 => RiskTier::T0,
        1 => RiskTier::T1,
        2 => RiskTier::T2,
        _ => RiskTier::T3,
    }
}

/// The higher-risk of two tiers. Monotonic: the governing tier can only
/// ever be raised.
#[must_use]
pub fn higher(left: RiskTier, right: RiskTier) -> RiskTier {
    if rank(left) >= rank(right) {
        left
    } else {
        right
    }
}

/// Recomputes the tier of the paths a published result actually changed.
///
/// `repo` is the target repository name the result was published for and
/// `trusted_root` is the factory's own checkout, from which the normative
/// `.lockedfiles` is read. An empty path set classifies fail-closed to
/// tier 3, exactly as an undeclared path set does at intake.
///
/// # Errors
/// Returns [`TierError`] when `.lockedfiles` cannot be read from
/// `trusted_root`; the caller must park rather than guess.
pub fn classify_actual(
    repo: &str,
    git_ref: &str,
    changed_paths: &[String],
    trusted_root: &Path,
) -> Result<ActualClassification, TierError> {
    let mut paths: Vec<String> = changed_paths.to_vec();
    paths.sort();
    paths.dedup();
    let targets = vec![RequestTarget {
        repo: repo.to_owned(),
        git_ref: git_ref.to_owned(),
        paths: Some(paths.clone()),
    }];
    let classification =
        intake::classify_landed_request_with_root(RequestType::Implement, &targets, trusted_root)
            .map_err(|error| TierError::LockedFiles(format!("{error:?}")))?;
    Ok(ActualClassification {
        tier: classification.tier,
        rule: classification.rule,
        paths,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn ranks_order_tiers_by_risk() {
        assert_eq!(higher(RiskTier::T0, RiskTier::T2), RiskTier::T2);
        assert_eq!(higher(RiskTier::T3, RiskTier::T1), RiskTier::T3);
        assert_eq!(higher(RiskTier::T1, RiskTier::T1), RiskTier::T1);
        for tier in RiskTier::ALL {
            assert_eq!(of_rank(rank(*tier)), *tier);
        }
    }

    #[test]
    fn documentation_paths_classify_low() {
        let actual = classify_actual(
            "mambo",
            "refs/heads/main",
            &["docs/reports/phase-3/note.md".to_owned()],
            &root(),
        )
        .expect("classifies");
        assert_eq!(actual.tier, RiskTier::T0);
    }

    #[test]
    fn source_paths_classify_to_production_tier() {
        let actual = classify_actual(
            "mambo",
            "refs/heads/main",
            &["crates/merge/src/tier.rs".to_owned()],
            &root(),
        )
        .expect("classifies");
        assert_eq!(actual.tier, RiskTier::T2);
    }

    #[test]
    fn a_locked_path_classifies_to_tier_three() {
        let actual = classify_actual(
            "mambo",
            "refs/heads/main",
            &[
                "docs/reports/phase-3/note.md".to_owned(),
                "contracts/schemas/evidence-envelope.v2.schema.json".to_owned(),
            ],
            &root(),
        )
        .expect("classifies");
        assert_eq!(actual.tier, RiskTier::T3);
        assert!(actual.rule.ends_with("locked-path"), "{}", actual.rule);
    }

    #[test]
    fn an_empty_change_set_fails_closed() {
        let actual = classify_actual("mambo", "refs/heads/main", &[], &root()).expect("classifies");
        assert_eq!(actual.tier, RiskTier::T3);
    }

    #[test]
    fn paths_are_sorted_and_deduplicated() {
        let actual = classify_actual(
            "mambo",
            "refs/heads/main",
            &[
                "docs/b.md".to_owned(),
                "docs/a.md".to_owned(),
                "docs/b.md".to_owned(),
            ],
            &root(),
        )
        .expect("classifies");
        assert_eq!(actual.paths, vec!["docs/a.md", "docs/b.md"]);
    }
}
