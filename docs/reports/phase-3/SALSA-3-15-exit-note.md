# SALSA-3-15 exit note — DB-backed tests adopt the disposable-database harness (E3-06)

One commit on `build/salsa-3-15`. Gate artifacts per the SALSA-3-08
precedent: `SALSA-3-15-discovery.md` (D1, verified facts, outcome
**Reuse**) and `SALSA-3-15-design.md` (P1 gate document; the
architect's merge review records the approval).

## What changed

- `crates/model-gateway/tests/ledger_postgres.rs` — rewritten onto the
  gh crate's disposable-database convention. Each gated test now:
  reads `SALSA_TEST_{ADMIN,MIGRATE,WRITER}_DATABASE_URL` (fail-closed
  when absent), rejects any `factory` target **before any connection
  or DDL** (`ensure_not_factory` / `database_config`), provisions a
  unique scratch database (`salsa_model_gateway_{pid}_{uuid}`, owner
  `factory_migrate`), applies the crate's real migration SQL (0001
  then 0002) to the scratch database only, runs the unchanged ledger
  business assertions through writer-role connections, then drops the
  database (`WITH (FORCE)`) and **asserts zero residue** via
  `pg_database`. Migration and test body run inside a spawned task so
  panics (including failed assertions and migration failures) are
  captured, cleanup always runs, and the original failure is re-raised
  afterwards. Diagnostics are phase-labeled
  (provision/migrate/test/cleanup/residue-check) and never contain
  URLs or credentials. The `FACTORY_*_DATABASE_URL` env vars, the
  advisory lock, and the live-stack `DROP TABLE` are gone.
- New tests: `factory_database_is_rejected_before_any_connection_or_ddl`
  and `scratch_database_names_are_safe_bounded_and_unique` (ungated —
  run in every default `cargo test`), and the gated
  `panicking_test_bodies_still_drop_their_scratch_database`
  (deliberate unwind; proves panic-safe cleanup + residue assertion).
- `crates/README.md` — new normative "Database-backed tests" section:
  suites **MUST** use the disposable harness, **MUST NOT** connect to
  or run DDL against `factory`, `salsa migrate` is the **only**
  migration path for real databases, suites **MUST** stay `#[ignore]`d
  behind `SALSA_TEST_*_DATABASE_URL`; credential-safe activation
  example included.

No changes to: `Cargo.toml`, `Cargo.lock`, any `src/**`, migration
SQL, production connection handling, CI workflows, locked paths, or
frozen contracts. No new dependencies.

## Ticket acceptance criteria

1. **Provision/drop own scratch DB, residue assertion in-suite** —
   `try_in_scratch_database` creates, drops, and asserts
   `pg_database` absence on every run. ✔
2. **Never connects to `factory`, guard tested** — guard runs on both
   the configured URL dbname and the retarget name before any
   connection; ungated regression test covers it. ✔
3. **Same `#[ignore]`/env-gated activation as the gh suites** — exact
   marker `requires a disposable PostgreSQL
   (SALSA_TEST_*_DATABASE_URL)`, same three variables, documented. ✔
4. **`crates/README.md` states the convention normatively** — MUST /
   MUST NOT / only-migration-path language. ✔
5. **E3-06 closable citing this merge** — evidence below; the
   OPEN→FIXED flip stays with the escalation-ledger owner. ✔

## E3-06 closure evidence (R1 package)

Remediation candidate (`escalations.md:182-185`): "DB-backed test
suites must provision an isolated scratch database/schema and tear it
down; the dev stack's `factory` database is production state, not a
fixture."

- **Guard regression (ungated, every CI/test run):**
  `cargo test -p model-gateway --test ledger_postgres` → `2 passed; 6
  ignored`.
- **Full gated run** against a throwaway PostgreSQL 16 container
  (`127.0.0.1:15999`, factory role topology; **not** the compose
  stack): `cargo test -p model-gateway --test ledger_postgres --
  --ignored` → **6 passed; 0 failed** (five ledger conformance tests
  plus the panic-cleanup test).
- **Zero server residue after the run:** `SELECT COUNT(*) FROM
  pg_database WHERE datname LIKE 'salsa_model_gateway_%'` → `0`;
  remaining databases: `postgres`, `template0`, `template1` only. The
  throwaway container was destroyed afterwards.
- **The live stack was never touched:** no `FACTORY_*_DATABASE_URL`
  reads remain in the suite; the only reachable targets are
  harness-generated scratch databases, and `factory` is rejected
  pre-connection.

## DoD (from `crates/`)

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — 68 suites, all `ok`, 0 failures
  (new guard/naming tests included; gated suites ignored by default).

## Deferred / out of scope

- CI provisioning of a Postgres service for gated suites (locked
  workflow path, per ticket §4).
- gh harness internals unchanged (sharing wasn't needed: the
  convention's own precedent is per-file instantiation; adding a
  shared crate would create a prohibited dependency edge).
- Escalation-ledger edit (owner-only).
