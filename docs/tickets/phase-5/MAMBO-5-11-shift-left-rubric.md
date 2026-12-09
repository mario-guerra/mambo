# MAMBO-5-11 — Shift-left: the builder gets the reviewer's rubric and must self-audit

**Sprint:** 5 · **Priority:** P1 · **Effort:** S · **Status:**
MERGED (`dbc198d`) (operator release ruling 2026-12-06: "use all available
lanes to continue making progress on MAMBO" — delegated-lane work
authorized while program 10 is parked at escalation; stage-runner
changes deploy at the next planning-endpoint restart, never mid-take)

**Depends on:** nothing in-phase. Changes are instruction-level only:
no stage contract, schema, or routing change.

**Spec basis:** gap #97 in docs/enterprise-gap-ledger.md — first-pass
yield is ~8% (3 of 39 first reviews returned go; 72 fix attempts
against 41 code passes). Remedies 1 and 2: the code stage never sees
the conformance standard the review stage applies, and nothing
requires an AC-by-AC self-audit before yield.

## 1. Why

The reviewer grades against a standard (fail-closed posture, typed
states, settlement identity, retention bounds, whole-workspace DoD)
that the builder's instructions never state. Take aff7ce81 spent
$13.35 across three review/fix rounds converging on clauses the
builder was never handed. The cheapest defect is the one the builder
never writes: put the grading rubric in the builder's hands before
the first token and make the last tokens a self-audit against it.

## 2. Required change

1. **Shared rubric block.** Extract the conformance standard the
   review stage's instructions assert into one canonical rubric text
   (a const or include in the stage-runner instruction builder, not
   a new config surface). The code stage's and fix stage's
   instructions embed the same rubric verbatim under "You will be
   reviewed against:". The review stage keeps applying it unchanged —
   one source, three consumers.
2. **Mandated self-audit.** The code and fix stage instructions end
   with a required final step: before yielding, re-read every
   acceptance criterion and every rubric line, verify each against
   the actual diff (not intention), and fix what fails; the stage's
   closing output must state each AC with met/unmet and one line of
   evidence. Unmet-and-unfixable items must be stated explicitly
   rather than silently dropped.
3. **Fix-stage finding brief.** The fix stage's instructions require
   addressing each handed finding by id, and its closing output must
   map finding id → what changed → how it was verified. (Findings
   already reach the fixer; this pins the obligation to answer each
   one.)
4. **No behavioral loosening.** Instructions only: stage contracts,
   budgets, verdict semantics, harness selection, and the review
   stage's independence are untouched.

**Blast radius:** LOW — `crates/stage-runner/src/adapters.rs`
instruction builders (and any instruction-text module it uses), plus
their unit tests. Deploys at the next planning-endpoint restart.
**Rollback:** revert the commit; instructions are stateless.

## 3. Acceptance criteria

1. [ ] One canonical rubric text exists in the stage-runner crate;
   the code, fix, and review instruction builders all embed it;
   a unit test asserts the three instruction outputs contain the
   identical rubric block (guarding drift).
2. [ ] Code and fix instructions end with the mandatory AC-by-AC
   self-audit step including the met/unmet closing-output
   requirement — unit tested by substring assertions on the built
   instructions.
3. [ ] Fix instructions require the finding-id → change → 
   verification map — unit tested.
4. [ ] Review-stage instruction semantics are otherwise unchanged
   (existing instruction tests still pass unmodified except where
   they assert the rubric text itself).
5. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Machine-checkable AC assertions in ticket text (ticket-template
  work, handled with the authoring docs separately).
- Budget rebalancing between code and fix stages (measure yield
  after this lands first).
- The gap #90 complexity classifier and model routing.
- Any dashboard change.

## 5. Permitted new dependencies

None.
