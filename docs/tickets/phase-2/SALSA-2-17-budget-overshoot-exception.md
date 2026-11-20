# SALSA-2-17 — Planning envelope: emit the budget-overshoot exception

**Sprint:** 2 · **Priority:** P0 · **Effort:** S · **Status:** MERGED (2026-11-20; reviewed, DoD green)

**Depends on:** nothing unmerged.

**Spec basis:** evidence-envelope schema (frozen) — `policy.exceptions[]`
with `kind: budget-overshoot`; the coded validator invariant "budget
overshoot lacks budget-overshoot exception"
(`crates/evidence/src/lib.rs`, enforced in both v0 and v1 validation);
live failure 2026-11-20, request `01a1facc-85b2-73e7-a23a-0e06fd2b8c59`.

## Problem

The planning workflow's envelope finalizer hardcodes `exceptions: None`
(`crates/orchestration/src/workflow.rs`, `PolicyRecord` assembly) while
computing `budget_utilization = model_spend / budget`, which legitimately
exceeds 1.0 whenever the final gateway call's metered cost lands past the
budget line (admission control is checked *before* a call; cost is known
only *after*). The evidence validator then rejects the envelope — so a run
that overshoots **loses its entire evidence record and fails terminally**,
observed live: ~$5 of metered spend, no envelope on the chain, workflow
error `invalid evidence envelope: budget overshoot lacks budget-overshoot
exception`. Evidence must never be unrecordable for a policy-describable
condition the schema already models.

## Normative requirements

**N1 — Emit the exception.** In the terminal-envelope assembly, when the
computed `budget_utilization > 1.0`, populate `policy.exceptions` with one
`PolicyException { kind: ExceptionKind::BudgetOvershoot, detail, at }`:
- `detail` must name the metered spend, the budget, and the utilization
  (e.g. `model spend $5.21 exceeded budget $5.00 (utilization 1.04); final
  call completed past the admission check`). Deterministic wording, values
  formatted to cents/basis points.
- `at` is the envelope assembly timestamp already in scope.
- Utilization ≤ 1.0 keeps `exceptions: None` — byte-identical envelopes
  for the non-overshoot path (no churn to existing chain content).

**N2 — The schema ceiling stays fail-closed.** `budget_utilization > 2.0`
is outside the frozen schema's bounds and must remain a hard failure — do
NOT clamp, cap, or round utilization. The exception path legalizes only
the designed overshoot window (one trailing call past the line,
1.0 < u ≤ 2.0). A spend that doubles the budget indicates admission
control is broken and *should* refuse to land quietly.

**N3 — Outcome is not masked.** The exception legalizes the envelope; it
does not change outcome semantics. Whatever outcome the loop reached
(`ratified`, `escalated`, `abandoned`) is recorded unchanged alongside the
exception.

**N4 — Tests.**
- Unit: a terminal envelope with utilization in (1.0, 2.0] carries exactly
  one budget-overshoot exception with the N1 detail format, and passes
  `validate_terminal_envelope`.
- Unit: utilization ≤ 1.0 ⇒ `exceptions: None` (assembly unchanged).
- Unit: utilization > 2.0 still fails validation (N2 guard not weakened).
- Existing validator tests in `crates/evidence` are untouched (the
  validator is correct; only the writer changes).

## Acceptance criteria

1. A planning run whose spend exceeds budget (simulated via a fake
   gateway's accounting in tests) produces a terminal envelope that
   validates and records the overshoot exception per N1.
2. Non-overshoot envelopes are byte-identical to pre-change output
   (unit-tested on a fixture).
3. Utilization > 2.0 still fails closed (unit-tested).
4. Standard DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`; plus `npm test` in `contracts/tests`.

## Out of scope (forbidden)

- Any change to `crates/evidence` validation, `contracts/schemas/*`, or
  `contracts/tests/*` (locked).
- Changing admission control, budget plumbing, gateway metering, or the
  2.0 schema ceiling.
- Retroactive repair of the lost run's evidence (the spend is visible in
  gateway attribution rows; the envelope is gone — accepted, documented
  here).
- Touching `crates/salsa-cli`, `crates/approvals`, or any file outside
  `crates/orchestration` and its tests.

## Permitted new dependencies

None.

## Validation

Standard DoD (AC 4). No live run required; the live proof arrives free
with the next planning run that overshoots.

## Verified premises (re-verify before relying; do not trust line numbers)

- `crates/orchestration/src/workflow.rs`: terminal assembly sets
  `PolicyRecord { …, exceptions: None }` and computes
  `budget_utilization` as `model_spend_usd / budget` (0.0 when budget is
  0.0), then calls `validate_terminal_envelope`.
- `crates/contracts/src/lib.rs`: `PolicyException { kind: ExceptionKind,
  detail: String, at: DateTime<Utc> }`; `ExceptionKind::BudgetOvershoot`
  serializes as `budget-overshoot`.
- `crates/evidence/src/lib.rs`: both v0 and v1 validation reject
  `budget_utilization` outside `0.0..=2.0` as schema-bounds violations,
  and reject `> 1.0` without a budget-overshoot exception.
- Live failure artifacts: `.tmp/plan-salsa-2-10/attempt-01a1facc-…/
  workflow-result.json` (`{"code":500,"message":"invalid evidence
  envelope: budget overshoot lacks budget-overshoot exception"…}`).
