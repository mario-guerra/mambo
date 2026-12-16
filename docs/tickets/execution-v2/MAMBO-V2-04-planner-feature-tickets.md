# MAMBO-V2-04 — Planner: feature tickets replace sub-ticket decomposition

**Wave:** 1 · **Priority:** P1 · **Effort:** M
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§3 (feature session), §4 (bar intents), §11 (planner item); ADR-0015
(amends ADR-0012: feature tickets are the dispatch unit).
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-04: planner emits feature tickets (deliverable paths, seams, bar intents)`

## Scope — deliverable paths

- `contracts/stages/tickets.v0.json` (planner prompt/contract — this
  file is unlocked)
- `crates/orchestration/src/decomposition.rs` and/or
  `crates/orchestration/src/execution/tickets.rs` — wherever the
  ticket shape is parsed/validated (locate first; name what you
  touched in the report)
- Associated tests in the crates you touch

**Frozen:** `contracts/schemas/*`, `contracts/tests/*`,
`.agent/workflows/*`. If the prompt text you need to change lives in a
locked path, STOP and escalate in your run report.

## Required changes

1. **Feature tickets as the dispatch unit:** the planner emits one
   ticket per feature (not per sub-ticket). Each feature ticket pins:
   **deliverable paths**, **seam declarations** (what the feature
   provides and consumes across module boundaries), and **bar
   intents** (the operator-ratified evidence-bar intents the QA probes
   will realize — intents, not probe scripts; probe authorship belongs
   to the session per spec §4).
2. **Parser/validator:** the orchestration-side ticket reader accepts
   and validates the feature-ticket shape (deliverable paths non-empty,
   seams well-formed provides/consumes, at least one bar intent) and
   refuses malformed tickets fail-closed with a reason.
3. **Do not** implement dispatch-side seam checking (V2-05) or the bar
   runner (V2-03).

## Acceptance criteria

1. [ ] Contract/prompt describes the feature-ticket shape exactly as
   above; no sub-ticket decomposition instruction survives in it.
2. [ ] Validator: accepts a well-formed feature ticket; refuses each
   missing-element case fail-closed — covered by tests.
3. [ ] Full DoD green from `crates/`.
