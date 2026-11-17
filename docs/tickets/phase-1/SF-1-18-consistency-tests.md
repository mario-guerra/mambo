# SF-1-18: Contract↔evidence and evidence↔span↔attribution consistency tests  ⛔ gates P1 exit

**Sprint:** 4 · **Priority:** P0 · **Effort:** M · **Status:** DEFERRED UNTIL SF-1-05, SF-1-14, SF-1-17

## 1. Overview

The two cross-document checks JSON Schema cannot express, named in
ADR-0007's verification bill as P1-exit gates: (1) every evidence stage
record matches its originating stage contract; (2) evidence, spans, and
attribution rows tell one consistent story. These are the enforcement, not
the honor system.

## 2. Technical

Spec: ADR-0007 verification-tooling list (both tests named); evidence
schema `verdict_kind` description (explicitly defers this check to the
stage-runner conformance test).

- **Contract↔evidence test:** for a completed request, join each evidence
  stage record to its stage contract (SF-1-16 files) on `stage_id`;
  assert `kind` and `verdict_kind` match the contract; assert verdict
  values legal for the kind; assert `format_repairs ≤
  retry.max_format_repairs`; assert deterministic stages recorded no
  invocations and probabilistic stages satisfy the
  invocation/`pre_invocation_failure` interlock (redundant with the
  schema — kept because this test reads the *store*, catching anything
  that bypassed validation).
- **Evidence↔span↔attribution test:** for the same request — every stage
  record has a span with matching `stage_id`/`request_id` (completes the
  SF-1-08 harness); every `model_invocations[]` entry has exactly one
  attribution row with equal token counts, cost, model, and accounting
  class; every attribution row maps back to an invocation entry (no
  orphans in either direction); economics `model_cost_usd` equals the
  sum of the stage records' metered costs.
- Both run as integration tests against a real workflow run (the SF-1-17
  fixtures run suffices) **and** are exposed as `solo check consistency
  <request_id>` so SF-1-19's dogfood run can assert them against the
  live store.
- Failures name the exact stage/invocation and field — these reports are
  operator-facing.

## 3. Validation

- Green on the SF-1-17 fixture runs; red-test proof: corrupt each joined
  dimension in a copied fixture (wrong verdict_kind, missing span,
  orphaned attribution row, cost mismatch) and assert each is caught
  with the right message.

## 4. Acceptance criteria

- [ ] Both named tests implemented, bidirectional (no orphans either way).
- [ ] Each failure mode demonstrated caught (committed red-test fixtures).
- [ ] `solo check consistency` works against the live store.
- [ ] Test headers cite ADR-0007's verification bill.

## 5. Dependencies

- Blocked by: SF-1-05, SF-1-14, SF-1-17 (+ SF-1-08 harness). Blocks:
  SF-1-19.

## 6. Cross-boundary impact

Consumes the shapes of every producer (runner, gateway, workflow). A
producer change that breaks a join is caught here — that is the design.

## 7. Permitted new dependencies

None beyond workspace deps.

## 8. Out of scope

Evaluator-independence test (gates first ratchet promotion, not P1 —
building it now would be verification ahead of its gate); renderer
fixtures (first rendered comment, Phase 2); credential-revocation checks
(first mutating request, Phase 2).
