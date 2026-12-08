# MAMBO-3-46 — Program layer: Gate D machine half — independent DAG re-validation

**Sprint:** 3 (launch-blocking) · **Priority:** P0 · **Effort:** S ·
**Status:** PROPOSED — first of the Gate D split (parent SALSA-3-36 was
CUT after the code-stage builder escalated it Substantive as an XL
single-commit member, evidence seq 445; the split follows the
builder's own seam analysis).

**Depends on:** SALSA-3-35 (decomposition artifact + DAG manifest —
this gate's input).

**Spec basis:** ADR-0012 §Decision item 5 (machine half only); gap
ledger row #53; SALSA-3-36 §0 intake clarifications (operator/
mario-guerra, 2026-12-08), which carry over verbatim; the existing
happy-gate machinery.

---

## 1. Why — the gate's machine half must be independent of the stage

The decomposition stage self-lints its own output; trusting that
self-report would make the stage its own evaluator. Gate D's machine
half re-validates the converged artifact tree independently, so the
human who later ratifies (MAMBO-3-47) reviews work a second
implementation has already proven structurally sound. This ticket
builds ONLY the machine half; ratification, authority, and
publication are MAMBO-3-47 and MAMBO-3-48.

## 2. Required change

1. **Independent re-validation.** On decomposition completion the
   program workflow re-validates the artifact tree independently of
   the stage's self-lint (defense in depth, evaluator independence):
   every ticket through the real linter
   (`contracts::ticket_lint`), plus DAG structural checks — acyclic,
   every edge resolves to a member, risk tiers within the policy
   vocabulary, budget allocations sum within the program envelope,
   every P0 PRD requirement covered by at least one ticket.
2. **Fail-closed rework.** Any machine-half failure fails closed back
   to the decomposition stage with the violation set as revise
   context, exactly once; a second machine-half failure escalates
   (mirrors Gate P's bounded-rework convention per SALSA-3-36 §0.4).
3. **Terminal parked state.** A tree that passes the machine half
   leaves the program parked at `awaiting-ratification` (the state
   the live MAMBO-E-01 program already demonstrates), recording the
   validated manifest digest the human half will bind to.
4. **Tamper evidence.** The machine half operates on the pinned
   artifact tree by digest; any post-stage mutation of a member is a
   digest mismatch and refuses fail-closed.

## 3. Acceptance criteria

1. [ ] The SALSA-3-35 decomposition fixture corpus passes the machine
   half and parks at `awaiting-ratification` with the validated
   manifest digest recorded (workflow test).
2. [ ] The machine half refuses a tampered artifact tree (one ticket
   mutated post-stage) — digest mismatch, fail closed (test).
3. [ ] The checks catch each fixture class: lint-violating ticket,
   cyclic DAG, dangling edge, over-envelope allocation, uncovered P0
   (table-driven tests, independent of the 3-35 stage self-lint
   implementation).
4. [ ] First machine-half failure re-enters decomposition exactly once
   with the violation set as revise context; a second failure
   escalates (workflow test).
5. [ ] DoD: `cargo fmt --check`, `cargo clippy --workspace
   --all-targets -- -D warnings`, `cargo test --workspace` green from
   `crates/`.

## 4. Out of scope

- `mambo approve dag`, `mambo program show`, the program-authority
  record (MAMBO-3-47).
- Ticket publication (MAMBO-3-48).
- Dispatch of ratified tickets (SALSA-3-37); rollup (SALSA-3-38).

## 5. Permitted new dependencies

None. Linter, evidence, and digest machinery all exist.
