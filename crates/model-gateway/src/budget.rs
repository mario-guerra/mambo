use std::time::{Duration, Instant};

use crate::Route;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StageBudget {
    pub cost_usd: f64,
    pub wall_time_seconds: u64,
    pub max_agent_turns: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BudgetStop {
    AdmissionRefused,
    FirstCallInputCostExceedsRemaining,
    FirstCallBelowMinimumUsefulOutput,
    MidStageInputCostExceedsRemaining,
    MidStageBelowMinimumUsefulOutput,
    ClampTruncation,
    TurnCapExceeded,
    WallTimeCapExceeded,
    /// SALSA-3-04: the factory-wide daily spend ceiling for the current UTC
    /// day is exhausted. Distinct from `AdmissionRefused` (per-request
    /// budget): this refusal is global to the factory and resets only at
    /// UTC day rollover.
    DailyCeilingReached,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BudgetDecision {
    pub max_output_tokens: u64,
    pub remaining_usd: f64,
}

#[derive(Debug, Clone)]
pub struct BudgetSession {
    budget: StageBudget,
    spent_so_far_usd: f64,
    turns: u64,
    deadline: Instant,
    /// Standing daily-ledger reservation (expected-case cost x safety
    /// factor) still held by this session; drained as attributed spend
    /// reconciles against it (SALSA-3-04).
    ledger_reserve_usd: f64,
}

impl BudgetSession {
    // ADR-0006 mechanism 1: stage launch checks expected_case_usd × safety_factor
    // ≤ remaining request budget, and admission also checks budgets.cost_usd ≥
    // expected_case_usd for the resolved route.
    pub fn admit(
        route: &Route,
        safety_factor: f64,
        budget: StageBudget,
        remaining_request_usd: f64,
        now: Instant,
    ) -> Result<Self, BudgetStop> {
        if !valid_budget(budget)
            || !safety_factor.is_finite()
            || safety_factor <= 0.0
            || !remaining_request_usd.is_finite()
            || remaining_request_usd < 0.0
            || budget.cost_usd < route.expected_case_usd
            || route.expected_case_usd * safety_factor > remaining_request_usd
        {
            return Err(BudgetStop::AdmissionRefused);
        }
        Ok(Self {
            budget,
            spent_so_far_usd: 0.0,
            turns: 0,
            deadline: now + Duration::from_secs(budget.wall_time_seconds),
            ledger_reserve_usd: route.expected_case_usd * safety_factor,
        })
    }

    // ADR-0006 mechanism 2: remaining_usd = budgets.cost_usd − spent_so_far_usd;
    // affordable_output_tokens = (remaining_usd − actual_input_tokens × input_usd_per_mtok ÷
    // 1e6) × 1e6 ÷ output_usd_per_mtok; clamps max_tokens to min(max_output_tokens,
    // affordable_output_tokens). The gateway refuses only when input cost alone exceeds
    // remaining_usd, or affordable_output_tokens < min_useful_output_tokens; both refusals
    // happen before any spend on that call.
    // ADR-0006 mechanism 3: max_agent_turns and budgets.wall_time_seconds are enforced by the
    // supervisor (turn counting + timeout/kill).
    pub fn check_call(
        &mut self,
        route: &Route,
        actual_input_tokens: u64,
        requested_max_output_tokens: u64,
        now: Instant,
    ) -> Result<BudgetDecision, BudgetStop> {
        if now >= self.deadline {
            return Err(BudgetStop::WallTimeCapExceeded);
        }
        if self.turns >= self.budget.max_agent_turns {
            return Err(BudgetStop::TurnCapExceeded);
        }

        let remaining_usd = self.remaining_usd();
        let input_cost = actual_input_tokens as f64 * route.price.input_usd_per_token;
        let first_call = self.turns == 0;
        if input_cost > remaining_usd {
            return Err(input_refusal(first_call));
        }
        let affordable_output_tokens =
            ((remaining_usd - input_cost) / route.price.output_usd_per_token).floor() as u64;
        if affordable_output_tokens < route.min_useful_output_tokens {
            return Err(minimum_output_refusal(first_call));
        }
        self.turns += 1;
        Ok(BudgetDecision {
            max_output_tokens: requested_max_output_tokens.min(affordable_output_tokens),
            remaining_usd,
        })
    }

    pub(crate) fn record_attributed_spend(&mut self, cost_usd: f64) {
        self.spent_so_far_usd += cost_usd;
    }

    /// Portion of the standing daily-ledger reservation released by an
    /// attributed cost: the ledger swaps reservation for attributed spend
    /// without double counting, and never releases more than it holds.
    pub(crate) fn take_ledger_release(&mut self, cost_usd: f64) -> f64 {
        let release = cost_usd.max(0.0).min(self.ledger_reserve_usd);
        self.ledger_reserve_usd -= release;
        release
    }

    pub(crate) fn take_remaining_ledger_reserve(&mut self) -> f64 {
        let reserve = self.ledger_reserve_usd;
        self.ledger_reserve_usd = 0.0;
        reserve
    }

    pub fn remaining_usd(&self) -> f64 {
        (self.budget.cost_usd - self.spent_so_far_usd).max(0.0)
    }

    pub fn utilization(&self) -> f64 {
        self.spent_so_far_usd / self.budget.cost_usd
    }
}

fn valid_budget(budget: StageBudget) -> bool {
    budget.cost_usd.is_finite()
        && budget.cost_usd > 0.0
        && budget.wall_time_seconds > 0
        && budget.max_agent_turns > 0
}

fn input_refusal(first_call: bool) -> BudgetStop {
    if first_call {
        BudgetStop::FirstCallInputCostExceedsRemaining
    } else {
        BudgetStop::MidStageInputCostExceedsRemaining
    }
}

fn minimum_output_refusal(first_call: bool) -> BudgetStop {
    if first_call {
        BudgetStop::FirstCallBelowMinimumUsefulOutput
    } else {
        BudgetStop::MidStageBelowMinimumUsefulOutput
    }
}

#[cfg(test)]
mod tests {
    use std::{str::FromStr, time::Duration};

    use proptest::prelude::*;

    use super::*;
    use crate::RoutingTable;

    fn route() -> crate::Route {
        RoutingTable::from_str(include_str!("../../../config/routing.v2.toml"))
            .expect("routing table")
            .route("critique")
            .expect("critique route")
            .clone()
    }

    fn budget(cost_usd: f64) -> StageBudget {
        StageBudget {
            cost_usd,
            wall_time_seconds: 60,
            max_agent_turns: 2,
        }
    }

    #[test]
    fn admission_and_per_call_boundaries_follow_the_routing_table() {
        let route = route();
        let now = Instant::now();
        let session = BudgetSession::admit(
            &route,
            2.0,
            budget(route.expected_case_usd),
            route.expected_case_usd * 2.0,
            now,
        );
        assert!(session.is_ok(), "cost equal to expected case admits");
        assert!(matches!(
            BudgetSession::admit(
                &route,
                2.0,
                budget(route.expected_case_usd - f64::EPSILON),
                route.expected_case_usd * 2.0,
                now,
            ),
            Err(BudgetStop::AdmissionRefused)
        ));
    }

    #[test]
    fn clamps_and_refuses_using_only_configured_rates() {
        let route = route();
        let now = Instant::now();
        let input_tokens = 100;
        // Half an output token of headroom keeps the affordable-output
        // floor at exactly min_useful_output_tokens for ANY configured
        // rates: without it, the subtraction round trip through
        // record_attributed_spend can land a hair below the boundary and
        // floor to min_useful − 1 (observed with the 2026-12-10 price
        // cards).
        let remaining = input_tokens as f64 * route.price.input_usd_per_token
            + (route.min_useful_output_tokens as f64 + 0.5) * route.price.output_usd_per_token;
        let mut session = BudgetSession::admit(
            &route,
            2.0,
            budget(route.expected_case_usd),
            route.expected_case_usd * 2.0,
            now,
        )
        .expect("admitted session");
        session.record_attributed_spend(route.expected_case_usd - remaining);
        let decision = session
            .check_call(&route, input_tokens, 1_000, now)
            .expect("clamped call is affordable");
        assert_eq!(decision.max_output_tokens, route.min_useful_output_tokens);
        assert!((decision.remaining_usd - remaining).abs() < f64::EPSILON * 8.0);
        let insufficient_input_tokens = ((route.expected_case_usd
            - route.price.output_usd_per_token * (route.min_useful_output_tokens - 1) as f64)
            / route.price.input_usd_per_token)
            .floor() as u64;
        let mut too_small = BudgetSession::admit(
            &route,
            2.0,
            budget(route.expected_case_usd),
            route.expected_case_usd * 2.0,
            now,
        )
        .expect("admitted session");
        assert_eq!(
            too_small.check_call(&route, insufficient_input_tokens, 1_000, now),
            Err(BudgetStop::FirstCallBelowMinimumUsefulOutput)
        );
    }

    #[test]
    fn first_call_refusal_after_admission_is_a_context_coherence_fault() {
        let route = route();
        let now = Instant::now();
        let mut session = BudgetSession::admit(
            &route,
            2.0,
            budget(route.expected_case_usd),
            route.expected_case_usd * 2.0,
            now,
        )
        .expect("admission uses expected case, not assembled context");
        let oversized_context =
            (route.expected_case_usd / route.price.input_usd_per_token).floor() as u64 + 1;
        assert_eq!(
            session.check_call(
                &route,
                oversized_context,
                route.min_useful_output_tokens,
                now
            ),
            Err(BudgetStop::FirstCallInputCostExceedsRemaining)
        );
    }

    #[test]
    fn supervision_caps_are_typed() {
        let route = route();
        let now = Instant::now();
        let mut session =
            BudgetSession::admit(&route, 2.0, budget(1.0), 2.0, now).expect("admitted session");
        session
            .check_call(&route, 0, route.min_useful_output_tokens, now)
            .expect("first turn");
        session
            .check_call(&route, 0, route.min_useful_output_tokens, now)
            .expect("second turn");
        assert_eq!(
            session.check_call(&route, 0, route.min_useful_output_tokens, now),
            Err(BudgetStop::TurnCapExceeded)
        );
        let mut mid_stage =
            BudgetSession::admit(&route, 2.0, budget(route.expected_case_usd), 1.0, now)
                .expect("admitted session");
        mid_stage
            .check_call(&route, 0, route.min_useful_output_tokens, now)
            .expect("first call");
        mid_stage.record_attributed_spend(route.expected_case_usd);
        assert_eq!(
            mid_stage.check_call(&route, 1, route.min_useful_output_tokens, now),
            Err(BudgetStop::MidStageInputCostExceedsRemaining)
        );
        let mut expired =
            BudgetSession::admit(&route, 2.0, budget(1.0), 2.0, now).expect("admitted session");
        assert_eq!(
            expired.check_call(
                &route,
                0,
                route.min_useful_output_tokens,
                now + Duration::from_secs(60),
            ),
            Err(BudgetStop::WallTimeCapExceeded)
        );
    }

    #[test]
    fn taking_remaining_ledger_reserve_consumes_it_once() {
        let route = route();
        let expected = route.expected_case_usd * 2.0;
        let mut session = BudgetSession::admit(
            &route,
            2.0,
            budget(route.expected_case_usd),
            expected,
            Instant::now(),
        )
        .expect("admitted session");

        assert_eq!(session.take_remaining_ledger_reserve(), expected);
        assert_eq!(session.take_remaining_ledger_reserve(), 0.0);
    }

    #[test]
    fn taking_remaining_ledger_reserve_after_attribution_returns_only_remainder() {
        let route = route();
        let initial = route.expected_case_usd * 2.0;
        let mut session = BudgetSession::admit(
            &route,
            2.0,
            budget(route.expected_case_usd),
            initial,
            Instant::now(),
        )
        .expect("admitted session");
        let release = initial / 2.0;
        assert_eq!(session.take_ledger_release(release), release);
        assert_eq!(session.take_remaining_ledger_reserve(), initial - release);
        assert_eq!(session.take_remaining_ledger_reserve(), 0.0);
    }

    proptest! {
        #[test]
        fn metered_utilization_never_exceeds_one(
            input_tokens in 0_u64..10_000,
            requested_tokens in 1_u64..10_000,
        ) {
            let route = route();
            let now = Instant::now();
            let required = input_tokens as f64 * route.price.input_usd_per_token
                + route.min_useful_output_tokens as f64 * route.price.output_usd_per_token;
            let budget_usd = required.max(route.expected_case_usd);
            let mut session = BudgetSession::admit(&route, 2.0, budget(budget_usd), budget_usd * 2.0, now)
                .expect("admitted session");
            if let Ok(decision) = session.check_call(&route, input_tokens, requested_tokens, now) {
                let capped_cost = input_tokens as f64 * route.price.input_usd_per_token
                    + decision.max_output_tokens as f64 * route.price.output_usd_per_token;
                session.record_attributed_spend(capped_cost);
                prop_assert!(session.utilization() <= 1.0);
            }
        }
    }
}
