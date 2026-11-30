# SALSA-3-11-01 — Downstream observability discovery (test-seam gate)

Read-only verification that a deterministic, existing-convention test
harness can submit a malformed plan request through the **production
intake admission path** and **directly** inspect the absence of
spend-ledger, model-attribution, and planning evidence/effect writes.
Addendum to `docs/reports/phase-3/SALSA-3-11-discovery.md`; all
citations are against this worktree (base `4cdfe25`). No source,
manifest, contract, migration, or locked file was modified.

## 1. The admission harness (reaches intake, not a facsimile)

- Production seam: `IntakeState::submit` via the real `router()` —
  `crates/intake/src/lib.rs:290`, `crates/intake/src/lib.rs:520-527`.
  The existing test harness drives exactly this router with
  `tower::ServiceExt::oneshot` (`crates/intake/src/lib.rs:1040-1057`),
  a real temp git fixture repository
  (`crates/intake/src/lib.rs:950-988`), and injectable store/initiator
  via `state_with_parts` (`crates/intake/src/lib.rs:1015-1028`).
- Dispatch observable: the mock Restate ingress captures every
  `(workflow key, send body)` into a shared sink —
  `crates/intake/src/lib.rs:1195-1217`; an empty sink is a direct
  zero-dispatch observation, and the `IntakeStore` invocation query
  (`crates/intake/src/store.rs:159`) is its durable twin.
- Correlation key: the envelope `id` (UUIDv7) is the request id
  propagated to every observable: intake records
  (`request_id`, `crates/intake/src/store.rs:96-114`), attribution rows
  (`model_gateway_attribution.request_id`,
  `crates/model-gateway/migrations/0001_model_attribution.sql:3`), and
  evidence records (`evidence_records.request_id`,
  `crates/evidence/migrations/0001_evidence_store.sql:14`). The daily
  spend ledger is keyed by UTC day, not request id
  (`crates/model-gateway/migrations/0002_daily_spend_ledger.sql:7-12`);
  per-request correlation is achieved by database isolation (§2).

## 2. Direct store observables (actual applicable stores)

The authoritative downstream stores are Postgres tables in the one
factory database (`crates/orchestration/src/lib.rs:296-321` wires
`PostgresAttributionStore` and `PostgresDailySpendLedger`;
`crates/evidence/src/lib.rs:139-145` wires `EvidenceStore`). The
repository's normative deterministic way to test against them is the
disposable scratch-database convention (E3-06/E3-07):
`crates/intake/tests/postgres.rs:36-95` creates a uniquely named
database owned by `factory_migrate`, applies migrations by
`include_str!`, queries as `factory_writer`, and drops the database
afterwards — zero residue, never the live `factory` database
(`crates/model-gateway/tests/ledger_postgres.rs:29-66` adds the
ungated factory-name guard this harness also adopts). All tests are
`#[ignore]`-gated on `SALSA_TEST_ADMIN_DATABASE_URL`,
`SALSA_TEST_MIGRATE_DATABASE_URL`, `SALSA_TEST_WRITER_DATABASE_URL`
(`crates/README.md`).

Direct zero-entry queries for a refused request id, all verified to
exist and be readable by `factory_writer`:

| Observable | Store/table | Direct query | Grant |
|---|---|---|---|
| Intake record | `intake_records` | `IntakeStore::find_record` → `None` (`crates/intake/src/store.rs:96`) | `crates/intake/migrations/0001_intake_records.sql` |
| Invocation correlation | `intake_dispatches` | `IntakeStore::find_invocation` → `None` (`crates/intake/src/store.rs:159`) | same migration |
| Model attribution | `model_gateway_attribution` | `SELECT count(*) … WHERE request_id = $1` (precedent: `crates/salsa-cli/src/plan.rs:283-289`) | `0001_model_attribution.sql:25-27` (`SELECT` to `factory_writer`) |
| Spend reservation/charge | `model_gateway_daily_spend` | `SELECT count(*)` over the whole table — zero rows in an isolated scratch database proves no reservation and no charge (the table is day-keyed; isolation supplies the correlation) | `0002_daily_spend_ledger.sql:14-17` (`SELECT` to `factory_writer`) |
| Planning evidence | `evidence_records` | `SELECT count(*) … WHERE request_id = $1::uuid` (shape: `crates/evidence/src/lib.rs:415-436`) | `0001_evidence_store.sql:35-36` (`SELECT` to `factory_writer`) |

In-memory/unit-level substitutes also exist and are the applicable
stores for non-DB tests: `MemoryStore`
(`crates/intake/src/store.rs:57-79`), the mock-ingress dispatch sink
(§1), and — for the gateway itself — `InMemoryDailySpendLedger::today()`
(`crates/model-gateway/src/ledger.rs:175-180`). The gateway and ledger
are, however, structurally unreachable from intake: they are
constructed only inside stage execution after a Restate dispatch
(`crates/orchestration/src/lib.rs:272-321`), so the deterministic
in-process proof of "no spend, no model call" is the combination of
(a) the refusal returning before `initiate_workflow`
(`crates/intake/src/lib.rs:365-367`), (b) the empty dispatch sink, and
(c) the scratch-database zero-row queries above — not architectural
inference alone.

## 3. Fixture setup, isolation, teardown

- Git fixture: `fixture_repository()` already commits arbitrary files
  into a unique temp repository (`crates/intake/src/lib.rs:950-988`);
  the malformed/conforming ticket fixtures are additional committed
  files in the same repository (same `run_git` helper, `:989-1004`).
  Teardown: `std::fs::remove_dir_all` as in every existing test.
- Database isolation: one scratch database per test, unique name from
  pid + nanos + counter (`crates/intake/tests/postgres.rs:37-46`),
  dropped `WITH (FORCE)` afterwards (`:85-93`). Migrations applied:
  intake `0001_intake_records.sql`, model-gateway
  `0001_model_attribution.sql` + `0002_daily_spend_ledger.sql`,
  evidence `0001_evidence_store.sql` — all by `include_str!` relative
  path, no manifest change (the migration files are read, not altered).
- No external service: the mock ingress is an in-process axum server
  on an ephemeral loopback port (`crates/intake/src/lib.rs:1195-1217`);
  Postgres is the sanctioned disposable scratch instance only.

## 4. Test commands

- In-memory coverage: `cargo test -p intake` (runs on every
  workspace test run).
- Direct-store coverage:
  `cargo test -p intake --test lint_refusal_postgres -- --ignored`
  with the three `SALSA_TEST_*_DATABASE_URL` variables set
  (`crates/README.md` convention; same gating as
  `crates/intake/tests/postgres.rs:110-111`).

## 5. Host location for the assertions

- Unit/admission tests: the existing `#[cfg(test)]` module in
  `crates/intake/src/lib.rs` (not locked).
- Direct-store integration test: a **new** file
  `crates/intake/tests/lint_refusal_postgres.rs` (not locked; the
  existing `crates/intake/tests/postgres.rs` is store-level only and
  does not exercise the router, so a new sibling file is required).
  All crates it needs — `axum`, `tower`, `tokio`, `sqlx`,
  `serde_json`, `contracts` — are already intake dependencies or
  dev-dependencies (`crates/intake/Cargo.toml:12-28`); **no manifest
  change is needed**.
- CLI parity test: `crates/salsa-cli/tests/` alongside
  `ticket_lint_cli.rs` (not locked).

## 6. Constraint check

- No dependency, feature, schema, migration, or locked-file change is
  required for any of the above (§2, §5; locked globs audited in
  `docs/reports/phase-3/SALSA-3-11-discovery.md` §8).
- One conditional item from the implementation plan cannot be covered:
  there is no deterministically injectable **Git operational failure**
  seam after successful `pin_targets` (git subprocesses are invoked
  directly, `crates/intake/src/lib.rs:823`; no injection point
  exists). The plan makes this coverage explicitly conditional
  ("only if the repository already exposes such a seam"), so it is
  omitted, not escalated. Non-blob fixtures (a committed directory
  path) ARE constructible with the existing harness and are covered.

**Gate verdict:** every required observable has a direct deterministic
query under existing conventions; implementation may proceed.
