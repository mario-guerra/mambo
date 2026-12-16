# MAMBO-V2-07 — Dashboard: per-session view

**Wave:** 1 · **Priority:** P2 · **Effort:** M
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§11 (runs/dashboard item); operator complaint on record: pipeline
state was not legible from the dashboard during v1 runs.
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-07: dashboard per-session view`

## Scope — deliverable paths

- `crates/dashboard/src/**` (+ tests). Read-only over the evidence
  store — no writes, no orchestration changes.

## Required changes

1. **Per-session view:** for each feature session show — current
   stage/phase and attempt counters (verify holds, review holds, QA
   rounds), fix provenance of the active fix round if any, budget
   consumed vs. sub-envelope (and any recorded grants), per-clause bar
   status from `bar.clause.*` measures, and park/escalation state with
   reason.
2. **Legibility rule:** an operator must be able to answer "what is
   this session doing right now, why, and what does it cost so far"
   from this view alone. Derive everything from evidence records and
   envelope measures already recorded (v2 measure grammar from spec
   §9); where a v2 measure is not yet emitted by other wave-1 work,
   parse defensively and render "not yet recorded" rather than
   guessing.

## Acceptance criteria

1. [ ] View renders for a session with: active stage, counters,
   budget, clause table, park state — covered by a rendering test
   over a synthetic evidence fixture.
2. [ ] Unknown/missing measures render explicitly, never as silent
   zeros — tested.
3. [ ] Full DoD green from `crates/`.
