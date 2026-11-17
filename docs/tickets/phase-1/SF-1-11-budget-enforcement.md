# SF-1-11: Budget enforcement — admission, per-call checks, clamp truncation

**Sprint:** 3 · **Priority:** P0 · **Effort:** M · **Status:** DEFERRED UNTIL SF-1-10

## 1. Overview

ADR-0006's enforcement mechanisms on the gateway path: expected-case
admission, exact-input/clamped-output per-call checks, the
`budget_clamp_truncation` event, and the typed pre-invocation refusal that
the evidence schema now represents. Implement the ADR's arithmetic exactly —
every rule here was adversarially reviewed; deviation is a defect even if it
looks smarter.

## 2. Technical

Spec: ADR-0006 mechanisms 1–3 and 2b (normative; copy each rule into a
comment above its implementation); evidence schema `pre_invocation_failure`
+ `budget_utilization` fields.

- **Admission (mechanism 1):** a stage is admitted only if
  `budgets.cost_usd ≥ expected_case_usd` (expected case from the routing
  table per stage class). Refusal at admission is a typed error the
  caller records as `pre_invocation_failure: budget-admission-refused`
  with a failing verdict (SF-1-14 writes the record; this ticket returns
  the typed refusal).
- **Per-call check (mechanism 2):** before each call, compute input cost
  at the full uncached rate (upper bound — cached discounts only lower
  true spend); refuse if input cost alone exceeds `remaining_usd`;
  otherwise clamp `max_tokens` to
  `affordable_output_tokens = (remaining_usd − input_cost) / output_rate`;
  refuse if `affordable_output_tokens < min_useful_output_tokens` (from
  the routing table). Both refusals occur **before any spend on that
  call**; mid-stage refusals (spend already recorded) surface as
  checkpoint + escalate, never a mid-call kill.
- **Clamp truncation:** if a clamped call returns
  `finish_reason: length`, emit `budget_clamp_truncation` as a typed
  event (span event + typed error to the stage runner). The runner routes
  it to checkpoint + escalate, never into the format-repair loop — export
  the distinction in the type system (separate variants).
- **Supervision caps (mechanism 3):** enforce `max_agent_turns` and
  `budgets.wall_time_seconds` at the gateway-session level for direct
  calls (turn counter + deadline); exceeding either is a typed budget
  stop.
- Running spend per stage tracked from attribution rows (same
  transaction scope), exposed as `remaining_usd` to the per-call check —
  the meter and the enforcement read the same number.
- `budget_utilization = spend / budgets.cost_usd` computed at stage end
  and returned to the caller for the envelope; ≤ 1.0 by construction on
  this metered path (test asserts the invariant across randomized
  workloads).

## 3. Validation

- Table-driven unit tests: admission/refusal boundaries (exact equality
  admits), clamp arithmetic, `min_useful_output_tokens` refusal, the
  mechanism-2b coherence property (an admitted stage can only be refused
  at first call if context assembly outgrew the estimate — construct that
  case and assert the refusal class), truncation event emission, turn/
  wall caps. Property test: simulated stages never exceed
  `budget_utilization > 1.0` on the metered path.

## 4. Acceptance criteria

- [ ] All boundary tests green; arithmetic matches ADR-0006 verbatim
      (comments cite the rules).
- [ ] Refusals typed and distinguishable: admission vs first-call vs
      mid-stage vs truncation vs turn/wall cap.
- [ ] No code path spends after a refusal decision on the same call.
- [ ] Utilization invariant property test committed.

## 5. Dependencies

- Blocked by: SF-1-10. Blocks: SF-1-14.

## 6. Cross-boundary impact

Typed refusals map 1:1 to evidence fields (`pre_invocation_failure`
classes, `budget_clamp_truncation`, exceptions) — mapping lives in
`contracts` types; SF-1-14 consumes it without re-interpretation.

## 7. Permitted new dependencies

`proptest` (dev). Nothing else.

## 8. Out of scope

Agent-reconciled accounting and its overshoot-exception path (no
gateway-bypassing agents in P1); recovery-reserve tuning (use the ADR's
stated reserve as configured constants); budget *setting* (budgets arrive
in the request envelope; policy owns them).
