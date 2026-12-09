# MAMBO-6-09 — Quantitative-limit provenance in the normative ticket template

**Sprint:** 6 · **Priority:** P1 · **Effort:** M · **Status:** MERGED (`fe86a79`)

**Depends on:** MAMBO-6-08 (same files: template + lint; land that
first). Touches `docs/operations/ticket-template.md`,
`crates/contracts/src/ticket_lint.rs`,
`crates/orchestration/src/workflow.rs` (grammar instruction), test
fixtures. No locked files, no schema changes.

**Spec basis:** `docs/enterprise-gap-ledger.md` gap #99 remedy:
ticket-authoring marks every quantitative limit as operator-stated
(with source) or planner-derived (with derivation); derived limits
require explicit operator ratification before the ticket freezes and
must land as operator-overridable configuration, never hard constants
(the `SPEND_CUTOFF_USD` env-override pattern is the precedent).

## 1. Why

Mid-demo, the operator hit a $4.50/$5.00 per-session spend cutoff he
never specified. Planning had derived it from a remark about a weekly
key budget and baked it into an acceptance criterion as a hard,
fail-closed number; every gate then faithfully enforced an invented
requirement. The inference was reasonable and the enforcement was
correct — the failure was that nothing marked the number as
inferred-not-stated, so no gate ever asked the one party who could
veto it. Gates verify conformance to the ticket; nothing verifies the
ticket's provenance.

## 2. Required change

1. **Template rule (next free id after MAMBO-6-08's, expected
   TKT013).** Every *enforced quantitative limit* in a ticket — a
   number the implementation will refuse, cap, or stop on (budgets,
   ceilings, cutoffs, timeouts, rate caps) — MUST carry an inline
   provenance tag: `(operator-stated: <source>)` or
   `(derived: <one-line derivation>)`. A ticket containing a
   `derived:` tag MUST also carry an explicit ratification line
   (exact grammar defined in the template) recording the operator's
   approval before the ticket's Status may leave PROPOSED. The
   template MUST also state (and the lint enforce textually) that
   derived limits are implemented as operator-overridable
   configuration with a documented default, never hard constants.
2. **Precision over recall in the lint.** Mechanical detection of
   "enforced quantitative limit" must be deliberately narrow to stay
   honest: detect currency amounts (`$N`, `N USD`) and
   keyword-adjacent numerics (a number within the same sentence as
   cap/ceiling/cutoff/limit/budget/timeout/max — exact keyword list
   stated in the template rule). Version numbers, ports, line
   numbers, counts of tests, and rule ids MUST NOT trip the rule.
   The phase-3 corpus test is the precision gate: it MUST stay green
   with zero historical edits, under the same applicability-cutoff
   mechanism MAMBO-6-08 introduces.
3. **Generated tickets comply.** The tickets-stage grammar
   instruction additionally requires provenance tags on every
   enforced limit in generated tickets and forbids inventing
   `operator-stated` sources — a limit the planner cannot source MUST
   be tagged `derived:`.
4. **Ratification is operator-legible.** The template defines the
   ratification line format so it is greppable and the dashboard-less
   reader can audit it; no new factory machinery (the T3-style
   in-ticket approval line from MAMBO-6-05 is the precedent).

## 3. Acceptance criteria

- [ ] Template documents TKT013's MUST sentences including the
      keyword list, tag grammar, ratification line grammar, and the
      overridable-configuration requirement; the lint enforces
      exactly those sentences.
- [ ] Lint unit tests cover: untagged `$` amount (violation), untagged
      keyword-adjacent number (violation), tagged operator-stated
      (clean), tagged derived WITHOUT ratification line (violation),
      tagged derived WITH ratification line (clean), and the
      MUST-NOT-trip cases (versions, ports, test counts, rule ids).
- [ ] Phase-3 corpus test green with zero historical edits.
- [ ] A fixture reproducing the gap #99 AC9 shape (an unsourced
      `$5.00` session ceiling in an acceptance criterion) is rejected
      with the TKT013 diagnostic through the CLI lint path.
- [ ] Intake refuses a violating submission with the existing
      `ticket_lint` payload shape.
- [ ] Grammar instruction requires the tags; validator accepts a
      conformant generated ticket (unit test).
- [ ] No locked files, no schema changes, no new dependencies.

## 4. Out of scope

- Runtime enforcement of the overridable-configuration requirement
  (review judgment, not lint-detectable).
- Retro-tagging any historical ticket.
- Any natural-language inference in the lint (deterministic text
  rules only).

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace`, plus the
intake Postgres-gated suite under the `SALSA_TEST_*_DATABASE_URL`
convention.

## 7. Escalation path

If narrow detection proves impossible without false positives on the
historical corpus, or any locked surface appears required: STOP and
record the exact conflict in the lane report.
