# MAMBO-V2-03 — Stage runner: bar runner, verify-receipt conjunct, continuity enrichment

**Wave:** 3 (after V2-01, V2-02) · **Priority:** P1 · **Effort:** L
**Spec basis:** `docs/architecture/execution-v2-coherent-sessions.md`
§4 (evidence bar: intents/probes), §5.3 (QA verdict, `bar-met`
definition, determinism duty), §8 (continuity ledger), §9 (measure
vocabulary), §11.
**Permitted new dependencies:** none.
**Commit subject:** `MAMBO-V2-03: bar runner with verify-receipt conjunct, per-clause measures, continuity enrichment`

## Scope — deliverable paths

- `crates/stage-runner/**` (bar runner in the `test` stage; fix-round
  input packaging)
- Continuity-ledger enrichment where the ledger is produced/consumed
  (stage-runner side; if a small orchestration-side read is required,
  name it in the report — do not refactor orchestration)

**Frozen:** `contracts/schemas/*`, `contracts/tests/*`, merge engine.

## Required changes

1. **Bar runner (agentless `test` stage):** executes every QA-class
   bar clause deterministically. The QA verdict `bar-met` is the
   conjunction: all QA-class clauses pass **AND** a passing verify
   record exists whose `patch=<digest>` matches the candidate tree
   (the receipt grammar landed in V2-01 — both fields must parse;
   fail-closed on malformed).
2. **Per-clause evidence (spec §5.3):** per-clause results, retry
   consumption, and retried-pass flags recorded as attempt-scoped
   envelope measures: `bar.clause.<id>:test-attempt-<N>=pass|fail(retries=R)`.
   Determinism duty: identical inputs re-run must reproduce per-clause
   outcomes or the divergence is itself recorded (`bar.divergence`
   measure → bar defect lane). Stage records stay closed — measures go
   to `outcome.measures` only.
3. **Fix-round input packaging:** raw failing-clause output returns to
   the session's fix stage with provenance `test` (shape agreed with
   V2-02's `fix.v0.json`).
4. **Continuity-ledger enrichment (spec §8):** the ledger carries
   per-clause state, publication branch, and probe inventory digests
   (large values via CAS, measure carries the digest) so a parked
   session resumes without evidence loss.

## Acceptance criteria

1. [ ] `bar-met` true only when all QA clauses pass AND the verify
   receipt matches the candidate tree — both directions covered by
   tests (receipt mismatch ⇒ not met; clause fail ⇒ not met).
2. [ ] Per-clause measures emitted in the exact prefixed grammar;
   divergence path covered by a test.
3. [ ] Full DoD green from `crates/`.
