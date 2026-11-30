# SALSA-3-15-D1 — Discovery: the disposable-database seam and affected call graph

Read-only source verification for SALSA-3-15 (E3-06 remediation), at
`main` @ `c24d81c`. Every fact below carries a `file:line` citation
against that ref. No repository files were modified by this discovery.

## 1. Current model-gateway ledger suite (the defect surface)

`crates/model-gateway/tests/ledger_postgres.rs` (186 lines, five
`#[tokio::test(flavor = "multi_thread")]` tests):

- **Connection creation:** `connect()` at `ledger_postgres.rs:17-26`
  calls `tokio_postgres::connect(url, NoTls)` (`:18`) and spawns the
  connection driver on tokio (`:21-23`).
- **Environment variables (live stack — the E3-06 defect):**
  `FACTORY_MIGRATE_DATABASE_URL` read at `ledger_postgres.rs:31`,
  `FACTORY_WRITER_DATABASE_URL` at `:50`. Both point at the dev stack's
  `factory` database; there is **no scratch database and no guard**.
- **DDL against the configured database:** `exclusive_clean_table()`
  (`ledger_postgres.rs:30-47`) takes advisory lock 304 (`:35`), runs
  `DROP TABLE IF EXISTS model_gateway_daily_spend CASCADE` (`:39`),
  then re-applies migration 0002 via
  `include_str!("../migrations/0002_daily_spend_ledger.sql")` (`:43`).
- **Ignore marker:** every test carries
  `#[ignore = "requires the SF-1-04 PostgreSQL stack and FACTORY_*_DATABASE_URL"]`
  (`ledger_postgres.rs:72,99,127,148,170`).
- **Cleanup behavior:** none. The table is left behind after every run
  (next run drops/recreates it). This is exactly the residue E3-06
  documents.
- **Ledger API under test:** `PostgresDailySpendLedger::new(client:
  Client)` at `crates/model-gateway/src/ledger.rs:56-61`; trait
  `DailySpendLedger::{reserve, reconcile}` (`src/ledger.rs:98+`).
- **Migrations:** `crates/model-gateway/migrations/0001_model_attribution.sql`
  (attribution tables + grants to `factory_writer`) and
  `0002_daily_spend_ledger.sql` (`model_gateway_daily_spend` + `GRANT
  SELECT, INSERT, UPDATE … TO factory_writer`). There is no callable
  Rust migration entry point in model-gateway; `salsa migrate`
  (`crates/salsa-cli/src/migrate.rs`) is the production path, and the
  established test convention applies migration SQL via `include_str!`
  (see §2).

## 2. The established `gh` disposable-database harness (the seam)

Two gh suites participate in the `SALSA_TEST_*_DATABASE_URL`
convention (confirmed by exhaustive grep; `dry_run.rs`,
`local_publication.rs`, `http_api.rs`, `live_smoke.rs`, `scanners.rs`
do not touch PostgreSQL):

- `crates/gh/tests/credential_store.rs` — harness at `:22-84`.
- `crates/gh/tests/publication.rs` — harness at `:49-112` (a
  **per-file duplicate** of the same pattern; the harness is *not* a
  shared library and gh exports no test-support API).

Verified lifecycle (citations from `credential_store.rs`; publication
is structurally identical):

```text
env var ──▶ isolated_options(environment, database)            :22-25
             std::env::var(environment).expect(...)             :23
             PgConnectOptions::from_str(&url).unwrap()
                 .database(database)                            :24   ← retarget
scratch name ─▶ format!("salsa_gh_store_{pid}_{uuidv7.simple}") :35-39
admin conn ──▶ PgPool::connect_with(isolated_options(
                 "SALSA_TEST_ADMIN_DATABASE_URL", "postgres"))  :40-45
create ──────▶ CREATE DATABASE {db} OWNER factory_migrate       :46-49
migrate conn ▶ isolated_options("SALSA_TEST_MIGRATE_DATABASE_URL",
                 &database)                                     :50-55
migrations ──▶ sqlx::raw_sql(include_str!(
                 "../migrations/0001_credential_audit.sql"))    :56-59
writer conn ─▶ isolated_options("SALSA_TEST_WRITER_DATABASE_URL",
                 &database)                                     :60-65
teardown ────▶ Disposable::drop_database(self)                  :75-83
                 close pools, then
                 DROP DATABASE {db} WITH (FORCE)                :78
activation ──▶ #[ignore = "requires a disposable PostgreSQL
                 (SALSA_TEST_*_DATABASE_URL)"]                  :103 etc.
```

Facts that constrain reuse:

- **Client types:** gh uses `sqlx::PgPool`/`PgConnectOptions`
  (`crates/gh/Cargo.toml:26`: `sqlx 0.8.6`). model-gateway uses
  `tokio-postgres 0.7` (`crates/model-gateway/Cargo.toml:18`) and has
  **no sqlx dependency**.
- **Missing-variable behavior:** `expect("explicit disposable test
  database URL")` panics (fail closed) — `credential_store.rs:23`.
- **Factory guard:** none exists in the gh harness. The dbname is
  always overridden (`.database(database)`), but nothing *rejects* a
  `factory` target. The guard required by SALSA-3-15 is new, local,
  test-only code — permitted scope.
- **Panic/unwind cleanup:** none. `drop_database` is called at the
  end of each test body; a mid-test panic leaks the scratch database.
- **Residue check:** none. gh drops but never asserts absence.
- **Activation command (per `crates/README.md:103-106` precedent):**
  `cargo test -p <crate> --test <suite> -- --ignored` with the three
  `SALSA_TEST_*_DATABASE_URL` variables exported.
- **Role topology:** scratch databases are owned by `factory_migrate`
  (`credential_store.rs:46`); migrations grant to `factory_writer`
  (`model-gateway/migrations/0001:24-27`, `0002:14-17`) — the same
  compose role topology the gh suites require
  (`credential_store.rs:7-10`).

## 3. Dependency-boundary audit

| Candidate edge | Required? | Verdict |
|---|---|---|
| model-gateway → gh (import harness) | would need `gh` dep edge **and** sqlx | prohibited; not taken |
| model-gateway → sqlx | would change `Cargo.toml`/`Cargo.lock` | prohibited; not taken |
| new shared test-support crate | new workspace member + two new edges | prohibited; not taken |
| local reimplementation with existing deps (`tokio-postgres 0.7`, `uuid 1` `v4`, `tokio 1`) | no manifest or lockfile change | **selected** |

`tokio_postgres::Config` implements `FromStr` (URL and key-value
forms), exposes `get_dbname()` and `dbname(&mut self, &str)`, and
`Config::connect(NoTls)` yields `(Client, Connection)` — the exact
capabilities `isolated_options` uses from sqlx. `uuid` with the `v4`
feature (`model-gateway/Cargo.toml:19`) provides
`Uuid::new_v4().simple()`; gh's `now_v7()` is only a uniqueness
source, not a contract. `tokio::spawn`'s `JoinHandle` surfaces body
panics as `JoinError::is_panic()` — the source-verified mechanism for
supported panic/unwind cleanup (model-gateway already depends on
`tokio` `rt-multi-thread`, `macros`; the current suite already calls
`tokio::spawn` at `ledger_postgres.rs:21`).

**Conclusion: no `Cargo.toml`, `Cargo.lock`, third-party, direct
workspace, or transitive dependency change is required.**

## 4. Locked/frozen-path finding

Per `.lockedfiles` (repo root): no glob covers
`crates/model-gateway/tests/*`, `crates/README.md`, or
`docs/reports/phase-3/*`. `.github/workflows/*` is locked and is not
touched. No frozen contract (`contracts/schemas/*`,
`contracts/tests/*`) is reached by this call graph. Migration SQL
files are read via `include_str!` only — never modified.

## 5. E3-06 remediation-candidate entry and closure procedure

`docs/reports/phase-3/escalations.md:170-185`: "E3-06 — Builder live
tests left schema residue on the dev stack (2026-11-29, OPEN)".
Remediation candidate (`:182-185`): "DB-backed test suites must
provision an isolated scratch database/schema and tear it down; the
dev stack's `factory` database is production state, not a fixture.
Ticket candidate for W1." Closure procedure (ledger precedent, e.g.
E3-07 at `:189`): the escalation-ledger owner flips OPEN→FIXED citing
the merged change; this ticket only supplies the evidence package
(exit note), never edits the ledger.

## 6. Selected outcome: **Reuse**

The seam is the *convention*, not a code artifact: gh itself
instantiates the harness per test file (two verified duplicates,
§2). Model-gateway reuses the exact convention — same three
environment variables, same missing-variable fail-closed behavior,
same scratch-name shape (`salsa_<crate>_{pid}_{uuid.simple}`), same
`CREATE DATABASE … OWNER factory_migrate`, same `include_str!`
migration application, same `DROP DATABASE … WITH (FORCE)`, same
`#[ignore = "requires a disposable PostgreSQL
(SALSA_TEST_*_DATABASE_URL)"]` marker — implemented locally in
`ledger_postgres.rs` with model-gateway's existing dependencies.
Sharing code is not needed (the convention's own precedent is
per-file instantiation), so the ticket's "escalate if no such seam
exists" clause is not triggered. **Extract** is rejected (any shared
placement creates a prohibited dependency edge); **Escalate** is not
warranted (no trigger in the plan's list fires — permissions,
guardability, panic cleanup, and residue verification are all
satisfiable with existing capabilities, §3).

The revised, non-conditional implementation plan is
`SALSA-3-15-design.md` (the P1 gate document).
