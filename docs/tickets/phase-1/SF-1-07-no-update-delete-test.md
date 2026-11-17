# SF-1-07: No-UPDATE/DELETE conformance test  ⛔ gates P1 exit

**Sprint:** 2 · **Priority:** P0 · **Effort:** S · **Status:** DEFERRED UNTIL SF-1-05

## 1. Overview

The named conformance test from ADR-0007's verification bill: prove the
running service's role **cannot** `UPDATE` or `DELETE` an evidence row —
grants-as-implemented, not grants-as-intended. Small, but it is the test
that converts "insert-only" from a sentence into a property.

## 2. Technical

Spec: ADR-0007 "Grants refinement"; ref-arch §6 (insert-only lifecycle);
ref-arch §10 verification bill row "P1 exit".

- Integration test in `crates/evidence/tests/grants.rs`, connecting as
  `factory_writer` (the exact role the service runs as — read the role
  name from the same configuration path the service uses, so the test
  cannot silently diverge from production wiring):
  1. `UPDATE evidence_records …` → permission denied (assert SQLSTATE
     42501, not just "some error").
  2. `DELETE FROM evidence_records …` → 42501.
  3. `UPDATE chain_head …` → **allowed** (the head is a cursor, not
     evidence) — asserting the grant is exactly as narrow as specified,
     in both directions.
  4. `DROP TABLE` / `ALTER TABLE` as writer → denied.
  5. Enumerate actual grants from `information_schema.role_table_grants`
     for `factory_writer` and assert the full set equals the ADR-0007
     specification exactly (INSERT/SELECT on evidence tables, UPDATE on
     chain_head only) — a future migration that widens a grant fails this
     test even if no code exercises the widened path.
- Runs in the same feature-gated integration profile as SF-1-05's tests.

## 3. Validation

- Test red/green demonstration in the ticket's commit message: show it
  fails against a deliberately widened grant (local, not committed) and
  passes against the real migrations.

## 4. Acceptance criteria

- [ ] All five assertions implemented; grant enumeration compares the
      complete set, not a subset.
- [ ] Role name sourced from service configuration, not retyped.
- [ ] Documented in the test header as the ADR-0007 named check gating
      P1 exit.

## 5. Dependencies

- Blocked by: SF-1-05. Blocks: SF-1-19.

## 6. Cross-boundary impact

Any future migration touching grants must keep this green — that is the
point. No API surface.

## 7. Permitted new dependencies

None beyond SF-1-05's driver.

## 8. Out of scope

Row-level security; audit of non-evidence tables (attribution/mint tables
get their checks with their features); testing `factory_migrate` (it is
never a runtime role — asserting that is wiring review, SF-1-19).
