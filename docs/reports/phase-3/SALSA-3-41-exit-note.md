# SALSA-3-41 exit note — live stage heartbeat and operation timeline

**Ticket:** SALSA-3-41 — Live stage heartbeat and operation timeline on
the dashboard (operator incident 2026-12-03: 17+ frozen minutes while an
open stage completed 106 model calls). Completed on branch
`work/salsa-3-41`. Surface touched: `crates/dashboard/**` only.

## What landed

- `dashboard::heartbeat` (new module) — the attribution heartbeat read
  and its pure presentation. One SELECT-only batched query per page
  render over `model_gateway_attribution` (`WHERE request_id = ANY($1)`,
  `GROUP BY request_id, stage_id`): call count, summed `cost_usd`, most
  recent `model`, summed tokens (same aggregate, no extra read), and
  `MAX(recorded_at)` per stage attempt. Runs on the existing
  session-read-only pool; zero queries for an empty id set; never per
  run (AC2). The read set is exactly the rendered non-terminal runs
  under the page's own `?queue=` filter.
- Index page (AC1): every in-flight row renders a heartbeat under its
  progress cell — liveness badge with relative last-call age (reuses the
  SALSA-3-22 `relative_age` helper) plus `N calls · $X.XX` for the open
  stage (the newest attribution group — new calls can only land on the
  stage currently running). Terminal and awaiting/escalated rows render
  exactly as before.
- Detail page (AC1): the open stage renders a heartbeat line — `model …
  · N calls · $X.XX · N in / N out tokens` — for the run and for each
  inlined in-flight execution child.
- Stalled indicator (AC3): a pure function of `(now, last_activity)` in
  `heartbeat::classify` — `starting` (zero attribution rows, neutral
  badge), `active` (< 2 minutes, pass green), `stalled` (≥ 2 minutes,
  amber via the existing `verdict-hold` severity class). Threshold is
  the `STALLED_AFTER_SECONDS = 120` constant; boundary unit test pins
  1m59s → active, 2m00s → stalled.
- Operation timeline (AC4): the detail page renders durable
  `execution_operations` rows per stage (SALSA-3-22 timeline idiom) —
  stage name, attempt, outcome badge (verdict class, `completed`, or
  honest `in progress`), dispatch/completion relative ages with RFC 3339
  `title` instants. Runs without operation rows render no section at
  all; inlined children carry their own.
- Fingerprint materiality (AC5): the heartbeat signature
  (`state:calls:cost:last_recorded_at`) folds into the row fingerprint
  on the index, the detail page, and `/progress.json` identically, so a
  new attribution row repaints the live client; pure clock advance
  within one state does not. DB test asserts fingerprint inequality
  before/after a real attribution insert (and stability for an untouched
  terminal run).

## Tests

- 9 new unit tests in `heartbeat.rs` (classify boundaries, view
  formatting, amber stalled, signature materiality, SQL shape, empty-set
  no-query) and 7 in `lib.rs` (read set, index/detail rendering,
  starting, stalled, fingerprint, operations order, no-ops layout).
- 3 new gated scratch-DB tests in `tests/dashboard_postgres.rs`:
  batched heartbeat across two open runs + starting + terminal-untouched;
  AC5 fingerprint flip on insert; operation timeline from real
  `execution_operations` rows (migration applied in-test, the
  `runs_postgres.rs` idiom). Full gated suite 12/12 green against a
  disposable scratch database.

## AC6 — frozen surface

Routes, query params, status codes, `/health` DB-independence, the
read-only pool, and the single `<script>` budget are unchanged; all
existing dashboard tests pass unmodified. Construction-site changes
only, called out per the AC:

- `DashboardState::new` now takes the `PgPool` directly (it builds the
  `RunsStore` internally and keeps the same pool for the heartbeat
  read). Three construction lines updated: `src/main.rs`, the
  `offline_router` unit-test helper, and the scratch-harness
  `dashboard_router` helper. No behavioral change.
- No existing test assertion was weakened or rewritten; no new
  dependencies; no new `<script>`.

## Known residue (outside this ticket's surface)

`cargo test --workspace` at the base commit a86d01c already fails in
`model-gateway::routing::tests::shipped_table_carries_the_ratified_budget_defaults`:
a86d01c raised the execution budget default in `config/routing.v2.toml`
from 15 to 30 without updating that assertion. Pre-existing on main,
untouched here (outside `crates/dashboard/**`); needs a one-line fix in
its own change.
