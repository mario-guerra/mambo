# MAMBO-V2-08 — Wire machine state into the bar runner and measures into the envelope

**Wave:** 3 (after V2-01, V2-03) · **Priority:** P0 (v2 is not
end-to-end without it) · **Effort:** M
**Origin:** named follow-ups from the MAMBO-V2-03 deliverable report —
the bar runner exists but orchestration feeds it defaults, and runner
measures do not yet reach the envelope.
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§5.3 (bar-met conjunct inputs), §9 (one flat measure channel at
`outcome.measures`).
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-08: wire machine state to bar runner and runner measures to the envelope`

## Scope — deliverable paths

- `crates/orchestration/src/execution/wiring.rs` (and the minimal
  surrounding orchestration code needed to thread the values — name
  every file touched in the report)
- Tests in the crates touched

**Frozen:** `contracts/schemas/*`, `contracts/tests/*`. Stage records
stay closed; the envelope's `outcome.measures` is the only measure
destination.

## Required changes

1. **Populate the bar-runner inputs.** `wiring.rs` currently passes
   `bar: Default::default()`. Thread the real values from machine
   state: `verify_checks` (the session's verify receipts, so the
   `patch=<digest>` conjunct can match the candidate tree),
   `test_attempt` (current QA round), `prior_clause_outcomes` (for the
   divergence duty), and `publication_branch` (for the continuity
   ledger). Behavior stays fail-closed when a value is genuinely
   absent.
2. **Land runner measures in the envelope.** `ExecutionReport.measures`
   (flat prefixed strings from the stage runner) must be appended to
   the terminal envelope's `outcome.measures` alongside the measures
   the machine already records — no dedup beyond exact-duplicate
   removal, no reinterpretation, no parsing.
3. **Do not** change bar-runner logic (V2-03), machine transitions
   (V2-01), or any contract.

## Acceptance criteria

1. [ ] An integration-style test drives a test-stage round and asserts
   the envelope's `outcome.measures` contains the runner's
   `bar.clause.*` and `continuity.ledger:*` measures and that the
   bar-met conjunct saw the real verify receipt (not the default).
2. [ ] Absent machine values keep the fail-closed refusal (tested).
3. [ ] Full DoD green from `crates/`.
