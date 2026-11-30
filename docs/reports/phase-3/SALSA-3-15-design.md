# SALSA-3-15-P1 — Approved implementation design: disposable-database harness for model-gateway

Converts the verified facts in `SALSA-3-15-discovery.md` into the sole
authorized design. Approval model per factory precedent (SALSA-3-08
decision ledger, reused by SALSA-3-12): this document is committed
with the implementation and the architect's merge review constitutes
the recorded approval. Every decision below is conclusive; no
implementation choices remain open.

## P1 review criteria, demonstrably met

- **Single definitive outcome:** Reuse (discovery §6). No
  Reuse-versus-Extract alternative survives: Extract is rejected
  because every shared placement creates a prohibited dependency edge
  (discovery §3 table).
- **Exact files:** only `crates/model-gateway/tests/ledger_postgres.rs`
  (rewrite), `crates/README.md` (append one section), and the three
  `docs/reports/phase-3/SALSA-3-15-*.md` deliverables. No-touch:
  `Cargo.toml`, `Cargo.lock`, `crates/model-gateway/src/**`,
  `crates/model-gateway/migrations/**`, `crates/gh/**`,
  `.github/workflows/**`, `docs/reports/phase-3/escalations.md`, all
  `.lockedfiles` globs, all frozen contracts.
- **No guessed APIs:** every symbol used is source-verified —
  `tokio_postgres::Config::{from_str, get_dbname, dbname, connect}`,
  `Client::{batch_execute, query_one, execute}`,
  `Uuid::new_v4().simple()`, `tokio::spawn` →
  `JoinError::{is_panic, try_into_panic}` (discovery §3); the suite
  already uses `tokio_postgres` and `tokio::spawn`
  (`ledger_postgres.rs:18,21`).

## Factory rejection before any connection or DDL

`fn ensure_not_factory(database: &str, source: &str) ->
Result<(), String>` — rejects (ASCII case-insensitive) the name
`factory`. Called from `fn database_config(url: &str, source: &str,
database: &str) -> Config` on **both** the URL's configured dbname
(`Config::get_dbname()`, before any connection is opened) and the
retarget name, then `Config::dbname(database)` retargets exactly as
gh's `isolated_options` does (`credential_store.rs:24`). Error strings
carry only the env-var name and database name — never the URL or
credentials. `fn guarded_config(environment, database)` reads the env
var (fail-closed `expect`, matching `credential_store.rs:23`) and
delegates to `database_config`. Parse failures panic with the env-var
name only.

## Scratch naming and collision resistance

`fn scratch_database_name() -> String` =
`format!("salsa_model_gateway_{pid}_{Uuid::new_v4().simple()}")` —
same shape as gh (`credential_store.rs:35-39`), lowercase
`[a-z0-9_]`, ≤ 63 bytes (20 + ≤10 pid digits + 1 + 32 hex), unique per
call (122 bits of v4 entropy), never equal to `factory` by prefix.

## Connection boundaries

- **Administrative:** `SALSA_TEST_ADMIN_DATABASE_URL` retargeted to
  `postgres` (maintenance DB). Used only for `CREATE DATABASE {name}
  OWNER factory_migrate`, `DROP DATABASE {name} WITH (FORCE)`, and the
  `pg_database` residue query.
- **Migrate:** `SALSA_TEST_MIGRATE_DATABASE_URL` retargeted to the
  scratch database. Applies, via `batch_execute(include_str!(…))` in
  order, `../migrations/0001_model_attribution.sql` then
  `../migrations/0002_daily_spend_ledger.sql` (the crate's real
  migration SQL — the gh-verified test-side application path,
  `publication.rs:83-88`). Also serves the suite's row-inspection
  queries (`today_row`).
- **Writer:** `SALSA_TEST_WRITER_DATABASE_URL` retargeted to the
  scratch database; one fresh `Client` per
  `PostgresDailySpendLedger::new` call, preserving the existing
  multi-connection concurrency and restart semantics.

The advisory lock (`ledger_postgres.rs:15,35`) is deleted: per-test
databases make serialization unnecessary.

## Lifecycle ownership, panic/unwind, residue verification

`async fn try_in_scratch_database(test: impl FnOnce(ScratchDb) ->
Pin<Box<dyn Future<Output = ()> + Send>> + Send + 'static) ->
Result<(), JoinError>` owns the whole lifecycle:

1. **provision** — admin client; `CREATE DATABASE` (phase-labeled
   `expect`).
2. **migrate + test** — run inside `tokio::spawn` so *any* panic
   (migration failure, ledger assertion failure, deliberate unwind)
   is captured as `JoinError` instead of aborting cleanup.
3. **cleanup** — always attempted after the task settles: `DROP
   DATABASE {name} WITH (FORCE)` (force-terminates stray writer
   connections).
4. **residue-check** — `SELECT COUNT(*) FROM pg_database WHERE
   datname = $1` must be 0; asserting zero residue is part of the
   suite (ticket AC 1).
5. Cleanup or residue failure fails the test with a phase label and
   the sanitized scratch name only.

`async fn in_scratch_database(test)` wraps it: on `Err`,
`JoinError::try_into_panic` → `std::panic::resume_unwind` (preserves
the original failure), else panics with the task error.

## Test matrix (P1-required coverage)

| Case | Test | Gated? |
|---|---|---|
| prohibited `factory` input (incl. case variants, URL dbname, retarget name; no credential leak) | `factory_database_is_rejected_before_any_connection_or_ddl` | no — pure guard, runs in default `cargo test` |
| scratch-name safety/bound/uniqueness | `scratch_database_names_are_safe_bounded_and_unique` | no |
| successful scratch lifecycle (provision → migrate → assert → drop → absence) | all five migrated ledger tests (every run exercises steps 1–4) | yes |
| migration failure cleanup | covered by the spawn boundary: migration runs inside the task, so its panic takes the identical cleanup path proven by the panic test | yes (same path) |
| ledger assertion failure cleanup | same spawn boundary; proven by the panic test | yes (same path) |
| supported panic/unwind cleanup + residue reporting | `panicking_test_bodies_still_drop_their_scratch_database` (deliberate panic; asserts `JoinError::is_panic` and relies on the harness's own residue assertion) | yes |

The five existing ledger tests keep their business assertions
verbatim (initialization/ceiling, concurrency, restart durability,
UTC rollover, reconciliation); only their connection plumbing routes
through `ScratchDb`. The `#[ignore]` string becomes exactly the gh
convention: `"requires a disposable PostgreSQL
(SALSA_TEST_*_DATABASE_URL)"`.

## README

Append a `## Database-backed tests` section to `crates/README.md`
(existing style: H2 sections, normative prose, fenced `sh` examples)
stating: DB-backed suites **MUST** use the disposable harness; tests
**MUST NOT** connect to or run DDL against `factory`; `salsa migrate`
is the **only** migration path for real databases; suites **MUST**
stay `#[ignore]`d behind `SALSA_TEST_*_DATABASE_URL`; plus a
credential-safe activation example (placeholder credentials only).

## Commands (DoD + validation)

From `crates/`: `cargo fmt --check`; `cargo clippy --workspace
--all-targets -- -D warnings`; `cargo test --workspace` (guard and
naming tests run here ungated). Gated validation against a
**throwaway, non-compose** PostgreSQL with the `factory_migrate` /
`factory_writer` role topology:
`SALSA_TEST_ADMIN_DATABASE_URL=… SALSA_TEST_MIGRATE_DATABASE_URL=…
SALSA_TEST_WRITER_DATABASE_URL=… cargo test -p model-gateway --test
ledger_postgres -- --ignored`. Never against the live stack.

## E3-06 evidence handoff

The exit note cites: the merged commit, the guard regression test,
one full gated run (all six ignored tests green), and the post-run
server check showing zero `salsa_model_gateway_*` databases remaining
— matching the remediation-candidate text at `escalations.md:182-185`.
The OPEN→FIXED flip stays with the ledger owner.

**Review outcome recorded: Approved** (architect merge review, per the
SALSA-3-08 gate precedent).
