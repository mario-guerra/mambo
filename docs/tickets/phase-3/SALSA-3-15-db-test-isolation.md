# SALSA-3-15 — DB-backed tests adopt the disposable-database harness (E3-06)

**Sprint:** 3 / W1 · **Priority:** P2 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** none. Touches `crates/model-gateway`
(`tests/ledger_postgres.rs`), `crates/README.md`.

**Spec basis:** escalation E3-06
(`docs/reports/phase-3/escalations.md`): the SALSA-3-04 builder's
pool-backed ledger tests ran DDL directly against the live dev stack's
`factory` database, leaving a table outside the migration ledger and
breaking the next `salsa migrate`. A disposable-database harness
already exists and is used by `crates/gh` DB-gated tests
(`SALSA_TEST_*_DATABASE_URL` convention, per the SALSA-3-06 exit
note).

## 1. Why

The dev stack's `factory` database is production state — the real
evidence chain, spend ledger, and publication records — not a test
fixture. One suite already treats it as a fixture; nothing but
convention stops the next one. Aligning every DB-backed suite on the
existing disposable-database harness makes the safe path the only
path, and writing the convention into `crates/README.md` makes it
checkable at review time.

## 2. Required change

1. Migrate `crates/model-gateway/tests/ledger_postgres.rs` to the same
   disposable-database harness the `gh` crate's DB-gated tests use:
   provision an isolated scratch database per run from a
   `SALSA_TEST_*_DATABASE_URL`-style variable, apply the crate's
   migrations to the scratch database, drop it afterward. Zero
   schema or data residue on the configured server, and zero contact
   with any database named `factory`.
2. If harness code needs to be shared across crates to avoid
   duplication, place it where both crates can reach it without new
   dependencies; escalate if no such seam exists.
3. Document the convention in `crates/README.md`: DB-backed tests MUST
   use the disposable harness, MUST NOT run DDL against `factory`, and
   `salsa migrate` is the only migration path for real databases.

## 3. Acceptance criteria

- [ ] `ledger_postgres.rs` provisions and drops its own scratch
      database; asserting zero residue is part of the suite.
- [ ] The suite never connects to a database named `factory` (guard in
      the harness, tested).
- [ ] Remains `#[ignore]`d/env-gated exactly like the `gh` DB-gated
      suites — same activation convention, documented.
- [ ] `crates/README.md` states the convention normatively.
- [ ] E3-06's remediation-candidate line can be closed citing this
      merge (ledger flip happens in the ledger).

## 4. Out of scope

- CI provisioning of a Postgres service for gated suites (future CI
  scope; locked workflow path).
- Rewriting `gh` crate harness internals beyond what sharing requires.
- Any change to production connection handling.

## 5. Permitted new dependencies

None.
