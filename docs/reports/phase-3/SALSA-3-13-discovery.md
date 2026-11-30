# SALSA-3-13 Discovery Report — Migration-Role Ownership Assertion

**Sub-ticket:** SALSA-3-13-01 (read-only migration and harness verified-facts
report)
**Base commit:** `c24d81c` (main)
**Status of implementation at discovery time:** DEFERRED. This report records
verified facts only; no source, test, config, schema, contract, or manifest
file was created, modified, or deleted while discharging the discovery
obligations.

Every `file:line` citation below was verified by reading the cited lines in
this worktree. Paths are relative to the repository root.

---

## 1. Locked-file confirmation

`.lockedfiles` (read in full) locks: `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
`.gitignore`, `AGENTS.md`.

Proposed modified-file list and lock status:

| Path | Status |
|---|---|
| `crates/salsa-cli/src/migrate.rs` | **unlocked** (implementation + tests) |
| `docs/reports/phase-3/SALSA-3-13-discovery.md` | **unlocked** (this report) |
| `docs/reports/phase-3/SALSA-3-13-exit-note.md` | **unlocked** (exit note) |

No locked path, no existing migration SQL, no shipped migration-registry
entry, no frozen/public contract, and no workflow/infrastructure file needs
to change. **No escalation trigger fired.**

## 2. CLI parse-to-DDL flow (`salsa migrate`)

| Step | Location | Fact |
|---|---|---|
| env names | `crates/salsa-cli/src/main.rs:61–62` | `FACTORY_MIGRATE_DATABASE_URL` is the migrate connection URL (`MIGRATE_DATABASE_URL_ENV`) |
| dispatch | `main.rs:378` | `Some(Command::Migrate { baseline }) => migrate_command(&baseline)` |
| command fn | `main.rs:430–455` | `migrate_command` reads env, builds a Tokio runtime, calls `migrate::migrate`; on error prints `migration failed: {error}` to **stderr** and returns `ExitCode::FAILURE`; on success returns `ExitCode::SUCCESS` with no output |
| entry point | `migrate.rs:86–98` | `pub(crate) async fn migrate(database_url, baseline, applied_by) -> Result<(), MigrationError>`; builds a `PgPool` with `.max_connections(1)` (migrate.rs:92) |
| lock wrapper | `migrate.rs:100–119` | `migrate_pool` acquires **one** `PoolConnection`, takes `pg_advisory_lock(9_002_003)` (migrate.rs:106), runs `migrate_connection`, unlocks on success |
| executor | `migrate.rs:121–208` | `migrate_connection(&mut PoolConnection<Postgres>, baseline, applied_by)` |

DDL that can occur before pending migrations, in order inside
`migrate_connection`:

1. **Setup DDL** — `CREATE TABLE IF NOT EXISTS factory_schema_migrations`
   (migrate.rs:126–132). This is the **earliest DDL on the path**.
2. History read — `SELECT identity, sha256 FROM factory_schema_migrations`
   (migrate.rs:134). Read-only.
3. Drift check against `migration_hash` (migrate.rs:145–153). Read-only.
4. Baseline branch — ledger `INSERT`s only, inside one transaction
   (migrate.rs:156–186); executes **no migration SQL**.
5. Pending application — per-migration transaction: `raw_sql(migration.sql)`
   (migrate.rs:194) + ledger `INSERT` (migrate.rs:197–204).

There is no other DDL anywhere on the path. The advisory lock
(`SELECT pg_advisory_lock`) and the history read are not DDL.

## 3. Executor, connection lifecycle, role identity, error/output convention

- **Physical connection:** `migrate` builds its pool with
  `max_connections(1)` (migrate.rs:92) and `migrate_pool` acquires a single
  `sqlx::pool::PoolConnection<sqlx::Postgres>` that is passed by `&mut` to
  `migrate_connection` and used for everything — lock, setup DDL, history
  read, and all migration transactions. A preflight invoked at the top of
  `migrate_connection` on the same `&mut connection` is therefore **provably
  on the same physical connection** as all subsequent DDL.
- **Role identity:** no existing code queries the connection role. PostgreSQL
  `current_user` evaluated on that connection is the active migration role
  (the role `ALTER TABLE` statements in pending migrations will run as).
  Using `current_user` inside the single preflight query guarantees identity
  consistency with the DDL connection.
- **Error type:** `MigrationError` (migrate.rs:54–60) with variants
  `Database(sqlx::Error)`, `UnknownIdentity`, `AlreadyApplied`, `Drift`;
  rendered via `std::fmt::Display` (migrate.rs:62–77); `From<sqlx::Error>`
  (migrate.rs:79–83). A new variant carrying the aggregated mismatch list is
  the established extension point; `migrate_command` renders any variant as
  `migration failed: {error}` on stderr with `ExitCode::FAILURE`
  (main.rs:447–453). Multi-line `Display` output is compatible with this
  convention.
- **Output convention:** success is silent; failures go to stderr; exit is
  the process `ExitCode`. Existing tests assert on `Err(MigrationError::…)`
  variants from the library entry point (migrate.rs:330–334), not on process
  output.

## 4. Factory-managed table derivation, scope, one-query strategy, quoting

- **Ledger semantics:** `factory_schema_migrations(identity, sha256,
  applied_at, applied_by)` records applied migration **identities**
  (migrate.rs:126–132). The embedded registry (migrate.rs:12–51) pairs each
  identity with its full SQL via `include_str!`. The managed-table set is
  therefore derivable **statically**: for each registry identity, the tables
  its SQL creates; a table is factory-managed iff its creating identity is
  recorded in `factory_schema_migrations`.
- **CREATE TABLE inventory (all 10 registry files read):** 17 statements, all
  of the exact shape `CREATE TABLE <lowercase_name> (` — unqualified
  (default `public` schema), unquoted, no `IF NOT EXISTS`, no `UNLOGGED`,
  no partitioning: `approvals`, `artifacts`, `chain_head`,
  `evidence_records`, `mint_audit`, `attribution`, `credential_mints`,
  `credential_revocation_outcomes`, `publication_records`,
  `credential_dispositions`, `intake_records`, `intake_dispatches`,
  `model_gateway_attribution`, `model_gateway_input_artifact_attribution`,
  `model_gateway_daily_spend`, `execution_operations`, `execution_claims`.
  No comment or string literal anywhere in `crates/*/migrations/*.sql`
  contains the text `CREATE TABLE` (verified by search), so token-level
  derivation from the embedded SQL is unambiguous. `artifact-store/0002` and
  `gh/0002` create no tables (ALTER/INDEX/VIEW only) — an empty per-identity
  set is valid. Non-table objects (indexes `evidence_store.sql:21`,
  `credential_audit.sql:31`, `intake_records.sql:41,49`; view
  `credential_audit.sql:49`) are **excluded**: the ticket scopes ownership to
  tables, and `pg_class.relkind = 'r'` filtering enforces this.
- **Schema scope:** `public` only — no migration qualifies a schema or
  creates one.
- **One-query clean path** (designed, not yet implemented):

  ```sql
  WITH managed(identity, table_name) AS (VALUES ($1-bound pairs…))
  SELECT n.nspname, c.relname,
         pg_get_userbyid(c.relowner) AS actual_owner,
         current_user AS expected_owner
  FROM managed m
  JOIN factory_schema_migrations f ON f.identity = m.identity
  JOIN pg_catalog.pg_class c ON c.relname = m.table_name AND c.relkind = 'r'
  JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
                                AND n.nspname = 'public'
  WHERE pg_get_userbyid(c.relowner) <> current_user
  ORDER BY n.nspname, c.relname
  ```

  Properties: catalog/metadata reads only; managed set derived from actual
  ledger rows; only currently-existing table objects; deterministic
  fully-qualified ordering; executable once at the top of
  `migrate_connection` **before the setup DDL**; returns everything needed
  for corrective-SQL generation.
- **Fresh-database case without a second query:** the query references
  `factory_schema_migrations`; on a database that has never been migrated it
  fails with SQLSTATE **42P01** (`undefined_table`). Outside a transaction a
  failed statement does not poison the sqlx session, so the preflight treats
  exactly 42P01 as "no ledger ⇒ no managed tables ⇒ vacuous pass" and every
  other error as fail-closed. The clean path on an initialized database is
  exactly **one** read-only catalog query, matching the ticket's "adds one
  catalog query" requirement; the preflight precedes even the setup DDL, so
  no escalation trigger ("preflight cannot precede existing setup DDL")
  fires.
- **Identifier quoting:** the repository has **no canonical PostgreSQL
  identifier formatter** (searched `current_user`, `pg_class`, `pg_roles`,
  quoting helpers across `crates/`). Per the approved plan, a module-local
  formatter is authorized: double-quote and double embedded quotes
  (`"` → `""`), applied to schema, table, and role in the corrective
  statement: `ALTER TABLE "public"."<table>" OWNER TO "<role>";`.
- **Mismatch message content (verified against plan §3 UI/UX):** preflight
  failure context, fully qualified table, actual owner, expected owner, and
  the exact corrective statement, one line per mismatch, all mismatches in
  one report, deterministic order.

## 5. E3-06 disposable-database lifecycle (verified)

The convention already lives in this module's test block
(migrate.rs:213–263) and is the same `SALSA_TEST_*_DATABASE_URL` env-gated
`#[ignore]` pattern used by `crates/gh` and the `main.rs` test helpers
(`with_disposable_database`, main.rs:4206ff):

- `SALSA_TEST_ADMIN_DATABASE_URL` (migrate.rs:238–244): maintenance
  connection to database `postgres`; has authority for
  `CREATE DATABASE <name> OWNER factory_migrate` (migrate.rs:248) and
  `DROP DATABASE <name> WITH (FORCE)` (migrate.rs:259) — the teardown owner.
- `SALSA_TEST_MIGRATE_DATABASE_URL` (migrate.rs:232–235): the migrate-role
  connection, re-pointed at the unique disposable database
  (`unique_database`, migrate.rs:224–230: pid + nanosecond suffix).
- Tests are `#[tokio::test]` + `#[ignore = "requires explicit disposable
  PostgreSQL credentials; never targets the factory database"]`
  (migrate.rs:313–316, 400–403) and end with `drop_database`, leaving zero
  residue. CI runs `cargo test --workspace` without `--ignored`
  (`.github/workflows/rust-ci.yml:79`), so DB-backed tests never run against
  CI or any live stack.
- **Safe ownership-mismatch setup without creating roles:** the admin
  connection and the migrate connection are **distinct roles** (admin can
  `CREATE DATABASE … OWNER factory_migrate`, i.e. is not `factory_migrate`
  on the dev stack). Executing a registry migration's SQL over the admin
  connection inside the disposable database yields tables owned by the admin
  role — a genuine mismatch for the migrate role, exactly E3-07's
  superuser-created-tables root cause. No `CREATE ROLE`, no grants, no
  harness change. The test asserts the two `current_user` values differ and
  panics with a clear message otherwise (mis-configured harness).
- **Residue verification:** `DROP DATABASE … WITH (FORCE)` removes the
  database and everything in it; no cluster-level object (role, tablespace)
  is ever created, so teardown is total by construction.

## 6. Production-safe pending-DDL fixture (proven mechanism)

Precedent: `migration_path_widens_artifact_provenance_after_applied_0001`
(migrate.rs:400–460) already applies one registry migration's SQL
out-of-band, records it via the **baseline** branch of the normal
`migrate()` entry point (which inserts ledger rows but runs no migration
SQL, migrate.rs:156–186), and leaves the other nine registry migrations
**pending**. The ownership fixture composes the same verified pieces:

1. Create disposable DB (admin).
2. Apply `artifact-store/0001_artifact_store.sql` via the **admin**
   connection ⇒ `artifacts` exists, owned by the admin role.
3. `migrate(url, &["artifact-store/0001_artifact_store.sql"], …)` as the
   migrate role records the baseline. (First call: no ledger yet ⇒ preflight
   passes vacuously via 42P01; baseline branch runs no migration DDL.)
4. `migrate(url, &[], …)` now has nine pending migrations and one mis-owned
   managed table ⇒ must refuse **before any pending DDL**. Observable:
   `to_regclass('public.chain_head') IS NULL` (evidence/0001 never ran — the
   same probe the existing baseline test uses, migrate.rs:343) and the
   ledger still has exactly one row (no history mutation).
5. Apply the reported corrective statement verbatim via admin, re-run
   `migrate(url, &[], …)` ⇒ success; all registry rows recorded — the
   clean-ownership regression through the same entry point.
6. `drop_database` teardown.

This uses the normal migration entry point, exercises the real pre-DDL
ordering boundary, edits no existing migration SQL, does not alter the
shipped `REGISTRY` (migrate.rs:12–51), and does not manufacture
factory-managed status — the baseline branch is production semantics
(exactly how the live stack recorded out-of-band schemas). **Exactly one
viable production-safe fixture mechanism: confirmed.**

## 7. Dependencies and validation commands

- `crates/salsa-cli/Cargo.toml` already has `sqlx` (postgres,
  runtime-tokio), `tokio`, `sha2` — **no dependency change needed**;
  workspace `crates/Cargo.toml` untouched.
- CI policy (`.github/workflows/rust-ci.yml:33,56,79`): `cargo fmt --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`. Targeted DB command:
  `cargo test -p salsa-cli migrate -- --ignored` with the two
  `SALSA_TEST_*` URLs pointing at a disposable-capable scratch server
  (never the live `factory` database, per E3-06).

## 8. Conclusion

All open discovery questions are answered with citations; no frozen-contract
conflict exists; the fixture mechanism is proven from existing in-repo
precedent; no dependency, migration, registry, or protected-path change is
required.

**Ready for implementation**
