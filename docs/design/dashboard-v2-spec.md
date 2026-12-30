# MAMBO Dashboard v2 — Approved Design & Data Contract Specification

> Locked `2026-12-30` after interactive prototype review (`.tmp/dashboard-v2-prototype.html`) and adversarial architecture review. Verified against `crates/dashboard/Cargo.toml`, `crates/dashboard/src/{api,lib,transcript,kpi,progress}.rs`, `crates/dashboard/tests/{source_guard,fidelity,dashboard_postgres}.rs`, `crates/sandbox/src/names.rs`, `crates/orchestration/src/{workflow,decomposition,program}.rs`, `crates/orchestration/migrations/0003_stage_transcripts.sql`, `crates/model-gateway/migrations/0002_daily_spend_ledger.sql`, `site/app/globals.css`, and `infra/compose/{docker-compose.yml,Dockerfile.dashboard}`.

---

## 1. Non-Negotiable Architecture & Boundaries

1. **`crates/dashboard` remains 100% strictly read-only.**
   - Enforces `default_transaction_read_only = on` on every Postgres connection (`crates/dashboard/src/lib.rs:85-90`), zero mutation SQL (`tests/source_guard.rs`), zero `POST`/`PUT`/`PATCH`/`DELETE` handlers or client fetches (`tests/fidelity.rs`), zero Docker socket mount, and zero new Cargo dependencies.
   - Keeps `Dockerfile.dashboard` pure Rust + Alpine (`curl`-only runtime, `../../config:/srv/repo/config:ro` mount, `MAMBO_DASHBOARD_BIND_ADDR=0.0.0.0` inside Docker with `127.0.0.1:8088:8088` host port binding).
2. **Evolve existing API routes in place (no `/api/v2/*` sprawl).**
   - Evolve `/api/overview`, `/api/programs/{id}`, `/api/runs/{id}`, and `/api/runs/{request_id}/transcript/{stage_id}.json` in place.
3. **Zero-build modular ES frontend (`Blue Note Cleanroom` motif from `site/app/globals.css`).**
   - Split the 58 KB `crates/dashboard/assets/workbench.js` monolith into focused browser ES modules under `crates/dashboard/assets/js/` (`api.js`, `format.js`, `components.js`, `dag.js`, `containers.js`, `detail.js`, `app.js`) loaded via `<script type="module" src="/assets/workbench.js"></script>` and served via `include_str!` GET routes in `crates/dashboard/src/lib.rs`.
   - Palette locked directly to `site/app/globals.css`:
     - Surfaces: `#0C0E11` obsidian canvas, `#07080A` deep terminal, `#13171E` slate cards, `#1A202A` hover, `#262C36` steel borders, subtle `80px` grid (`rgba(38, 44, 54, 0.10)`).
     - Ink: `#F4F1EA` warm cream primary, `#B8C0CC` secondary, `#8B949E` muted, `#5E6773` dim.
     - Semantic locks: `#10B981` emerald (merged/verified/passed only), `#F59E0B` amber (active/running/primary CTA), `#E11D48` vermilion (blocked/escalated/refusal only).
     - Typography: self-hosted `Space Grotesk` (display), `Inter` (body), `JetBrains Mono` (`tabular-nums` for IDs, spend, durations, logs).
     - 90/10 tilt rule: ONLY the `MAMBO` brand stamp is tilted (`-1.6deg`); zero tilt on data surfaces.
4. **Deferred to separate follow-up ticket (`MAMBO-4756-02`):**
   - Host-side loopback action bridge (`127.0.0.1:8089`, exact `Origin` allowlist + `X-Mambo-Action: 1` + CORS preflight `OPTIONS`).
   - Automated `stage_transcripts` TTL pruner (7d merged / 30d failed/escalated) run under an admin/maintenance role outside `crates/dashboard`.
   - Merge policy (`config/merge-bars.v1.toml`, `ADR-0011`) is completely out of scope.

---

## 2. Source-Verified Data-Truth Contract

### 2.1 Liveness & Orphan Rule (fixes 27-day-old dead orphans without false orphans)
- Stay on `RunsStore::list` + `stage_ops` + `heartbeats`.
- Compute `last_signal = max(op.dispatched_at, newest_beat.map(|b| b.last_recorded_at))` so zero-call `HeartbeatState::Starting` stages remain live via `op.dispatched_at`.
- Consider an unclosed stage live only while `(now - last_signal) <= orphan_threshold_secs`, where `orphan_threshold_secs` defaults to **`5400` seconds (90 minutes)** — strictly above the `4500`-second stage wall-time ceiling (`crates/dashboard/src/progress.rs:71`), overridable via `MAMBO_DASHBOARD_ORPHAN_SECONDS`.
- When `(now - last_signal) > orphan_threshold_secs`, `build_live_stage` returns `None`, the run is classified `orphaned` (excluded from `running_now`, `active_lanes`, and `counts.active`), and stays visible in History.

### 2.2 Terminal-Only Supersession & Exact 1:1 Counters
- Group standalone runs by `ticket_path` and program members by `(program_id, member_id)`.
- Mark an older `escalated` or `abandoned` run `superseded: true` **only** when a newer run for the same `ticket_path` reaches **terminal success** (`merged` or `completed`) — never while a retry is merely `in_flight`.
- Exclude `superseded` runs from `needs_move` and deduplicate the default list to the latest attempt per unique epic or ticket path, carrying `prior_attempts: usize`.
- Derive counters directly from the serialized lists: `counts.running_now == running_now.len()`, `counts.needs_move == needs_move.len()`, `counts.paused == paused_items.len()`.

### 2.3 Daily Spend & Ceiling (UTC Midnight Safe)
- Capability-gate on `pg_catalog.to_regclass('public.model_gateway_daily_spend') IS NOT NULL` and query:
  ```sql
  SELECT COALESCE(SUM(attributed_usd), 0)::float8 AS attributed_usd,
         COALESCE(SUM(reserved_usd), 0)::float8   AS reserved_usd
  FROM model_gateway_daily_spend
  WHERE day = (NOW() AT TIME ZONE 'UTC')::date
  ```
- Expose `spend.today_attributed_usd`, `spend.today_reserved_usd`, `spend.all_time_usd`, and `spend.daily_ceiling_usd: Option<f64>`.
- Add `MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}` to `dashboard` in `infra/compose/docker-compose.yml`. Parse `[daily_ceiling]` → `usd = <f64>` with a zero-dependency stdlib TOML reader from `${MAMBO_DASHBOARD_CONFIG_ROOT}/<routing-path>`, treating unset/empty/whitespace values as absent and falling back to `config/routing.v2.toml`. Return `None` if absent/unreadable.

### 2.4 Producer Stage Timings, One-Line Ticket Summaries & Historical Duration Fallback
- **Real stage durations (`crates/orchestration`):** Update `pub(crate) fn record(...)` (`crates/orchestration/src/workflow.rs:1392-1420`) to accept `(started_at: DateTime<Utc>, ended_at: DateTime<Utc>)`. Capture `let started_at = Utc::now();` before stage invocation in all 11 production callers (`workflow.rs:1291, 1380`; `decomposition.rs:1108, 1188, 1345, 1372, 1453`; `program.rs:503, 587, 674, 752`) and the 3 dispatch-timeout builders (`workflow.rs:1335`, `decomposition.rs:1494`, `program.rs:797`).
- **One-line `**Summary:**` in generated tickets (`crates/orchestration/src/decomposition.rs`):** Update `DECOMPOSITION OUTPUT CONTRACT` (`decomposition.rs:241-246`) to include `**Summary:** <one concise plain-English sentence, <= 120 chars>` immediately after `**Spec basis:**` (compatible with frozen `TKT001`–`TKT005` in `ticket_lint.rs`).
- **CAS-only `ticket_summary` (`crates/dashboard/src/api.rs`):** Never read `docs/tickets/` or `docs/epics/` from container disk. Populate `ticket_summary: Option<String>` (single line, <= 140 chars) via deterministic CAS priority: (1) `**Summary:**` line → (2) H1 `# <ID> — <title>` suffix (or ratified manifest `title`) → (3) first non-boilerplate sentence of `## 1. Why` → `None`. Strip raw prompt boilerplate (`"Produce a Product Requirements Document for epic..."`).
- **Historical `0s` duration fallback:** Where historical records have `fact.ended_at == fact.started_at`, derive the inter-stage delta `fact.ended_at - prev_fact.ended_at` when `> 0s`, or emit `duration: null` (rendered as `—`).

### 2.5 Incremental Cursor Transcript Streaming & Deterministic Container Identity
- Extend `GET /api/runs/{request_id}/transcript/{stage_id}.json` (`crates/dashboard/src/api.rs` + `crates/dashboard/src/transcript.rs`) to accept optional query parameter `?after_seq=<i64>`:
  - When `after_seq` is omitted: return the newest bounded tail window (`TAIL_CHUNK_LIMIT = 200` chunks in chronological order), as before.
  - When `after_seq=N` is provided: query `WHERE request_id = $1 AND stage_id = $2 AND seq > $3 ORDER BY seq ASC LIMIT $4` so the browser appends only new chunks without re-fetching or flickering.
  - Include `next_seq: Option<i64>` (highest returned `seq`), `runtime: "engine" | "sandbox"`, `container_name: String`, `proxy_container_name: Option<String>`, and pre-classified display lines (`lines: Vec<{ seq, kind, text }>`) parsed by `crates/dashboard/src/transcript.rs` alongside raw `chunks` so the UI toggles **Clean** vs **Raw JSONL** with zero duplicated JS parsing.
- **Deterministic container identity (zero Docker socket):**
  - Planning stages (`product`, `architect`, `critique`, `happy-gate`, `tickets`, `plan`, `decompose`, `prd`, `intake-classify`, `context-snapshot`) report `runtime: "engine"`, `container_name: "mambo-engine (model-gateway)"`, `proxy_container_name: None`.
  - Execution sandbox stages report `runtime: "sandbox"`, `container_name: format!("mambo-plane-a-{request_id}-{stage_id}")`, `proxy_container_name: Some(format!("mambo-plane-a-proxy-{request_id}-{stage_id}"))` (matching `crates/sandbox/src/names.rs:61-65`).
- Populate `latest_activity: Option<String>` and `container_name: Option<String>` on `RunningNowDto` from the newest classified line in `stage_transcripts` so the Overview and Live Containers cards show live agent work immediately.

### 2.6 Scope & Bounded Pagination on `/api/overview`
- Support `?scope=recent|all&limit=50&offset=0`:
  - `scope=recent` (default): all `running_now`, all live `needs_move`, plus deduplicated programs and standalone tickets active or updated in the last 24h.
  - `scope=all`: paginated history (`limit` default `50`, max `200`, returning `total_matching` and `has_more`).

---

## 3. Approved Visual Layout & Interaction Design

### Global Topbar (54px, quiet)
- Left: tilted `MAMBO` brand stamp + interactive breadcrumb (`Control Plane` / `<Program>` / `<Ticket>`).
- Right: single quiet status line (`● N running · $X.XX / $Y.YY today`, or `Idle` when 0) + 3-tab segmented switcher: **`Overview`** | **`Containers (N)`** | **`History`**.
- **No** 4-card KPI strip, **no** fixed bottom keyboard footer, **no** internal engineering jargon (`90m orphan threshold`, `non-superseded only`, `deduplicated`).

### View 1 — Calm 3-Band Overview (`Overview` / `History`)
1. **Needs your move** (top priority, completely hidden when `0`):
   - Calm dark card (`#13171E`) with a crisp `3px` vermilion left rail (no glowing full-perimeter red border).
   - Ticket ID, plain-English blocker, age, `ticket_summary` subtitle, ghost `Inspect`, and the **only solid amber primary button on the screen** (`Copy CLI` with toast feedback).
2. **Running now** (calm, clickable — zero competing primary buttons):
   - When `running_now.length > 0`: quiet band header with `Watch live containers →` link; calm card with `3px` amber left rail. Clicking the card opens Full-Width Ticket Detail. Shows pulsing dot, Ticket ID, slice/stage, elapsed + spend, `ticket_summary`, inline stage progression (`plan ✓ → code → review → test`), and one live activity line (`▸ ... · Ns ago`).
   - When `running_now.length === 0`: single calm muted line (`No active executions right now · All gates clear`).
3. **Recent work / All history** (zero duplication of items already shown in `Running now`):
   - Inline header combines section title, quiet tabs (`All`, `Merged`, `Blocked`, `Paused (N)`), and compact search input (`/`).
   - Clean 4-column rows: status dot + Ticket ID + `ticket_summary` subtitle, progress fraction + thin 3px segmented bar, clean status text, rolled-up spend + age.

### View 2 — Live Containers (`Containers`)
- Side-by-side 2-column grid of active container cards (1-column when 1 active; calm idle line when 0 active).
- Global controls in band header: **Clean / Raw JSONL** toggle and **Following tail / Paused** toggle.
- Each container card displays:
  - Header: pulsing dot, Ticket ID, slice + stage, **`Expand ⤢`** button, and `Ticket →` link.
  - Sub-bar: deterministic `container_name` (tooltip with `proxy_container_name`), elapsed, cursor `seq`, and spend.
  - Live terminal body (`360px` inline preview, `#07080A` deep canvas) polling `?after_seq=N` every `2s` while visible and appending new DOM nodes surgically without flickering or losing scroll position.
  - Footer: chunk count + per-stage `8 MiB` cap indicator + retention status.
- Underneath active containers: compact **Recent post-mortem transcripts** list linking straight to Ticket Detail for recently completed/escalated runs.

### View 3 — Program DAG (`/programs/{id}`)
- Full-width header with program summary, progress, spend, and `Copy Pause CLI`.
- Pixel-locked SVG bezier DAG canvas where curves snap cleanly to node left/right center ports, every `member_id` and footer stays single-line (`white-space: nowrap`), and clicking any node opens **that exact node's** Full-Width Ticket Detail.
- Program member list underneath in the same clean 4-column row layout.

### View 4 — Full-Width 2-Column Ticket Detail (NO Side Drawer)
- Full-width header with status badge, `ticket_summary`, rolled-up spend, slice count, request ID, back button, and optional escalation banner.
- **Left column (`1.45fr`):**
  - **Planned Slices** in a fixed 4-column CSS Grid (`82px minmax(0, 1fr) 98px 118px`), rendering inline backticks as `<code>` via safe DOM nodes (`createElement('code')` + `textContent`, zero `innerHTML`).
  - **Stage Timeline** with real wall-clock durations (`—` when unknown, never fake `0s`), proportional duration bars, proper singular/plural (`1 call` / `N calls`), zero emojis. **Every stage row is clickable** to load that stage's log in the right column (active stage highlighted with `3px` amber left bar).
- **Right sticky column (`1fr`):**
  - **Stage Log** panel showing the selected stage's `container_name` / `mambo-engine (model-gateway)` identity, **Clean / Raw** toggle, **`Expand ⤢`** button, live `?after_seq=N` tailing when open, or a calm *"No detailed transcript stored (pruned or not captured) — permanent summary preserved"* notice when chunks are absent on an older completed run.
  - **Run Provenance** card (request ID, runtime, rolled-up spend, last updated).

### Full-Screen Log Reader (`Expand ⤢` Modal)
- Native `<dialog class="console-modal" closedby="any">` (`min(1480px, 96vw) × 92dvh`, `display: flex; flex-direction: column` on `[open]`, `overscroll-behavior: contain`, light-dismiss `pointerdown`/`pointerup` fallback for browsers without `closedby`).
- Top bar: live status dot, ticket + stage title, container name, live **Filter lines...** input, **Clean / Raw JSONL** toggle, **Following / Paused** toggle (when live), **Copy log**, and **Close (Esc)**.
- Full-height scrollable log body (`13px` JetBrains Mono, `1.65` line-height) receiving live `?after_seq=N` appends in real time while open.
