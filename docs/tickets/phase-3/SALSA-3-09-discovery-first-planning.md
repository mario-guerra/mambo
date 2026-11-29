# SALSA-3-09 — Discovery-first planning skill *(direct)*

**Sprint:** 3 / W1 (pulled ahead — gates W0 completion) ·
**Priority:** P0 · **Effort:** S · **Status:** AWAITING T3 GRANT
(scoped skill-edit exception; see §6)

**Depends on:** nothing buildable — ratified by SCOPE.md Amendment A3
(2026-11-29). Blocks the regression re-runs of SALSA-3-04 and
SALSA-3-08, and therefore SALSA-3-06 and W0 exit. Touches exactly
`.agent/workflows/architect.md`, `.agent/workflows/revise.md`, and the
`skill_ref.content_hash` repins in `contracts/stages/architect.v0.json`
and `contracts/stages/revise.v0.json`.

**Spec basis:** escalations E3-02 and E3-03
(`docs/reports/phase-3/escalations.md`); SCOPE.md Amendment A3.

## 1. Why

Two independent T0 planning runs (SALSA-3-04, run
`01a22903-6e6f-7677-996d-af1d65445574`; SALSA-3-08, run
`01a22919-3873-762c-b33f-23764599145d`) escalated at the critique gate
after 4 iterations each (~$0.85/run): when the architect stage could
not discharge its Phase-0 verification obligations from the planning
inputs, it asserted plans deferring verification to a "future
addendum" and kept re-asserting them through revise cycles. The
SALSA-3-03 run over the same skill converged by emitting a
discovery-first decomposition — a read-only discovery sub-ticket
producing a verified-facts report that gates the implementation
sub-tickets. That successful pattern is accidental, not instructed;
this ticket makes it the mandated behavior.

## 2. Verified facts

1. `contracts/stages/architect.v0.json` pins
   `.agent/workflows/architect.md` at
   `sha256:58b637923fc96b69adf09a90b50bd931e599b4bd360c2938ecc43d34b4d82d11`;
   `contracts/stages/revise.v0.json` pins `.agent/workflows/revise.md`
   at
   `sha256:535347c1526808aadc8a7f32b6f8e4450a02cdc1fb5028ff6a15f193c26d3004`.
   Both hashes verified against the working-tree files 2026-11-29.
2. `load_skill` (`crates/stage-runner/src/lib.rs:188`, hash check at
   `lib.rs:207`) verifies skill content against the contract hash
   immediately before every run — skill edits without repins fail
   closed.
3. `architect.md` Phase 0 (lines 19–29) mandates source verification
   ("read every file that will be modified", "confirm all imports at
   their call sites") but contains **no instruction** for the case
   where verification is impossible from the provided inputs.
4. `revise.md` instructs "minimal targeted edits" addressing every
   critique finding and forbids reorganizing untouched text — with no
   escape hatch, a verification-shaped finding gets answered by
   re-asserting the deferral rather than restructuring the plan.

## 3. Required change

1. **`architect.md`** gains an additive Phase-0 directive
   ("unverifiable-obligation rule"), to the effect of: if any Phase-0
   obligation cannot be discharged from the inputs actually provided
   (context snapshot, source-context, repository map), you must NOT
   emit a plan that defers verification to a future addendum,
   amendment, or inspection. Instead emit a **discovery-first
   decomposition**: sub-ticket 1 is a read-only discovery task whose
   deliverable is a verified-facts report with file:line citations
   discharging each unmet obligation; every implementation sub-ticket
   is explicitly gated on that report; the plan enumerates which
   obligations were unmet and which discovery outputs discharge them.
   Exact wording is the implementer's, but it must name the forbidden
   behavior (deferred verification) and the required alternative
   (discovery-first), and must not alter any existing directive.
2. **`revise.md`** gains one additive sentence: when a critique
   finding demands verification the reviser cannot perform from its
   inputs, restructuring the plan into the discovery-first shape *is*
   the minimal compliant edit; re-asserting deferred verification is
   never acceptable.
3. **Repins:** `skill_ref.content_hash` updated for both skills in
   their stage contracts, same commit.

## 4. Acceptance criteria

1. Both skill edits are strictly additive — no existing directive
   text changed or removed (diff-inspectable).
2. Content hashes repinned; the ajv contracts suite passes; a
   hash-verification test or live `load_skill` probe against the
   edited skills is cited in the exit note.
3. No file outside the four named in the header is touched.
4. DoD green from `crates/`.

## 5. Post-merge validation (architect/operator-owned, not the builder's)

SALSA-3-04 and SALSA-3-08 are re-planned through the factory as the
regression tests of this fix. Outcome (converged or escalated, with
run IDs) is recorded against E3-02/E3-03 in
`docs/reports/phase-3/escalations.md`. A converged discovery-first
plan for each closes the escalations.

## 6. Grant required

Editing `.agent/workflows/architect.md`, `revise.md` and repinning
`contracts/stages/{architect,revise}.v0.json` requires a scoped T3
exception covering exactly those four files, this ticket only
(precedent: A1 extension for SALSA-3-07). Amendment A3 anticipates
this grant at W1 decomposition; this ticket is that decomposition
for the planning-skill item. Status flips to READY when the grant is
recorded here.

## 7. Out of scope

Changes to `critique.md` or the critique gate (it behaved correctly —
it caught the defect both times); iteration budgets or escalation
thresholds; stage-contract fields other than the two
`content_hash` values; the Standard Specification Schema in
`architect.md`; durable intake (E3-01, separate W1 candidate).

## 8. Permitted new dependencies

None.
