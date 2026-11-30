# SALSA-3-13 — `salsa migrate` asserts migration-role ownership (E3-07)

**Sprint:** 3 / W1 · **Priority:** P2 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** none. Touches `crates/salsa-cli`
(`src/migrate.rs`).

**Spec basis:** escalation E3-07
(`docs/reports/phase-3/escalations.md`): applying `gh/0002` as
`factory_migrate` failed mid-sequence with "must be owner of table
publication_records" because six tables had been created with
superuser credentials; the skew was only discoverable by failing an
`ALTER` at apply time and was fixed by manual ownership surgery.

## 1. Why

A migration that fails on ownership *mid-apply* leaves the operator
debugging Postgres grants during a merge window. The failure mode is
silent until the first `ALTER TABLE` hits a mis-owned table, and the
fix (manual `ALTER TABLE ... OWNER TO`) is exactly the kind of
operator surgery the self-sufficiency ruling says the factory must not
require. Detection belongs in the tool, before any DDL runs.

## 2. Required change

1. Before applying any pending migration, `salsa migrate` verifies
   that every table already recorded as factory-managed (derivable
   from `factory_schema_migrations` plus the information schema) is
   owned by the role it is connecting as. On mismatch it refuses
   *before any DDL*, listing each mis-owned table and the exact
   corrective statement (`ALTER TABLE <t> OWNER TO <role>;`).
2. The check is advisory-free and read-only: a clean ownership state
   adds one catalog query and no behavior change.
3. The refusal is actionable and total — all mis-owned tables in one
   report, not fail-at-first.

## 3. Acceptance criteria

- [ ] With a deliberately mis-owned table (test fixture), `salsa
      migrate` refuses before executing any pending migration DDL and
      names the table and corrective statement.
- [ ] With correct ownership, behavior and output are unchanged apart
      from the read-only catalog check.
- [ ] Tests follow the disposable-database harness convention (E3-06):
      no residue on any live stack.
- [ ] E3-07's remediation-candidate line can be closed citing this
      merge (ledger flip happens in the ledger).

## 4. Out of scope

- Automatic ownership repair (the tool reports; the operator or a
  future remediation verb acts).
- Grants/privilege auditing beyond table ownership.
- Changing any existing migration file.

## 5. Permitted new dependencies

None.
