# SALSA-3-13 Exit Note — `salsa migrate` ownership preflight (E3-07)

**Base:** `c24d81c` (main) · **Branch:** `build/salsa-3-13` · one commit.
Discovery report: `docs/reports/phase-3/SALSA-3-13-discovery.md`
(concluded **Ready for implementation**; no escalation trigger fired).

## Defect

E3-07: six tables applied with superuser credentials were owned by
`postgres` instead of `factory_migrate`; `gh/0002`'s `ALTER TABLE`
failed **mid-apply** with "must be owner of table publication_records",
requiring manual ownership surgery during a merge window. The skew was
invisible until the first `ALTER` hit a mis-owned table.

## Fix

`crates/salsa-cli/src/migrate.rs` — a read-only ownership preflight,
`assert_managed_table_ownership`, invoked at the top of
`migrate_connection` on the **same physical connection** the executor
uses for all DDL (the pool is `max_connections(1)`; one
`PoolConnection` is threaded through lock → preflight → DDL):

- **Before any DDL**, including the `factory_schema_migrations` setup
  `CREATE TABLE IF NOT EXISTS` and the baseline ledger inserts.
- **Managed-set derivation:** table names are derived statically from
  the embedded registry SQL (`created_tables`, token-level parse of
  `CREATE TABLE [IF NOT EXISTS] <name>`; all 17 registry statements are
  unqualified/unquoted `public` tables) and joined against the actual
  `factory_schema_migrations` rows — a table is checked iff its creating
  migration is recorded as applied and the table currently exists.
- **Exactly one clean-path catalog query** (`unnest` of the
  identity/table pairs joined to the ledger, `pg_class`/`pg_namespace`,
  `relkind = 'r'`, `nspname = 'public'`), comparing
  `pg_get_userbyid(c.relowner)` against `current_user` — the active
  migration role on that very connection. SQLSTATE 42P01 (no ledger ⇒
  never-migrated database ⇒ no managed tables) is a vacuous pass; any
  other query error fails closed via `MigrationError::Database`.
- **Total, deterministic refusal:** all mismatches are aggregated
  (never fail-at-first), sorted by qualified name, and rendered through
  the new `MigrationError::OwnershipSkew` variant — per table: qualified
  name, actual owner, expected owner, and the exact quoted correction
  `ALTER TABLE "public"."<table>" OWNER TO "<role>";` (module-local
  `quote_identifier`, `"` → `""`). Rendering flows through the existing
  `migration failed: {error}` stderr + `ExitCode::FAILURE` convention
  (main.rs:447–453); clean-path output and exit are unchanged.
- The tool **reports only**: no `ALTER ... OWNER TO`, grant, revoke, or
  any repair is ever executed by `salsa migrate` (out of scope per the
  ticket).

No dependency, migration-SQL, registry, contract, or locked-path change
(`git diff` touches only `crates/salsa-cli/src/migrate.rs` plus the two
reports; `Cargo.toml`/`Cargo.lock` untouched).

## Evidence

Unit (always-on): `created_tables` derivation against the real registry
(incl. ALTER-only migrations ⇒ empty set, `IF NOT EXISTS`/case
tolerance, lowercase-identifier invariant); `quote_identifier`
escaping; `ownership_skew` aggregation + deterministic ordering +
exact corrective-SQL rendering.

Database-gated (E3-06 `#[ignore]` convention,
`SALSA_TEST_{ADMIN,MIGRATE}_DATABASE_URL`), executed against a
**dedicated scratch PostgreSQL 16 container** created for this build
(`postgres` superuser + `factory_migrate`/`factory_writer` roles —
compose role topology; never the live stack, container removed after):

- `migration_refuses_on_managed_table_ownership_skew` (new): recreates
  E3-07 — `artifact-store/0001` applied over the **admin** connection
  (tables owned by the admin role), recorded as a baseline through the
  normal `migrate()` entry point; the incremental run (nine pending
  migrations) refuses with `OwnershipSkew`, naming
  `public.artifacts`, actual owner (admin role), expected owner
  (migrate role), and the exact correction; asserts **no pending DDL
  effect** (`to_regclass('public.chain_head') IS NULL` — evidence/0001
  is the first pending migration) and **no history mutation** (ledger
  count still 1). Applying the reported statement verbatim via admin
  then re-running `migrate()` applies all ten migrations — the
  corrective SQL is exact and the clean path is intact.
- Existing clean-path regressions
  (`migration_runner_applies_baselines_and_rejects_drift_atomically`,
  `migration_path_widens_artifact_provenance_after_applied_0001`) pass
  unchanged — correct ownership preserves behavior through the
  preflight (fresh-DB 42P01 pass, clean pass, drift still detected).

Results (from `crates/`):

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — all green, 0 failures.
- `cargo test -p salsa-cli migrate -- --ignored` (scratch URLs) —
  `3 passed; 0 failed`.
- Post-pass residue check on the scratch cluster:
  `SELECT count(*) FROM pg_database WHERE datname LIKE 'salsa_migrate_%'`
  → `0` (teardown total; panicking runs skip `drop_database`, a
  pre-existing property of the harness style, cleaned during the run).

## Deferred live verification

- The live `salsa migrate` run against the `factory` database happens
  post-merge by the operator (E3-06: no test or DDL against the live
  stack from a builder). On the live stack the preflight adds one
  read-only catalog query and should pass silently given E3-07's
  ownership surgery already reassigned the six tables.
- E3-07's remediation-candidate ledger flip is **not** in this commit
  (not separately authorized); close it in the ledger citing this
  merge.
