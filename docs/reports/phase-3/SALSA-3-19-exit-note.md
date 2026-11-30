# SALSA-3-19 exit note — read-only operator dashboard

Builder exit note for ticket SALSA-3-19 (member 02, implementation).
Discovery report: `SALSA-3-19-discovery.md` (GO, architect-accepted);
this implementation realizes that report exactly — frozen `runs` DTO
surface consumed byte-identical, no changes to `crates/runs` or
`crates/salsa-cli`.

## What was built

A new workspace crate `crates/dashboard` (library + `dashboard` binary)
plus its compose service:

- **Server-rendered HTML** (askama 0.16.1 — the sole new dependency, per
  the discovery §5 decision; templates compile into the binary, so the
  runtime container needs no repository mount).
- **Consumes library DTOs only**: every database access goes through
  `runs::RunsStore` (`list` / `show` / `spend`). The crate contains no SQL;
  a source-scan tripwire test enforces that it stays that way.
- **Snapshot-by-construction** (discovery §3): each data page issues
  exactly one unfiltered `RunsStore::list` and derives the four
  queue-depth header counts *and* any filtered rows from that single
  vector. Pages with a paired second read (`show`, `spend`) are
  sequential, `list` first, and all-or-nothing: either read failing
  renders a generic 500 (database detail goes to stderr, never the page).
- **Read-only at the session level** (approved 3-20 precedent): the pool
  copies the alerter's `read_only_pool` — `factory_writer` credential with
  `default_transaction_read_only = on` — so PostgreSQL itself rejects any
  write. No mutation routes exist; every route registers GET only.
- **Boot order per SALSA-3-16 / E3-08**: parse env → build the
  multi-thread runtime → construct the lazy pool and store inside
  `runtime.enter()` → `block_on(serve)`. `/health` never touches state,
  so the service boots and goes healthy with the database down.
- **Environment**: `FACTORY_WRITER_DATABASE_URL` (required),
  `SALSA_DASHBOARD_BIND_ADDR` (default `127.0.0.1`),
  `SALSA_DASHBOARD_PORT` (default `8088`).
- **Compose service** `dashboard` + `infra/compose/Dockerfile.dashboard`
  (alerter image grammar; runtime adds `curl` for the healthcheck):
  host publication `127.0.0.1:8088:8088` (loopback-only), healthcheck
  `curl -sf http://127.0.0.1:8088/health` (2s/3s/30), `depends_on
  postgres: service_healthy`, `control-plane` network, no volumes.
  README gains a port-table row and an "Operator dashboard" section.

## Route table

| Method | Path | Behavior |
|---|---|---|
| GET | `/health` | Static 200 `ok`; DB-independent (compose healthcheck) |
| GET | `/` | Runs index; optional `?queue=` (four frozen spellings); unknown value → 400 *before* any DB access |
| GET | `/runs/{request_id}` | Per-run timeline + spend; non-UUID segment → 404 (adapter pre-validation per `runs::show`'s documented contract); unknown UUID → 404 |
| GET | `/spend` | Factory-wide spend roll-up (groups + grand total, library aggregates verbatim, `{:.2}` costs) |
| *(anything else)* | — | 404 unknown path; POST/PUT/PATCH/DELETE on known paths → 405; HEAD served by the GET handlers with empty body |

Row links are generated exclusively by askama's `|urlencode_strict`
filter; a unit test proves template encoding and axum `Path` decoding are
inverses for a hostile id (`weird/id?x=1 y#frag`), and that a UUID link
is the id verbatim.

## Test evidence (22 new tests, all passing)

**Unit / router (12, `src/lib.rs`, DB-free, never ignored)** — frozen
queue-spelling parser (exact four values); depth tally incl. the zero
case; order-preserving filtering; template percent-encoding + HTML
escaping of hostile values; UUID links verbatim; href→`Path` round-trip
through a real axum router; 405 for all four mutating methods × all four
paths; DB-independent `/health` + empty-body HEAD; 400 on invalid
`?queue=` with an unreachable pool (proves no DB touch); 404 for
non-UUID run ids offline; all-or-nothing generic 500s (no detail leaked)
for `/`, filtered `/`, `/runs/{uuid}`, `/spend` against an unreachable
pool; 404 unknown path.

**Boot (1, `tests/boot.rs`)** — the real compiled binary, `env_clear()`,
unreachable `FACTORY_WRITER_DATABASE_URL`: `/health` answers
`HTTP/1.1 200` (intake boot-regression pattern, child killed and reaped
on every exit path).

**Source guard (2, `tests/source_guard.rs`)** — production sources
(`src/`, `templates/`) contain no mutation-SQL fragments and no
`sqlx::query` call sites (labeled tripwire; the read-only *proof* is the
live-PostgreSQL test below).

**Gated PostgreSQL (7, `tests/dashboard_postgres.rs`, `#[ignore]`d per
the E3-06 disposable-database convention)** — harness copied from
`runs_postgres.rs` (factory-name guard, scratch DB per test, 4
migrations, `DROP … WITH (FORCE)` + zero-residue assert). The system
under test is the full router over the production `read_only_pool`.
Seeded universe: one terminal run (abandoned envelope with a stage +
two attribution rows), one in-flight run (intake only), one
awaiting-ratification run (pending envelope); escalated = 0 exercises
the zero-count case. Tests: index counts + rows from one snapshot with
library parity and most-recent-first order; filtered view keeps full
header counts (and empty-state page); detail parity with `show`
(sub-status, queue, stage event, library spend aggregate verbatim);
well-formed-but-absent UUID → 404; rendered index link followed through
the same router lands on the matching detail; and the read-only proof —
the same INSERT fails with `read-only transaction` on the dashboard's
pool and succeeds on the plain writer pool. Run against a throwaway
`postgres:16` container on `127.0.0.1:15990` (never the live stack);
container removed afterward: **7 passed, 0 failed**.

## DoD results (run from `crates/`)

- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — clean.
- `cargo test --workspace` — 88 suite results, all `ok`, 0 failures
  (dashboard contributes 12 + 1 + 2 ungated; DB-gated suites ignored by
  default per convention).
- `contracts/tests` ajv suite — 71 + 48 + 5 = **124 passed, 0 failed**
  (untouched).
- `docker compose config --quiet` — valid with the new service.
- `Cargo.lock` delta: additions only (askama, askama_derive,
  askama_macros, askama_parser, basic-toml, glob, dashboard) — no
  version changes to existing packages, matching the discovery §5
  impact assessment.

## Operator-owned remaining work

Static/source-level work is complete; the following needs the live
stack (not reachable from this build, by rule):

1. `docker compose build dashboard && docker compose up -d dashboard`
   (requires the real `.env`).
2. Browser verification against live data — `http://127.0.0.1:8088`:
   index + queue filters, drill-down into a real run, `/spend`
   (ticket AC1/AC5 operator half).
3. Confirm the service goes `healthy` and that stopping PostgreSQL
   leaves `/health` green while pages render the generic 500.

---

## Operator live acceptance (2026-11-30)

Deployed via `docker compose --profile dev build dashboard && up -d
dashboard`; container healthy. Verified against the live store at
`127.0.0.1:8088` (loopback-only):

- `/health` → 200 (DB-independent)
- `/` → runs index with same-instant queue-depth header
  (`awaiting-ratification: 1` — the genesis run), row link to detail
- `/runs/01a22e05-…` → full stage timeline of the genesis planning run
  (intake-classify through final critique go)
- `/spend` → ticket-grouped roll-up showing
  `SALSA-3-19-dashboard.md` at cost_usd=1.57
- `POST /` → 405 (no mutation surface)

W3 acceptance complete: all five tickets (3-17, 3-18, 3-19, 3-20,
3-21) merged, deployed, and live-verified.
