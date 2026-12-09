# MAMBO-6-07 — Deterministic ticket-shape classifier at admission

**Sprint:** 6 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`8859cdd`)

**Depends on:** none (gap #92 transcripts already landed as MAMBO-6-01).
Touches `crates/contracts` (pure heuristic), `crates/salsa-cli`
(submit surfacing + measures), `crates/mcp-operator` (submit_work
parity), `crates/dashboard` (recommendation rendering). No schema,
policy, or locked-file changes.

**Spec basis:** `docs/enterprise-gap-ledger.md` gap #90, operator
remedy refinement (2026-12-06): an intake-time ticket-shape classifier
deciding single pipeline vs. program fleet, built as pass 1 — a
deterministic heuristic; the classifier recommends, the operator
decides, and the decision is evidence-recorded like a gate verdict.

## 1. Why

MAMBO-10-01 entered as one ticket and decomposed into exactly one
member that built an entire product in a single code stage. Every
downstream stage inherited product-scale surface, which is what made
the turn caps bind (gap #89) and made every build-review-fix cycle
maximally expensive to lose. The program machinery already exists;
nothing at admission steers an oversized ticket toward it. First
labeled example: MAMBO-10-01's takes are "should have been a fleet".

## 2. Required change

1. **A pure, deterministic shape heuristic** (no model calls, no IO)
   in `crates/contracts`: ticket content in, recommendation out —
   `SinglePipeline` or `ProgramFleet` — plus the list of fired
   signals. Pass-1 signals, each individually justified in rustdoc:
   acceptance-criteria count above a threshold, greenfield-product
   indicators (e.g. the ticket targets a product path that the
   repository does not yet contain — repo facts are supplied by the
   caller as an input struct, keeping the function pure), and
   enumerated-subsystem density (a ticket naming many distinct
   deliverable layers). Thresholds are named constants with the
   gap #90 citation; calibration requirement: the heuristic MUST
   recommend `ProgramFleet` for the MAMBO-10-01 ticket text (the
   labeled example) and `SinglePipeline` for a representative small
   ticket (use existing phase-6 factory tickets as fixtures).
2. **Surfacing at submission, never a gate.** `mambo submit` (CLI)
   and `submit_work` (MCP, which inherits by calling the same shared
   path) print/return the recommendation and its fired signals as
   part of the submission result. The recommendation is advisory: it
   MUST NOT block or delay admission, and it MUST NOT change the
   submitted work's routing on its own.
3. **Evidence-recorded like a gate verdict.** The recommendation and
   fired signals land as measures on the submitted request (the
   existing free-form measure plumbing; precedent:
   `execution.budget_rearm.*` from MAMBO-6-03), e.g.
   `intake.ticket_shape.recommendation` and
   `intake.ticket_shape.signals`. The operator's actual choice is
   already evidence (the submitted target: pipeline vs. program), so
   recommendation + choice together form the labeled-pair record that
   pass 2 (the local classifier) will train on.
4. **Dashboard visibility.** The run detail page renders the recorded
   recommendation measure when present (read-only, existing
   template patterns; no new routes).

## 3. Acceptance criteria

- [ ] The heuristic is a pure function with no IO; unit tests cover
      each signal independently and the combined thresholds.
- [ ] MAMBO-10-01's ticket text yields `ProgramFleet`; a
      representative small factory ticket yields `SinglePipeline`
      (fixture-based tests, fixtures checked in).
- [ ] CLI submit output includes the recommendation and signals;
      MCP `submit_work` returns byte-identical recommendation content
      via the shared path (parity test).
- [ ] The measures land on the request and are asserted in a
      Postgres-gated integration test.
- [ ] A submission is never blocked, delayed, or re-routed by the
      recommendation (test proves admission result is unchanged
      apart from the advisory fields).
- [ ] Dashboard renders the recommendation on the run detail when the
      measure exists and renders nothing when absent (capability
      degrade), asserted in the dashboard Postgres suite.
- [ ] No locked files, no schema changes, no new dependencies.

## 4. Out of scope

- Pass 2 (the trained local classifier) and any model call.
- The sibling model-routing classifier mentioned in the ledger.
- Blocking enforcement or operator-confirmation gates on shape.
- Any change to ProgramWorkflow/ProgramDecompositionWorkflow.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace`, plus the
Postgres-gated suites for the touched crates (`salsa-cli`,
`mcp-operator`, `dashboard`) under the `SALSA_TEST_*_DATABASE_URL`
convention.

## 7. Escalation path

Any apparent need to touch a locked glob, a frozen schema, or to add
a dependency: STOP and record the exact conflict in the lane report.
