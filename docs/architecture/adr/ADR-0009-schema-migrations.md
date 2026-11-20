# ADR-0009: Schema migration mechanism (`salsa migrate`)

**Status:** Accepted · **Date:** 2026-11-20 (operator-directed per escalation
E2-09; file created under explicit operator T3 authorization —
`docs/architecture/adr/*` is locked) · **Amended:** 2026-11-20 per
escalation E2-10 (operator T3 approval): selected-identity baseline and
session-scoped locking replace the original baseline-all and
transaction-scoped-lock wording, both of which the critique gate proved
defective · **Owner:** Mario Guerra
**Corpus traceability:** SF-1-05 store conventions (per-crate migration
layout, role split), ADR-0007 grant discipline, E2-09 (plan-authority
escalation).

## Context

Three facts converged into a governance defect:

- The factory has production migrations today (`crates/evidence/migrations/
  0001_evidence_store.sql`, `crates/model-gateway/migrations/
  0001_model_attribution.sql`) that were applied to the dev database **by
  hand** with ad-hoc `psql -f`. `infra/compose/README.md` calls
  `factory_migrate` "the future DDL role"; `postgres-init` creates roles
  only. No migration runner exists anywhere.
- The SALSA-2-03 ticket asserted its migration would be applied "via the
  existing migration flow" — a false premise. Forced by the critique gate to
  make that executable, the planning stage **invented** a mechanism (a
  one-shot Compose service, a shell entrypoint, a hand-rolled registry
  table) inside a T2 implementation plan. The design was competent; the
  decision level was wrong. Cross-cutting infrastructure must be decided in
  an ADR that binds future work, not improvised per-ticket (E2-09).
- Multiple upcoming tickets add migrations. Without a binding mechanism,
  every plan re-decides application mechanics.

## Decision

Schema migrations are applied by a **`salsa migrate` subcommand** of the
existing operator CLI — Rust, connecting as `factory_migrate`.

- **Layout unchanged.** Migration files stay per-crate:
  `crates/<crate>/migrations/NNNN_<name>.sql` (SF-1-05 convention).
- **Embedded registry.** The CLI owns the single ordered registry of all
  factory migrations: identity `<crate>/<filename>` plus `include_str!`
  content. A workspace test asserts every `crates/*/migrations/*.sql` file
  appears in the registry — an unregistered migration is a failing test,
  not silent drift.
- **State table.** `factory_schema_migrations(identity TEXT PRIMARY KEY,
  sha256 TEXT NOT NULL, applied_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  applied_by TEXT NOT NULL)` — created by the runner itself
  (`CREATE TABLE IF NOT EXISTS`), owned by `factory_migrate`; runtime roles
  receive no grants on it.
- **Execution.** The runner opens **one dedicated connection**, acquires a
  **session-scoped** advisory lock (`pg_advisory_lock`) on a fixed key, and
  performs *all* work — drift checks, baseline inserts, and per-migration
  transactions — through that connection, in registry order. Each unapplied
  migration and its registry row commit **in one transaction**. The lock is
  released on completion; a crashed runner releases it automatically when
  the connection drops. (A transaction-scoped lock is wrong here: it ends
  with its acquiring transaction and would protect none of the subsequent
  per-migration transactions — E2-10.) Re-running is a no-op.
- **Immutability, fail-closed.** If an applied identity's recorded `sha256`
  differs from the registry content, the runner errors and applies nothing.
  Applied migrations are immutable; corrections are new files.
- **Baseline (selected identities only).** `salsa migrate --baseline
  <identity>...` records the **explicitly named** registered identities as
  applied **without executing them** — the one-time adoption path for the
  hand-migrated dev database (Flyway's `baselineVersion` pattern: baseline
  up to a point, never everything). Already-present schema state is
  established by **operator assertion**, not schema probing: the operator
  names exactly the migrations already applied by hand, and `applied_by`
  records that principal. The runner refuses unknown identities and
  identities already recorded. A baseline-all mode does not exist: the
  registry may already contain migrations that have never run (E2-10), so
  blanket baselining would mark them applied while their objects are
  absent.
- **Connection.** `FACTORY_MIGRATE_DATABASE_URL`, never the writer role.
  The writer role lacks DDL, so misuse fails closed at the grant layer.
- **Invocation surface.** Operator host CLI in dev. A Compose one-shot
  wrapper service (the `verify-chain` precedent) may be added later without
  a new ADR, provided it *wraps* `salsa migrate` and never reimplements its
  logic.
- **First implementation:** SALSA-2-03 (amended per E2-09), including
  baseline support and registration of the two existing migrations.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| `sqlx::migrate!` | Rejected | One fixed `_sqlx_migrations` table per database versus per-crate migration sources → version-ordering collisions, or abandoning the SF-1-05 per-crate layout; identity and hash semantics would not be ours to pin. |
| Compose one-shot + shell entrypoint (the plan-invented design) | Rejected | Locking, hashing, and registry logic in bespoke shell is untestable by `cargo test` and outside the factory's typed discipline. Compose may wrap the CLI verb; it must not own the logic. |
| Manual `psql` runbook (status quo) | Rejected | Unauditable and unrepeatable — the gap that produced E2-09. |
| External tool (Flyway, Liquibase, `refinery`) | Rejected | A new dependency and runtime for ~100 lines of logic; the CLI already has every primitive (`sqlx`, `sha2`, `clap`). |

## Consequences

- Positive: one audited, test-covered application path; migration history is
  queryable in the database; tickets and plans cite ADR-0009 instead of
  deciding application mechanics; the registry test makes "migration exists
  but is never applied" unrepresentable.
- Negative: migrating requires a built CLI (acceptable — the CLI is already
  the operator surface: `verify-chain`, `approve`, `check`); `--baseline`
  trusts the operator's claim that the database matches the registered
  migrations, by design, and records who claimed it.
