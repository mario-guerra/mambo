//! The permanent human-sampling floor.
//!
//! ADR-0011 decision 7 and `risk-tiers.v0`: a fixed minimum share of
//! autonomous merges is reviewed by a human after the fact, forever. The
//! floor does not decay with a good track record — it is the only thing
//! that can detect a systematically wrong engine, and an engine that
//! stops being checked stops being trustworthy.
//!
//! Selection is mechanical, not random. The engine samples whenever the
//! sampled share of a (workflow × tier) cell would otherwise fall below
//! the floor, which guarantees the floor holds at *every* prefix of the
//! population rather than only in expectation. There is no RNG here: the
//! same chain always produces the same selection.

use serde::{Deserialize, Serialize};

/// The permanent minimum share (percent) of autonomous merges that enter
/// the human-review queue.
pub const SAMPLING_FLOOR_PERCENT: u32 = 10;

/// Where a cell stands against the floor, read from the chain.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SamplingPosition {
    /// Autonomous merges already recorded for the cell.
    pub prior_total: u32,
    /// How many of those entered the review queue.
    pub prior_sampled: u32,
}

impl SamplingPosition {
    /// Whether the merge now being decided must be sampled.
    ///
    /// Samples exactly when not sampling would push the cell's sampled
    /// share below [`SAMPLING_FLOOR_PERCENT`]. The first merge of any
    /// cell is therefore always sampled: the engine's very first
    /// autonomous act is checked by a human.
    #[must_use]
    pub fn must_sample(self) -> bool {
        let total_after = u64::from(self.prior_total).saturating_add(1);
        u64::from(self.prior_sampled).saturating_mul(100)
            < total_after.saturating_mul(u64::from(SAMPLING_FLOOR_PERCENT))
    }

    /// The position after recording this decision.
    #[must_use]
    pub fn advanced(self, sampled: bool) -> Self {
        Self {
            prior_total: self.prior_total.saturating_add(1),
            prior_sampled: self.prior_sampled.saturating_add(u32::from(sampled)),
        }
    }

    /// The cell's sampled share so far, in percent, rounded down.
    #[must_use]
    pub fn share_percent(self) -> u32 {
        if self.prior_total == 0 {
            return 0;
        }
        self.prior_sampled.saturating_mul(100) / self.prior_total
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_merge_of_a_cell_is_always_sampled() {
        assert!(SamplingPosition::default().must_sample());
    }

    #[test]
    fn the_floor_holds_at_every_prefix() {
        let mut position = SamplingPosition::default();
        for population in 1..=500_u32 {
            let sampled = position.must_sample();
            position = position.advanced(sampled);
            assert_eq!(position.prior_total, population);
            assert!(
                position.prior_sampled * 100 >= population * SAMPLING_FLOOR_PERCENT,
                "floor breached at n={population}: {} sampled",
                position.prior_sampled
            );
        }
    }

    #[test]
    fn the_floor_is_not_wildly_exceeded() {
        let mut position = SamplingPosition::default();
        for _ in 0..500 {
            let sampled = position.must_sample();
            position = position.advanced(sampled);
        }
        // 10% floor, not a 50% tax: the first sample of the cell is the
        // only over-sample the mechanical rule ever takes.
        assert_eq!(position.prior_sampled, 50);
        assert_eq!(position.share_percent(), 10);
    }

    #[test]
    fn selection_is_deterministic() {
        let replay = |n: u32| {
            let mut position = SamplingPosition::default();
            let mut picks = Vec::new();
            for index in 0..n {
                let sampled = position.must_sample();
                if sampled {
                    picks.push(index);
                }
                position = position.advanced(sampled);
            }
            picks
        };
        assert_eq!(replay(40), replay(40));
        assert_eq!(replay(40), vec![0, 10, 20, 30]);
    }

    #[test]
    fn an_over_sampled_cell_stops_over_sampling() {
        let position = SamplingPosition {
            prior_total: 10,
            prior_sampled: 10,
        };
        assert!(!position.must_sample());
    }
}
