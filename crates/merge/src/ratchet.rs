//! The track-record ratchet, computed from the chain on every evaluation.
//!
//! ADR-0011 decision 5 and `risk-tiers.v0`: autonomy is earned, not
//! configured. The ratchet is *derived* from the evidence chain each time
//! a verdict is computed — there is no mutable "current autonomy" table
//! to drift, be edited, or be forgotten. The engine reports promotion
//! eligibility; it never promotes itself. Demotion is automatic and
//! immediate.
//!
//! An outcome counts as accepted only on objective grounds: the result
//! merged unmodified, CI was green, it was not reverted, and it has
//! survived the soak window. "A human did not complain" is not evidence.

use std::collections::BTreeSet;

use chrono::{DateTime, Duration, Utc};
use contracts::RiskTier;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::bars::{Autonomy, WorkflowType};

/// The trailing window `risk-tiers.v0` measures a track record over.
pub const WINDOW: usize = 30;

/// The acceptance rate (percent) a window must clear to justify `auto`.
pub const ACCEPTANCE_PERCENT: u32 = 95;

/// How long a merge must survive before it counts as a settled outcome.
/// Shorter than this it is still soaking and counts as neither accepted
/// nor rejected — which can only delay promotion, never accelerate it.
pub const SOAK_DAYS: i64 = 14;

/// One merge the engine performed, as read back from the chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeObservation {
    /// The request whose published result was merged.
    pub request_id: Uuid,
    /// The workflow type the merge was keyed under.
    pub workflow: WorkflowType,
    /// The effective tier the merge was decided at.
    pub tier: RiskTier,
    /// When the merge record was appended.
    pub merged_at: DateTime<Utc>,
    /// The autonomy the merge was performed under.
    pub autonomy: Autonomy,
    /// The result merged unmodified (no human edit between publication
    /// and merge).
    pub merged_unmodified: bool,
    /// CI was green on the merged result.
    pub ci_green: bool,
    /// A revert record for this merge exists in the chain.
    pub reverted: bool,
    /// A policy violation was recorded against this merge.
    pub policy_violation: bool,
    /// The merge entered the human-sampling queue.
    pub sampled: bool,
}

impl MergeObservation {
    /// Whether this merge has settled into an accepted outcome at `now`.
    #[must_use]
    pub fn accepted(&self, now: DateTime<Utc>) -> bool {
        self.merged_unmodified
            && self.ci_green
            && !self.reverted
            && !self.policy_violation
            && self.settled(now)
    }

    /// Whether the soak window has elapsed.
    #[must_use]
    pub fn settled(&self, now: DateTime<Utc>) -> bool {
        now.signed_duration_since(self.merged_at) >= Duration::days(SOAK_DAYS)
    }
}

/// The derived track record for one (workflow × tier) cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRecord {
    /// Settled outcomes considered, after any window reset. At most
    /// [`WINDOW`].
    pub considered: u32,
    /// Accepted outcomes among them.
    pub accepted: u32,
    /// Merges still inside the soak window.
    pub soaking: u32,
    /// Reverts seen in the raw trailing window.
    pub reverts: u32,
    /// Policy violations seen in the raw trailing window.
    pub policy_violations: u32,
    /// Whether the stricter gate is currently held.
    pub demoted: bool,
    /// Named reasons for the demotion, in canonical order.
    pub demotion_reasons: Vec<String>,
    /// Whether the window justifies `auto` for this cell.
    pub justifies_auto: bool,
    /// Whether the operator could promote this cell by editing the bar
    /// file. Reported only — the engine never edits the bar file.
    pub promotion_eligible: bool,
}

impl TrackRecord {
    /// The empty record of a cell with no history: nothing justifies
    /// `auto`, nothing is demoted, nothing is promotable.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            considered: 0,
            accepted: 0,
            soaking: 0,
            reverts: 0,
            policy_violations: 0,
            demoted: false,
            demotion_reasons: Vec::new(),
            justifies_auto: false,
            promotion_eligible: false,
        }
    }

    /// Derives the track record for one cell from every merge the engine
    /// has recorded.
    ///
    /// The raw trailing window is the [`WINDOW`] most recent merges for
    /// the cell. A revert or policy violation inside it resets the window
    /// to the merges that followed it, exactly as `risk-tiers.v0`
    /// requires, and holds the stricter gate until the reset window has
    /// re-accrued a full window of settled, accepted outcomes.
    #[must_use]
    pub fn derive(
        observations: &[MergeObservation],
        workflow: WorkflowType,
        tier: RiskTier,
        now: DateTime<Utc>,
    ) -> Self {
        let mut cell: Vec<&MergeObservation> = observations
            .iter()
            .filter(|observation| observation.workflow == workflow && observation.tier == tier)
            .collect();
        // Oldest first, then keep the trailing window. Ties broken by
        // request id so the derivation is total and deterministic.
        cell.sort_by(|left, right| {
            left.merged_at
                .cmp(&right.merged_at)
                .then_with(|| left.request_id.cmp(&right.request_id))
        });
        if cell.len() > WINDOW {
            cell.drain(..cell.len() - WINDOW);
        }

        let reverts = cell.iter().filter(|o| o.reverted).count();
        let policy_violations = cell.iter().filter(|o| o.policy_violation).count();

        // The window resets at the most recent revert or violation.
        let reset_index = cell
            .iter()
            .rposition(|o| o.reverted || o.policy_violation)
            .map(|index| index + 1);
        let mut reasons = BTreeSet::new();
        if let Some(index) = reset_index {
            for observation in &cell[..index] {
                if observation.reverted {
                    reasons.insert(format!("ratchet.revert:{}", observation.request_id));
                }
                if observation.policy_violation {
                    reasons.insert(format!(
                        "ratchet.policy-violation:{}",
                        observation.request_id
                    ));
                }
            }
        }
        let window = reset_index.map_or(&cell[..], |index| &cell[index..]);

        let soaking = window.iter().filter(|o| !o.settled(now)).count();
        let settled: Vec<&&MergeObservation> = window.iter().filter(|o| o.settled(now)).collect();
        let considered = settled.len();
        let accepted = settled.iter().filter(|o| o.accepted(now)).count();

        let full_window = considered >= WINDOW;
        let rate_clear = u32::try_from(accepted)
            .unwrap_or(u32::MAX)
            .saturating_mul(100)
            >= u32::try_from(considered)
                .unwrap_or(u32::MAX)
                .saturating_mul(ACCEPTANCE_PERCENT);
        let justifies_auto = full_window && rate_clear;

        let mut demotion_reasons: Vec<String> = reasons.into_iter().collect();
        let demoted = reset_index.is_some() && !justifies_auto;
        if demoted {
            demotion_reasons.push(format!("ratchet.window-reset:{considered}/{WINDOW}"));
        }

        Self {
            considered: u32::try_from(considered).unwrap_or(u32::MAX),
            accepted: u32::try_from(accepted).unwrap_or(u32::MAX),
            soaking: u32::try_from(soaking).unwrap_or(u32::MAX),
            reverts: u32::try_from(reverts).unwrap_or(u32::MAX),
            policy_violations: u32::try_from(policy_violations).unwrap_or(u32::MAX),
            demoted,
            demotion_reasons,
            justifies_auto,
            // Promotion is a human edit of the bar file; the engine only
            // reports that the window would now support one.
            promotion_eligible: justifies_auto,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn observation(index: u32, days_ago: i64, now: DateTime<Utc>) -> MergeObservation {
        MergeObservation {
            request_id: Uuid::from_u128(u128::from(index) + 1),
            workflow: WorkflowType::ExecutionLoop,
            tier: RiskTier::T0,
            merged_at: now - Duration::days(days_ago),
            autonomy: Autonomy::Sampled,
            merged_unmodified: true,
            ci_green: true,
            reverted: false,
            policy_violation: false,
            sampled: false,
        }
    }

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).expect("fixed instant")
    }

    #[test]
    fn an_empty_history_justifies_nothing() {
        let record = TrackRecord::derive(&[], WorkflowType::ExecutionLoop, RiskTier::T0, now());
        assert_eq!(record, TrackRecord::empty());
        assert!(!record.justifies_auto);
        assert!(!record.promotion_eligible);
    }

    #[test]
    fn a_full_clean_settled_window_justifies_auto() {
        let now = now();
        let observations: Vec<MergeObservation> = (0..WINDOW)
            .map(|index| {
                observation(
                    u32::try_from(index).expect("small"),
                    100 - i64::try_from(index).expect("small"),
                    now,
                )
            })
            .collect();
        let record = TrackRecord::derive(
            &observations,
            WorkflowType::ExecutionLoop,
            RiskTier::T0,
            now,
        );
        assert_eq!(record.considered, 30);
        assert_eq!(record.accepted, 30);
        assert!(record.justifies_auto);
        assert!(record.promotion_eligible);
        assert!(!record.demoted);
    }

    #[test]
    fn soaking_merges_are_not_yet_outcomes() {
        let now = now();
        let observations: Vec<MergeObservation> = (0..WINDOW)
            .map(|index| observation(u32::try_from(index).expect("small"), 1, now))
            .collect();
        let record = TrackRecord::derive(
            &observations,
            WorkflowType::ExecutionLoop,
            RiskTier::T0,
            now,
        );
        assert_eq!(record.considered, 0);
        assert_eq!(record.soaking, 30);
        assert!(!record.justifies_auto);
    }

    #[test]
    fn a_revert_resets_the_window_and_holds_the_stricter_gate() {
        let now = now();
        let mut observations: Vec<MergeObservation> = (0..WINDOW)
            .map(|index| {
                observation(
                    u32::try_from(index).expect("small"),
                    100 - i64::try_from(index).expect("small"),
                    now,
                )
            })
            .collect();
        observations[25].reverted = true;
        let record = TrackRecord::derive(
            &observations,
            WorkflowType::ExecutionLoop,
            RiskTier::T0,
            now,
        );
        assert_eq!(record.reverts, 1);
        // Only the four merges after the revert survive the reset.
        assert_eq!(record.considered, 4);
        assert!(!record.justifies_auto);
        assert!(record.demoted);
        assert!(
            record
                .demotion_reasons
                .iter()
                .any(|reason| reason.starts_with("ratchet.revert:")),
            "{:?}",
            record.demotion_reasons
        );
        assert!(
            record
                .demotion_reasons
                .iter()
                .any(|reason| reason == "ratchet.window-reset:4/30"),
            "{:?}",
            record.demotion_reasons
        );
    }

    #[test]
    fn a_policy_violation_demotes_like_a_revert() {
        let now = now();
        let mut observations = vec![observation(0, 40, now), observation(1, 30, now)];
        observations[0].policy_violation = true;
        let record = TrackRecord::derive(
            &observations,
            WorkflowType::ExecutionLoop,
            RiskTier::T0,
            now,
        );
        assert_eq!(record.policy_violations, 1);
        assert!(record.demoted);
        assert!(
            record
                .demotion_reasons
                .iter()
                .any(|reason| reason.starts_with("ratchet.policy-violation:"))
        );
    }

    #[test]
    fn cells_do_not_borrow_each_others_record() {
        let now = now();
        let mut observations: Vec<MergeObservation> = (0..WINDOW)
            .map(|index| {
                observation(
                    u32::try_from(index).expect("small"),
                    100 - i64::try_from(index).expect("small"),
                    now,
                )
            })
            .collect();
        for observation in &mut observations {
            observation.tier = RiskTier::T0;
        }
        let other = TrackRecord::derive(
            &observations,
            WorkflowType::ExecutionLoop,
            RiskTier::T2,
            now,
        );
        assert_eq!(other, TrackRecord::empty());
    }

    #[test]
    fn a_below_threshold_acceptance_rate_does_not_justify_auto() {
        let now = now();
        let mut observations: Vec<MergeObservation> = (0..WINDOW)
            .map(|index| {
                observation(
                    u32::try_from(index).expect("small"),
                    100 - i64::try_from(index).expect("small"),
                    now,
                )
            })
            .collect();
        // Not a revert, not a violation: CI was simply not green, so the
        // outcome is not accepted but the window does not reset.
        observations[3].ci_green = false;
        observations[9].ci_green = false;
        let record = TrackRecord::derive(
            &observations,
            WorkflowType::ExecutionLoop,
            RiskTier::T0,
            now,
        );
        assert_eq!(record.considered, 30);
        assert_eq!(record.accepted, 28);
        assert!(!record.justifies_auto);
        assert!(!record.demoted, "a soft miss is not a demotion trigger");
    }
}
