# SALSA-3-17 Exit Note — Runs read model and `salsa runs` index

Delivered: the reusable read-only `runs` library crate (`crates/runs`) and
the thin `salsa runs` CLI adapter (`crates/salsa-cli/src/runs.rs`), per the
frozen SALSA-3-17-02 delta-verification report
(`docs/reports/phase-3/SALSA-3-17-implementation-delta.md`). SALSA-3-18/19/20
consume `runs::RunsStore::list` directly — the CLI adds no classification
logic of its own.

## 1. Queue derivation rules

The run universe is every request id in `evidence_records` or
`intake_records` (UNION). Each run is classified by its **latest** evidence
record (highest `seq`) through a closed decision table, first match wins;
every run lands in exactly one queue and a malformed envelope never panics,
never disappears, and never fails the whole listing:

| # | Condition on the run | Queue | Sub-status | Source |
|---|---|---|---|---|
| 1 | Intake row exists, zero evidence records | `in-flight` | `planning` | §7 Amendment E3 |
| 2 | Latest envelope fails `evidence::validate_declared` | `escalated` | `unreadable` | ticket §5 |
| 3 | `outcome.status = escalated` with diagnosis | `escalated` | `outcome.escalation.gate` verbatim | ticket §5 |
| 4 | `outcome.status = escalated`, no diagnosis (v0 validator gap) | `escalated` | `unknown` | delta §6 defensive row |
| 5 | `outcome.status = abandoned` | `terminal` | `abandoned` | ticket §5 |
| 6 | `outcome.status = rejected` | `terminal` | `rejected` | ticket §5 |
| 7 | `pending` + non-empty `consumptions` (v2 narration) | `in-flight` | `execution-dispatched` | ticket §5 |
| 8 | `pending` otherwise | `awaiting-ratification` | `converged` | ticket §5 |
| 9 | `accepted` + `outcome.disposition` present (v2) | `in-flight` | `resolution-accepted` | §7 Amendment E2 |
| 10 | `accepted` + `request_type = execute` | `terminal` | `completed` | ticket §5 |
| 11 | `accepted` otherwise (ratification grant) | `in-flight` | `ratified` | §7 Amendment E2 |

Metadata fallbacks: `workflow_type` = envelope `request_type` (v0 ⇒ `plan`;
unreadable or intake-only ⇒ `unknown`); `risk_tier` = envelope
`policy.risk_tier` → `intake_records.risk_tier` → `unknown`. Approvals-ledger
rows are loaded in **one** batched query (`request_id = ANY($1::uuid[])`)
and fed to classification as grant corroboration only — no queue verdict
depends on approvals state at this schema generation.

Ordering is deterministic and produced by SQL: most recent activity first
(`COALESCE(max(evidence.inserted_at), intake.admitted_at)` descending), then
`request_id` ascending as the tie-break. Consumers never re-sort.

## 2. Ticket-path compatibility behavior

`ticket_path` comes **only** from `intake_records.declared_ticket_path` —
never derived from pins, target refs, artifacts, or filenames. The column
does not exist at this schema generation; a capability probe
(`pg_catalog.pg_attribute` via `to_regclass`) runs once per `list()` call
(never cached across calls), selecting between two fixed query variants:

- column absent (today): projection `NULL::text AS ticket_path` — the
  absent-column variant never names the column; every run renders
  `ticket_path=unknown`;
- column present (a later ticket's migration): projection
  `i.declared_ticket_path AS ticket_path`; a non-empty declared value passes
  through verbatim; NULL, empty, or no intake row ⇒ `unknown`.

The same binary therefore works unchanged against both schema generations;
a gated test proves the transition (including the same store instance
observing the column appear between two calls).

## 3. Command usage

```text
salsa runs                        # every run, one key=value line each
salsa runs --queue <QUEUE>        # in-flight | awaiting-ratification | escalated | terminal
salsa runs --json                 # compact JSON array, one line, frozen key order
salsa runs --queue escalated --json
```

- Reads `FACTORY_WRITER_DATABASE_URL`; when unset:
  `runs failed: FACTORY_WRITER_DATABASE_URL is not set` on stderr, exit 1.
- Invalid `--queue` values are a clap usage error, exit 2.
- Empty index: plain prints nothing, `--json` prints `[]`; both exit 0.
- `--json` emits exactly one line plus one trailing newline and no
  diagnostics on stdout. JSON key order is frozen: `request_id`,
  `workflow_type`, `ticket_path`, `risk_tier`, `queue`, `sub_status`,
  `first_activity_at`, `last_activity_at`, `evidence_record_count`
  (RFC 3339 UTC timestamps).

## 4. Operator-safe output (sanitized equivalent)

The agent executing this ticket is barred from touching the live factory
database, so per the plan's "approved sanitized equivalent" clause the
output below is the real `salsa` binary's byte-exact stdout against a
disposable scratch database (postgres:16, SALSA_TEST_* convention) seeded
with one admitted-not-yet-planned run and one converged plan — captured and
pinned by the gated end-to-end test
(`crates/salsa-cli/tests/runs_cli.rs::runs_renders_plain_json_filtered_and_empty_outputs`):

```text
$ salsa runs
request_id=019b0000-0000-7000-8000-000000000002 workflow_type=plan ticket_path=unknown risk_tier=T2 queue=awaiting-ratification sub_status=converged first_activity_at=2025-12-29T07:20:12.245123Z last_activity_at=2025-12-29T07:20:12.245123Z evidence_record_count=1
request_id=019b0000-0000-7000-8000-000000000001 workflow_type=unknown ticket_path=unknown risk_tier=T1 queue=in-flight sub_status=planning first_activity_at=2025-12-29T07:20:00Z last_activity_at=2025-12-29T07:20:00Z evidence_record_count=0

$ salsa runs --json
[{"request_id":"019b0000-0000-7000-8000-000000000002","workflow_type":"plan","ticket_path":"unknown","risk_tier":"T2","queue":"awaiting-ratification","sub_status":"converged","first_activity_at":"2025-12-29T07:20:12.245123Z","last_activity_at":"2025-12-29T07:20:12.245123Z","evidence_record_count":1},{"request_id":"019b0000-0000-7000-8000-000000000001","workflow_type":"unknown","ticket_path":"unknown","risk_tier":"T1","queue":"in-flight","sub_status":"planning","first_activity_at":"2025-12-29T07:20:00Z","last_activity_at":"2025-12-29T07:20:00Z","evidence_record_count":0}]
```

## 5. Gate results

From `crates/` at the single SALSA-3-17 commit:

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — all suites green (gated DB suites ignored by
  default per the disposable-database convention); new coverage: 23 `runs`
  unit tests (full decision table incl. E1/E2/E3, frozen spellings, frozen
  JSON shape, SQL read-only source guard), 4 `salsa-cli` runs unit tests
  (QueueArg mapping/spellings, plain line, frozen JSON bytes).
- Gated disposable-PostgreSQL suites (throwaway postgres:16 container,
  `SALSA_TEST_*_DATABASE_URL`, dropped with zero residue): `runs`
  `runs_postgres` 5/5 passed (full decision table against real rows,
  deterministic ordering with tie-break, max(seq) selection, unreadable
  record, batched approvals, both `declared_ticket_path` schema
  generations); `salsa-cli` `runs_cli` 4/4 passed (byte-exact plain/JSON
  contracts, queue filter, empty outputs, usage/env failure modes).
- `contracts/tests` `npm test` (ajv suite) — green (no contract changed).

Read-only guarantee: every production SQL statement in the touch-set is a
`SELECT`; an ungated regression test extracts all string literals from the
production sources of `crates/runs` and the CLI adapter and fails on any
statement-leading write verb.
