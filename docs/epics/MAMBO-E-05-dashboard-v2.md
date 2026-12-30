# MAMBO-E-05 — Dashboard v2 Control Plane Epic

**Status: PROPOSED / NOT AUTHORIZED FOR DISPATCH**

## Purpose

Upgrade the MAMBO read-only operator dashboard (`crates/dashboard`) and its upstream orchestration metadata producers (`crates/orchestration`) so operators can self-serve live pipeline status, watch parallel agent containers stream in real time, inspect post-mortem stage transcripts (including a full-screen log reader), and trust every counter, spend figure, and duration on screen.

The locked design and data contract authority is `docs/design/dashboard-v2-spec.md`.

## Scope and deliverables

Permitted target paths for this epic are strictly bounded to:

- `crates/orchestration/src/workflow.rs`
- `crates/orchestration/src/decomposition.rs`
- `crates/orchestration/src/program.rs`
- `crates/dashboard/src/api.rs`
- `crates/dashboard/src/transcript.rs`
- `crates/dashboard/src/lib.rs`
- `crates/dashboard/templates/workbench.html`
- `crates/dashboard/assets/workbench.css`
- `crates/dashboard/assets/workbench.js`
- `crates/dashboard/assets/js/**`
- `crates/dashboard/tests/source_guard.rs`
- `crates/dashboard/tests/dashboard_postgres.rs`
- `crates/dashboard/tests/fidelity.rs`
- `infra/compose/docker-compose.yml`

No locked files (`.lockedfiles`, `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`, `.agent/workflows/*`, `.github/workflows/*`, `infra/plane-b/*`, `AGENTS.md`) may be modified. Zero new Cargo dependencies, zero Node/bundler toolchains, zero Docker socket mounts, and zero database schema migrations are permitted.

## Architecture and DAG structure

To keep every member ticket within a single execution container's turn and context ceiling, planning MUST decompose this epic into **three cleanly scoped tickets** along crate and layer boundaries:

1. **Ticket 1 — Orchestration producer timestamps & one-line summaries (`crates/orchestration/` only, independent):**
   - Update `pub(crate) fn record(...)` (`crates/orchestration/src/workflow.rs`) to accept `(started_at: DateTime<Utc>, ended_at: DateTime<Utc>)` instead of a single `now`, storing truthful start/end timestamps on `StageRecord`.
   - Capture `let started_at = Utc::now();` before invoking each stage across every production caller (`workflow.rs`, `decomposition.rs`, `program.rs`) and dispatch-timeout failure builder, passing `(started_at, Utc::now())`.
   - Update `DECOMPOSITION OUTPUT CONTRACT` in `crates/orchestration/src/decomposition.rs` to instruct generated tickets to include a single-line `**Summary:** <one concise plain-English sentence, at most 120 characters>` immediately after `**Spec basis:**` (compatible with frozen `TKT001`–`TKT005` in `crates/contracts/src/ticket_lint.rs` with zero changes to `ticket_lint.rs` or schemas).
   - Covered by orchestration unit tests verifying non-zero elapsed durations and `**Summary:**` prompt presence.

2. **Ticket 2 — Dashboard v2 read-only data contract & live `?after_seq=` transcript API (`crates/dashboard/src/{api,transcript,lib}.rs`, `tests/{source_guard,dashboard_postgres}.rs`, `infra/compose/docker-compose.yml` — parallel-ready with Ticket 1):**
   - Preserve `default_transaction_read_only = on`, zero mutation SQL, zero `/api/v2/*` route sprawl, zero Docker socket mounts, and zero new Cargo dependencies.
   - **Liveness & orphan classification:** Keep `RunsStore::list` + `stage_ops` + `heartbeats`. Compute `last_signal = max(op.dispatched_at, newest_beat.map(|b| b.last_recorded_at))` so zero-call `Starting` stages stay live. Treat an unclosed stage as live only while `(now - last_signal) <= orphan_threshold_secs`, defaulting to `5400` seconds (90 minutes, derived: strictly above the `4500`-second stage ceiling in `crates/dashboard/src/progress.rs`), overridable via `MAMBO_DASHBOARD_ORPHAN_SECONDS`. Classify older unclosed stages as `orphaned` and exclude them from `running_now`, `active_lanes`, and `counts.active`.
   - **Terminal-only supersession & 1:1 counters:** Mark older `escalated` / `abandoned` runs `superseded: true` only when a newer run for the exact same `ticket_path` reaches terminal success (`merged` or `completed`) — never while a retry is merely `in_flight`. Exclude `superseded` runs from `needs_move`, deduplicate the default view to the latest attempt per ticket/epic with `prior_attempts: usize`, and compute `counts.running_now`, `counts.needs_move`, and `counts.paused` directly from their serialized arrays.
   - **Daily spend & ceiling (UTC midnight safe):** Capability-gate on `model_gateway_daily_spend` and query `COALESCE(SUM(attributed_usd), 0)::float8` and `COALESCE(SUM(reserved_usd), 0)::float8` for `day = (NOW() AT TIME ZONE 'UTC')::date`. Expose `spend.today_attributed_usd`, `spend.today_reserved_usd`, `spend.all_time_usd`, and `spend.daily_ceiling_usd: Option<f64>`. Add `MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}` to `dashboard` in `infra/compose/docker-compose.yml` and parse `[daily_ceiling]` → `usd` with a zero-dependency stdlib reader from `${MAMBO_DASHBOARD_CONFIG_ROOT}/<routing-path>`, treating unset/blank env values as `config/routing.v2.toml` and returning `None` if absent/unreadable.
   - **Container-safe `ticket_summary` & historical duration fallback:** Never read `docs/tickets/` or `docs/epics/` from container disk. Populate `ticket_summary: Option<String>` (single line, at most `140` characters, operator-stated) strictly from CAS or ratified program manifest in priority order: (1) `**Summary:**` line → (2) H1 `# <ID> — <title>` suffix (or manifest `title`) → (3) first non-boilerplate sentence of `## 1. Why` → `None`. Strip raw prompt boilerplate (`"Produce a Product Requirements Document for epic..."`). For historical stages where `ended_at == started_at`, compute the inter-stage delta when `> 0s` or emit `duration: null`.
   - **Incremental cursor transcript tailing & deterministic container identity:** Extend `GET /api/runs/{request_id}/transcript/{stage_id}.json` to accept optional `?after_seq=<i64>` (`WHERE seq > $3 ORDER BY seq ASC LIMIT 200`), returning `next_seq`, `runtime` (`"engine"` for planning stages vs `"sandbox"` for execution stages), deterministic `container_name` (`mambo-plane-a-{request_id}-{stage_id}` vs `mambo-engine (model-gateway)` matching `crates/sandbox/src/names.rs`), `proxy_container_name`, and pre-classified display `lines` (`seq`, `kind`, `text`) alongside raw `chunks`. Expose `stage_id`, `runtime`, `container_name`, `proxy_container_name`, and `latest_activity` on `RunningNowDto`.
   - **Scope & bounded pagination:** Support `?scope=recent|all&limit=50&offset=0` on `/api/overview` (`scope=recent` default 24-hour window; `scope=all` bounded with `limit` default `50`, max `200`, `total_matching`, `has_more`).

3. **Ticket 3 — Dashboard v2 Blue Note Cleanroom modular ES UI (`crates/dashboard/templates/workbench.html`, `assets/workbench.css`, `assets/workbench.js`, `assets/js/**`, `src/lib.rs`, `tests/fidelity.rs` — depends on Ticket 2):**
   - Split `workbench.js` into focused zero-build browser ES modules under `crates/dashboard/assets/js/{api,format,components,dag,containers,detail,app}.js` served via `include_str!` GET routes in `crates/dashboard/src/lib.rs`, with `<script type="module" src="/assets/workbench.js"></script>`.
   - Apply the Blue Note Cleanroom design tokens matching `site/app/globals.css`: `#0C0E11` obsidian canvas, `#07080A` deep terminal, `#13171E` slate cards, `#1A202A` hover, `#262C36` steel borders, `#F4F1EA` warm cream ink, `#8B949E` muted ink, `#10B981` emerald (merged/verified only), `#F59E0B` amber (active/running/primary CTA), `#E11D48` vermilion (blocked/escalated only), self-hosted `Space Grotesk`, `Inter`, `JetBrains Mono` (`tabular-nums`), `-1.6deg` tilt on the `MAMBO` brand stamp only.
   - **Quiet topbar (`54px`):** Tilted `MAMBO` stamp + breadcrumb (`Control Plane / Program / Ticket`) on left; quiet status string (`● N running · $X.XX / $Y.YY today` or `Idle`) + 3-tab switcher (`Overview` | `Containers (N)` | `History`) on right. Poll every `5` seconds on overview and `2` seconds on active `?after_seq=N` tails; pause when `document.visibilityState !== 'visible'`.
   - **Calm 3-Band Overview (NO 4-card KPI strip, NO fixed bottom shortcut bar, NO duplicate rows, NO internal jargon):**
     1. **Needs your move** (top, hidden when `0`): calm dark card with `3px` vermilion left rail, Ticket ID, plain-English blocker, `ticket_summary`, ghost `Inspect`, and the single solid amber primary CTA (`Copy CLI` with toast feedback).
     2. **Running now:** calm clickable card with `3px` amber left rail and `Watch live containers →` link on the header (zero competing primary buttons). Shows pulsing dot, Ticket ID, slice/stage, elapsed + spend, `ticket_summary`, inline stage progression, and one `latest_activity` line. Collapses to a single muted line (`No active executions right now`) when empty.
     3. **Recent work / All history:** excludes items already displayed in `Running now`. Inline header holds filter tabs (`All`, `Merged`, `Blocked`, `Paused (N)`) and compact search input (`/`). Clean 4-column rows render `ticket_summary` directly beneath each Ticket/Epic ID.
   - **Live Containers view (`Containers`):** 2-column side-by-side grid of active container cards (1-column when 1 active; calm idle line when 0 active), global **Clean / Raw JSONL** and **Following tail / Paused** toggles, deterministic `container_name` + proxy tooltip, surgical incremental DOM append from `?after_seq=N` (no full re-render flicker), **`Expand ⤢`** button, and a compact **Recent post-mortem transcripts** list underneath.
   - **Program DAG view:** Pixel-aligned SVG bezier DAG canvas where edges snap cleanly to node left/right center ports, single-line `member_id` and footer (`white-space: nowrap`), and clicking any node opens that node's Full-Width Ticket Detail.
   - **Full-Width 2-Column Ticket Detail (NO narrow slide-over side drawer):** Left column renders Planned Slices in a fixed 4-column CSS Grid with safe DOM `<code>` nodes for inline backticks (zero `innerHTML`) plus a clickable **Stage Timeline** (real durations or `—`, proportional bars, proper singular/plural `1 call` / `N calls`, zero emojis). Right sticky column renders the selected stage's **Stage Log** (`container_name` or `mambo-engine (model-gateway)`, **Clean / Raw**, **`Expand ⤢`**, live `?after_seq=N` tailing if open, or a calm preserved-summary notice when chunks are absent) plus **Run Provenance**.
   - **Full-Screen Log Reader (`Expand ⤢`):** Native `<dialog class="console-modal" closedby="any">` (`min(1480px, 96vw) × 92dvh`, `display: flex; flex-direction: column` on `[open]`, `overscroll-behavior: contain`, light-dismiss `pointerdown`/`pointerup` fallback) with live **Filter lines...** search, **Clean / Raw JSONL**, **Following / Paused**, **Copy log**, and **`Esc`** close.
   - Update `crates/dashboard/tests/fidelity.rs` to verify `/assets/workbench.js` and every `/assets/js/*.js` route (HTTP 200, GET-only compliance, zero `POST`/`PUT`/`PATCH`/`DELETE`, zero `innerHTML` in API-driven renderers, updated mount/copy assertions).

## Critical product statements

- **P0-01 — Truthful stage durations & ticket summaries:** `workflow::record` and all production callers record real `(started_at, ended_at)` durations, and `decomposition.rs` instructs generated tickets to carry `**Summary:**`.
- **P0-02 — Truthful liveness, supersession & counters:** Unclosed stages older than 90m (`5400s`) are classified `orphaned` and excluded from `running_now`; supersession happens only on terminal success (`merged`/`completed`); all counts match their serialized arrays 1:1.
- **P0-03 — Safe daily spend & CAS-only summaries:** Daily spend queries `model_gateway_daily_spend` safely across UTC midnight rollover, reads `[daily_ceiling]` from mounted `config/` with zero new dependencies, and extracts `ticket_summary` strictly from CAS (never container-absent disk files).
- **P0-04 — Live incremental container streaming without Docker socket:** `?after_seq=N` on `/api/runs/{id}/transcript/{stage_id}.json` returns bounded chronological chunks, pre-classified display lines, and deterministic `container_name` / `runtime` metadata while keeping `crates/dashboard` 100% read-only.
- **P0-05 — Calm 3-band Blue Note Cleanroom UI:** Overview removes duplicate KPI cards and competing primary buttons, deduplicates Running Now from Recent Work, and displays `ticket_summary` beneath every ticket ID.
- **P0-06 — Multi-container live view, full-width detail & full-screen reader:** Operators can watch parallel containers stream side-by-side, inspect any ticket in a full-width 2-column layout (no side drawer) with clickable stage logs, and expand any live or post-mortem log to a full-viewport `<dialog>` reader with live line filtering.

## Invariants

- **INV-01:** `crates/dashboard` remains strictly read-only (`default_transaction_read_only = on`, zero mutation SQL in `source_guard.rs`, zero `POST`/`PUT`/`PATCH`/`DELETE` handlers or client fetches in `fidelity.rs`, zero Docker socket mount).
- **INV-02:** Zero new Cargo dependencies, zero Node/CSS-framework build steps, zero `/api/v2/*` route sprawl, and zero modifications to `.lockedfiles`.
- **INV-03:** Zero-call `HeartbeatState::Starting` stages and valid `75m` stages remain live; only stages exceeding the configurable `5400s` orphan threshold are classified `orphaned`.
- **INV-04:** Older escalated/abandoned runs are marked `superseded` only when a newer run for the exact same `ticket_path` reaches terminal success (`merged`/`completed`), never while a retry is in flight.
- **INV-05:** All client-rendered API text and inline `` `code` `` formatting use safe DOM APIs (`createElement` + `textContent`, zero `innerHTML`).

## Dependency policy

Zero new Cargo, npm, or runtime dependencies. Reuse existing workspace crates and stdlib only.

## Acceptance criteria and traceability

- **AC-01 [P0-01, INV-02]:** `workflow::record` and all production callers plus dispatch-timeout builders record real `(started_at, ended_at)` timestamps; orchestration tests verify non-zero elapsed durations.
- **AC-02 [P0-01, INV-02]:** `DECOMPOSITION OUTPUT CONTRACT` in `crates/orchestration/src/decomposition.rs` requires `**Summary:**` after `**Spec basis:**` and passes frozen `TKT001`–`TKT005` compatibility tests with zero changes to `ticket_lint.rs`.
- **AC-03 [P0-02, INV-03]:** `build_live_stage` uses `max(op.dispatched_at, newest_beat.last_recorded_at)` with configurable `5400s` orphan threshold; `Starting` and 75m stages stay live while >90m unclosed stages are classified `orphaned` and excluded from `running_now` and `counts.active`.
- **AC-04 [P0-02, INV-04]:** Supersession marks prior failures `superseded: true` only on newer terminal success (`merged`/`completed`), excludes them from `needs_move`, and `/api/overview` counters match their serialized arrays 1:1.
- **AC-05 [P0-03, INV-01, INV-02]:** Daily spend queries `model_gateway_daily_spend` with `COALESCE(SUM(...), 0)` safely across UTC midnight, parses `[daily_ceiling].usd` from mounted `config/` with blank `MAMBO_ROUTING_TABLE_PATH` falling back to `config/routing.v2.toml`, and extracts `ticket_summary` strictly from CAS (plus historical duration fallback `—` instead of `0s`).
- **AC-06 [P0-04, INV-01]:** `GET /api/runs/{id}/transcript/{stage_id}.json` supports `?after_seq=<i64>`, returns `next_seq`, `runtime`, deterministic `container_name` / `proxy_container_name`, and pre-classified `lines`; `RunningNowDto` carries `stage_id`, `container_name`, and `latest_activity`; `/api/overview` supports `scope` (`recent` or `all`) with `limit` (default `50`, max `200`) and `offset`.
- **AC-07 [P0-05, INV-01, INV-02, INV-05]:** Frontend splits into zero-build ES modules under `crates/dashboard/assets/js/` using the Blue Note Cleanroom palette (`site/app/globals.css`), calm 3-band Overview (no 4-card KPI strip, no duplicate Running-now rows, single primary CTA), and `ticket_summary` under every ticket ID.
- **AC-08 [P0-06, INV-01, INV-05]:** Live Containers view tails active containers side-by-side via `?after_seq=N`, Program DAG uses pixel-aligned SVG bezier edges with single-line IDs, Ticket Detail uses a full-width 2-column layout (no side drawer) with clickable Stage Timeline and Stage Log, and `Expand ⤢` opens a full-viewport `<dialog class="console-modal" closedby="any">` reader with live line filtering.
- **AC-09 [INV-01, INV-02]:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` (including `source_guard.rs`, `dashboard_postgres.rs`, and updated `fidelity.rs`) all pass from `crates/`.

## Budget and authorization

- The total epic budget envelope is **$8 USD overall** (operator-stated: Dashboard v2 3-ticket program budget), covering planning, execution, review, and verification.
- Each member ticket carries a sub-envelope of at most **$3 USD** (operator-stated: bounded single-concern ticket budget).
- Planning presents the PRD, architecture, and 3-ticket DAG for ratification before dispatch.

## Out of scope

- Host-side loopback operator action bridge (`127.0.0.1:8089`, deferred to a separate follow-up ticket).
- Automated `stage_transcripts` TTL pruning migrations/jobs (requires admin DB role outside `crates/dashboard`).
- Any edits to `config/merge-bars.v1.toml`, `crates/merge/`, `docs/policies/*`, or `.lockedfiles`.
- Any Node/Vite/React build toolchain or database schema migrations.
