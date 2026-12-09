# MAMBO-3-66 — Invariant stamping: decomposed tickets carry the PRD invariants they touch

**Sprint:** 3 · **Priority:** P1 · **Effort:** M ·
**Status:** MERGED (`5ecdb11`) — operator lane; pipeline frozen per 2026-12-08
ruling.

**Depends on:** MAMBO-3-62 (named invariants are what gets stamped);
MAMBO-3-47 (`mambo program show`, the Gate D review surface this
ticket extends).

**Spec basis:** operator direction (mario-guerra, 2026-12-08):
requirement → invariant → ticket → evidence must be one traceable
chain; ADR-0012 §Decision item 5 (Gate D validates traceability — the
P0-coverage rule this ticket deepens from "requirement → ≥1 ticket" to
"invariant → named tickets").

---

## 1. Why — the traceable chain breaks between the PRD and the tickets

MAMBO-3-62 names behavioral invariants in the PRD; MAMBO-3-63 checks
the design against them. But once decomposition splits the program into
tickets, the invariants vanish: no ticket says which claims it is
responsible for upholding, so reviewers rediscover intent per ticket
(churn) and the evidence chain cannot answer "which commits uphold
INV-3?". Stamping closes the gap with the same mechanism the factory
already trusts for seams (MAMBO-3-57) and test authorizations
(MAMBO-3-50): a declared, lint-validated block.

## 2. Required change

1. **Convention.** A decomposed ticket MAY carry an `Invariants:`
   block (marker line, `- ` list items — the house block shape):
   each entry one `INV-<N>` id from the owning program's PRD.
2. **Decomposition prompt.** The tickets-stage instruction directs the
   model to stamp each emitted ticket with the invariant ids its scope
   touches (threading precedent: the MAMBO-3-47 rejection-note
   injection into the tickets-stage input).
3. **Machine-half validation (Gate D).** For a program whose PRD has a
   `Named invariants:` section, the decomposition validation adds,
   alongside the existing P0-coverage rule: every stamped id resolves
   to a PRD invariant (unknown id = fail-closed defect), and every PRD
   invariant is stamped on at least one ticket (uncovered invariant =
   fail-closed defect). Programs without named invariants validate
   exactly as today (opt-in rollout posture).
4. **Review surface.** `mambo program show` renders an invariant
   coverage map (INV-id → ticket ids) so Gate D ratification visibly
   covers the assignment. Machine output under new keys only.
5. **Ticket lint.** A shape rule for the `Invariants:` block (well-
   formed ids, non-empty when the marker is present), joining the
   TKT014/015/016 family at intake.

## 3. Acceptance criteria

1. [ ] Fixture decomposition with a stamped, fully covering ticket set
   passes Gate D validation; the coverage map renders in
   `mambo program show` (tests at both layers).
2. [ ] An unknown stamped id and an uncovered PRD invariant each
   produce a fail-closed Gate D defect naming the id (tests).
3. [ ] A program whose PRD has no named invariants validates and
   renders exactly as before (test; pre-existing machine output
   byte-identical).
4. [ ] Malformed `Invariants:` blocks are intake lint findings (unit
   tests: bad id shape, empty block).
5. [ ] The tickets-stage instruction contains the stamping directive
   (test proving it reaches the model prompt, per the MAMBO-3-47
   note-propagation precedent).
6. [ ] Full DoD green.

## 4. Out of scope

- Verify-stage enforcement of invariants on implementation commits
  (a later ticket in the series, after per-language property profiles
  exist).
- Judging whether a stamp is *correct* — the operator reviews the
  coverage map at Gate D; the machine owns resolution and coverage
  only.
- Changes to the published-ticket format beyond the optional block.
- Any frozen schema or ADR edit — conflicts STOP and escalate.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` all green,
plus `cargo test -p orchestration --test decomposition_workflow --
--ignored` and `cargo test -p mambo-cli --test dag_ratification --
--include-ignored` (credentialed tier, env per `crates/README.md`).

## 7. Commit

Exactly one commit: `MAMBO-3-66: stamp decomposed tickets with the PRD
invariants they uphold`. No trailers.
