# MAMBO-6-03 — Budget-class re-arm: raise the budget, keep the plan

**Sprint:** 6 · **Priority:** P0 · **Effort:** M · **Status:** MERGED (`745a1bb`)

**Depends on:** MAMBO-5-06 (re-arm lanes) and MAMBO-5-09 (shared verb
library) — both landed. Touches `crates/salsa-cli/**` (re-arm
eligibility and disposition paths; note the CLI is now a library,
`lib.rs`, with `main.rs` a shim), `crates/orchestration/**`, and the
MCP `retry_execution` verb which calls the same `rearm::decide`.

**Spec basis:** gap #93 in `docs/enterprise-gap-ledger.md` — "No
budget-death re-arm: converged plans re-bill planning and builds," and
its queued remedy, plus the operator position: "starting from planning
on each resubmit is inefficient and unacceptable as steady state."

## 1. Why

`mambo execute --retry` re-arms a converged plan after a dead take,
but eligibility admits only exclusively-Tooling-class defects (gap
#62's environment-fault rule). Every budget death
(`error_max_turns` historically, `MidStageInputCostExceedsRemaining`
today) therefore parks a converged plan and forces a full resubmit:
~$1/4min of redundant planning plus an $8-10 rebuild of a tree that
had already built and reviewed. Four such cycles occurred in one day.
The durable-workflow layer resumes fine; the gap is purely the
disposition-time eligibility rule.

## 2. Required change

1. **Extend re-arm eligibility.** An accountable REJECT whose defects
   are exclusively budget-class qualifies for `--retry` — but ONLY
   after the operator has raised the exhausted stage budget, so the
   retry does not march into the same wall. Mixed-class defect sets
   (budget + anything accountable that is not budget) remain
   ineligible with today's refusal message.
2. **Budget-raise precondition, evidence-recorded.** The re-arm path
   verifies the current stage contract's budget for the exhausted
   stage exceeds the figure the dead take exhausted (the envelope
   facts carry the spend; the contract carries the ceiling). The
   comparison result — old ceiling, spend at death, new ceiling — is
   recorded in the evidence alongside the existing
   `execution.retry_of` linkage using existing free-form/measure
   fields; no schema change. A retry attempted without a raise is
   refused with a message naming the stage, the exhausted figure, and
   the file to edit (`contracts/stages/<stage>.v0.json`).
3. **Classifier honesty.** Budget-class detection derives from the
   recorded defect/termination reason (`error_max_turns`,
   `MidStageInputCostExceedsRemaining`, wall-clock stop), not string
   matching on prose. If the current defect taxonomy cannot express
   this distinction cleanly, extend the classifier in
   `rearm`-adjacent code — not the frozen schemas.
4. **Parity.** The MCP `retry_execution` verb inherits the new
   eligibility through the shared `rearm::decide` — its existing
   budget fixture flips from "refused" to "dispatches once the raise
   precondition holds," and a no-raise fixture still refuses. CLI and
   MCP must give byte-identical reasons.
5. **Fresh approval, fresh take.** Mechanics after eligibility are
   exactly today's re-arm: mint the fresh approval, dispatch a new
   take from the same converged plan under the deterministic re-arm
   key. Checkpoint-resume (gap #91) is a separate ticket; this one
   re-bills the rebuild knowingly — it still saves the planning spend
   and the operator's resubmission loop.

## 3. Acceptance criteria

1. [ ] A take dead exclusively on a budget stop, with the stage budget
   raised in the contract, re-arms via `--retry`: fresh approval,
   new take dispatched, `execution.retry_of` recorded, and the
   raise facts (old ceiling / spend at death / new ceiling) in
   evidence — integration-asserted.
2. [ ] The same take WITHOUT a raise is refused, naming the stage, the
   exhausted figure, and the contract file — asserted.
3. [ ] A mixed-class defect set (budget + accountable non-budget) is
   refused with the existing message — asserted.
4. [ ] Exclusively-Tooling re-arm behavior is byte-identical to before
   this ticket — existing tests unmodified and green.
5. [ ] MCP `retry_execution` parity: budget-with-raise dispatches,
   budget-without-raise refuses, reasons byte-identical to the CLI —
   asserted in the MCP Postgres suite.
6. [ ] No change under any `.lockedfiles` glob; no evidence-schema
   change.
7. [ ] Full DoD green from `crates/`, plus
   `cargo test -p salsa-cli -- --ignored` and
   `cargo test -p mcp-operator -- --ignored` against compose Postgres.

## 4. Out of scope

- Checkpoint-on-budget-stop and resume-over-checkpoint (gap #91, its
  own ticket).
- Automatic budget raising; the operator edits the contract.
- Any change to budget enforcement itself (gap #89's ruling stands:
  cost and wall-clock enforce, turns are telemetry).

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: the full DoD plus the two `--ignored` suites named
above.

## 7. Escalation path

Any apparent need to touch a `.lockedfiles` glob (including
`contracts/schemas/*`) or the defect taxonomy schema: STOP and record
the conflict in the lane report instead of working around it.
