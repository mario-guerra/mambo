# MAMBO-E-07 — Dashboard v2 Prototype-Fidelity Rebuild

**Status: PROPOSED / NOT AUTHORIZED FOR DISPATCH**

## Purpose

Rebuild the MAMBO read-only dashboard frontend (`crates/dashboard/templates/workbench.html`, `crates/dashboard/assets/workbench.css`, `crates/dashboard/assets/workbench.js`, `crates/dashboard/assets/js/**`, and `crates/dashboard/tests/fidelity.rs`) so the live application at `http://127.0.0.1:8088` matches the operator-ratified interactive prototype verbatim in visual design, layout geometry, typography, and interaction flow.

The earlier `MAMBO-E-05` frontend run (`MAMBO-8163-03`) drifted severely from the prototype for three structural reasons:
1. The interactive prototype lived in gitignored `.tmp/` and was invisible to planning and execution sandboxes.
2. Horizontal slicing put `workbench.css` in Slice 1 before JS existed, leaving **78 of 125 JS-emitted CSS classes completely unstyled**.
3. Legacy v1 tests froze the old v1 HTML shell (`running-now`, `paused-items`, `inspector-dialog`) while new v2 tests only grepped substrings (`assert!(js.contains(...))`) instead of enforcing CSS↔DOM parity and real DOM behavior.

The backend data-truth API built in `MAMBO-8163-01` and `MAMBO-8163-02` (`/api/overview`, `/api/programs/{id}`, `/api/runs/{id}`, `/api/runs/{id}/transcript/{stage_id}.json?after_seq=N`) is already verified and live. This epic ports the ratified prototype cleanly onto those existing read-only endpoints and installs permanent automated fidelity guards.

**Authoritative visual and structural reference (committed in repo):**
- `docs/design/dashboard-v2-prototype.html` — single source of truth for CSS design tokens, `80px` subtle grid background, film-grain overlay, sticky `54px` topbar with solid amber tilted `.brand-stamp`, calm 3-band Overview, Live Containers 2-column grid, pixel-aligned Program DAG, full-width 2-column Ticket Detail, and full-screen `#console-modal` log reader.
- `docs/design/dashboard-v2-spec.md` — data-contract companion specification.

**Explicit exclusions when porting `docs/design/dashboard-v2-prototype.html` into production:**
- Strip the `.proto-bar` static-sample mode banner and all mock sample data.
- Strip the external Google Fonts `<link>` tags (`fonts.googleapis.com` / `fonts.gstatic.com`) and keep the existing self-hosted `@font-face` declarations pointing to `/assets/fonts/{space-grotesk,inter,jetbrains-mono}.woff2` (zero external origins).
- Omit `#action-modal` (the deferred host-bridge confirmation dialog); all operator actions in `crates/dashboard` remain strictly read-only (`Copy CLI` with `#toast` feedback).

## Scope and deliverables

Permitted target paths for this epic are strictly bounded to:

- `crates/dashboard/templates/workbench.html`
- `crates/dashboard/assets/workbench.css`
- `crates/dashboard/assets/workbench.js`
- `crates/dashboard/assets/js/**`
- `crates/dashboard/src/lib.rs` (static asset route table and template/CSS unit tests only)
- `crates/dashboard/tests/fidelity.rs`

Read-only reference files (MUST NOT be modified):
- `docs/design/dashboard-v2-prototype.html`
- `docs/design/dashboard-v2-spec.md`
- `crates/dashboard/src/api.rs`
- `crates/dashboard/src/transcript.rs`

No locked files (`.lockedfiles`, `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`, `.agent/workflows/*`, `.github/workflows/*`, `infra/plane-b/*`, `AGENTS.md`) may be modified. Zero new Cargo dependencies, zero Node/bundler toolchains, zero backend SQL/API changes, and zero database migrations are permitted.

## Architecture and DAG structure

**Vertical UI slicing rule (mandatory):** Every ticket and execution slice that introduces or edits DOM markup/classes MUST also own the corresponding CSS rules in `crates/dashboard/assets/workbench.css` within the same slice. Never split CSS into a separate slice from the HTML/JS that consumes it.

Planning MUST decompose this epic into **three cleanly scoped sequential tickets**:

1. **Ticket 1 — Clean Prototype Shell, Verbatim Cleanroom Stylesheet & CSS↔DOM Coverage Guard (`workbench.html`, `workbench.css`, `lib.rs`, `fidelity.rs`):**
   - Replace `crates/dashboard/templates/workbench.html` with the clean production shell from `docs/design/dashboard-v2-prototype.html` (stripping `.proto-bar`, Google Fonts links, `#action-modal`, and all legacy v1 mounts `running-now`, `paused-items`, `inspector-dialog`):
     - Quiet sticky `54px` `<header class="topbar">` with `.topbar-inner` (`max-width: 1160px`), tilted solid amber `<button class="brand-stamp" id="home-btn">MAMBO</button>`, `<nav class="crumb" id="breadcrumb">`, `.topbar-meta` (`#live-dot`, `#live-label`, UTC daily spend vs ceiling), and 3-tab `.seg` navigation (`Overview`, `Containers (N)`, `History`).
     - `<main class="shell" id="app-root" aria-live="polite"></main>`.
     - Native `<dialog class="console-modal" id="console-modal" closedby="any" aria-labelledby="cm-title">` with `.cm-head`, `.cm-filter`, Clean/Raw/Following/Copy/Close controls, `#cm-body`, and `.cm-foot`.
     - `<div class="toast" id="toast" role="status" aria-live="polite"></div>` and `<script type="module" src="/assets/workbench.js"></script>`.
   - Port the complete Blue Note Cleanroom stylesheet (`1,100+` lines covering every component class from `docs/design/dashboard-v2-prototype.html`) into `crates/dashboard/assets/workbench.css`, deleting dead legacy v1 workbench rules (`.running-strip`, `.paused-mount`, `.inspector-dialog`, `.kpi-grid`, `.epics-grid`, `.brand-mark`, light-theme overrides that conflict with Cleanroom dark surfaces) while preserving self-hosted `@font-face` rules for `Space Grotesk`, `Inter`, and `JetBrains Mono` (`tabular-nums`), the `80px` subtle grid background, the `body::after` grain overlay, and the `-1.6deg` tilt exclusively on `.brand-stamp`.
   - Update legacy template/mount assertions in `crates/dashboard/src/lib.rs` and `crates/dashboard/tests/fidelity.rs` to assert the new prototype shell (`#app-root`, `#console-modal`, `.brand-stamp`, `.topbar-inner`, zero legacy v1 `#inspector-dialog` / `#running-now` / `#paused-items` mounts, zero external font URLs).
   - Add a **deterministic offline CSS↔DOM class-coverage test** in `crates/dashboard/tests/fidelity.rs` that parses every CSS class emitted by `crates/dashboard/templates/workbench.html` and `crates/dashboard/assets/js/*.js` and fails if any emitted class (outside an explicit, tiny JS-state allowlist like `is-active`, `hidden`, `visible`) has zero matching selectors in `crates/dashboard/assets/workbench.css`.

2. **Ticket 2 — Calm 3-Band Overview & Live Containers Surface (depends on Ticket 1; owns `assets/js/{api,format,components,app,containers}.js`, `assets/workbench.js`, `assets/workbench.css`, `tests/fidelity.rs`):**
   - Port the Overview and Live Containers views to match `docs/design/dashboard-v2-prototype.html` 1:1, wired to real GET routes `/api/overview?scope=recent|all&limit=50&offset=0` and `/api/runs/{request_id}/transcript/{stage_id}.json?after_seq=N`:
     - **Topbar updates in place** (never replacing `<header class="topbar">` wholesale on every poll): updates `#live-dot` (amber pulsing vs `.idle`), `#live-label` (`N running` vs `Idle`), spend readout (`$X.XX / $Y today` using `spend.today_attributed_usd` and `spend.daily_ceiling_usd`), `Containers (N)` tab count, `aria-pressed` state, and interactive `#breadcrumb`.
     - **Band 1 — Needs your move (`.move-card`, hidden when `needs_move.length === 0`):** vermilion `3px` left rail, `item.title` (human ticket/epic name, never raw UUID), plain-English blocker + age, `ticket_summary`, ghost `Inspect` button, and **per-row** primary amber `Copy CLI` button copying that specific `item.command` with `#toast` feedback.
     - **Band 2 — Running now (`.run-card`):** band header with `Watch live containers →` link; clickable card with amber `3px` left rail, pulsing dot, `item.ticket_name`, slice/stage pill, elapsed + spend (`$X.XX`), `ticket_summary`, inline stage progression stepper (`plan ✓ → code → review → test` reflecting the active stage), and `#07080A` `.live-bar` showing `▸ <latest_activity>` + `heartbeat <last_beat_age>`. Collapses to a single muted `.idle-line` (`No active executions right now`) when empty.
     - **Band 3 — Recent work / All history:** single unified header combining title (`Recent work` on Overview, `All history` on History tab — NO duplicate `Recent work | All history` toggle inside the band), filter pills (`All`, `Merged`, `Blocked`, `Paused (N)`), and compact search input (`/`).
     - **4-column `.work-row` table:**
       - Headline MUST display `ticket_name` (e.g., `MAMBO-E-06-mambo-agent-harness`, `MAMBO-40175-03`) — **NEVER** `program_id` or `request_id` UUIDs!
       - Renders `ticket_summary` directly below `ticket_name` (plus quiet `· N prior attempts` badge when `prior_attempts > 0`).
       - Renders the `3px` segmented `.seg-bar` progress bar hydrated from `programs` (`member_merged`, `member_active`, `member_escalated`, `member_total`) and `standalone` (`slices` counts) alongside the `runs` payload.
       - Clean status text, rolled-up spend (`total_spend_usd` / `spent_usd`), and relative age. Excludes items currently shown in `Running now`.
     - **Live Containers (`#/containers`):** 2-column `.containers-grid` (1-column `.single` when 1 active; calm `.idle-line` when 0 active), global Clean/Raw JSONL + Following/Paused toggles, `.container-card` matching the prototype's `.c-head`, `.c-sub` (`container_name` + proxy tooltip, elapsed, `seq`, spend), `#07080A` `360px` `.c-body` receiving surgical `?after_seq=N` appends every `2` seconds (operator-stated: live tail poll interval) without flickering, `.c-foot` (chunk count + `8 MiB` cap), `Expand ⤢` + `Ticket →`, and compact **Recent post-mortem transcripts** list below.
   - Maintain 100% CSS↔DOM coverage (zero unstyled classes, zero inline `.style.*` layout patches for styled prototype components) and add behavioral unit/fidelity assertions in `crates/dashboard/tests/fidelity.rs` verifying `ticket_name` priority over UUIDs, per-item `Copy CLI`, segmented bar hydration, and zero duplicate scope controls.

3. **Ticket 3 — Program DAG, Full-Width 2-Column Ticket Detail & Full-Screen Log Reader (depends on Ticket 2; owns `assets/js/{dag,detail,app}.js`, `assets/workbench.css`, `tests/fidelity.rs`):**
   - Port the Program DAG, Full-Width 2-Column Ticket Detail, and `#console-modal` Log Reader to match `docs/design/dashboard-v2-prototype.html` 1:1 against `/api/programs/{id}`, `/api/runs/{id}`, and `/api/runs/{id}/transcript/{stage_id}.json?after_seq=N`:
     - **Program DAG (`#/programs/{id}`):** `.prog-head` header with program `ticket_name`, `ticket_summary`, progress/spend metadata, `← Overview`, and `Copy Pause CLI`. `.dag-box` pixel-aligned SVG bezier canvas where edges snap to measured left/right center ports of `.dag-node` cards, single-line `member_id` and footer (`white-space: nowrap`), and clicking any node navigates to that member's full-width Ticket Detail (`#/tickets/{request_id}`). Member list rendered below using the same `.work-row` component.
     - **Full-Width 2-Column Ticket Detail (`#/tickets/{id}`, NO side drawer):** `.detail-head` header with status badge, `ticket_name`, `ticket_summary`, rolled-up spend, slice count, short/full request ID, and optional escalation banner. `.detail-grid` (`1.45fr 1fr`, collapses to 1 column below `980px`):
       - Left column: **Planned Slices** in the prototype's fixed 4-column `.slice-row` grid (`82px minmax(0, 1fr) 98px 118px`) rendering inline backticks as safe `<code>` DOM nodes (zero `innerHTML`) + clickable **Stage Timeline** (`.stage-row` with active amber `3px` left rail, real durations or `—` never fake `0s`, proportional `.stage-bar`, proper `1 call` / `N calls`, zero emojis).
       - Right sticky column (`.detail-sticky`): **Stage Log** (`.stage-log-card`) showing `container_name` or `mambo-engine (model-gateway)`, Clean/Raw toggle, **`Expand ⤢`** button, live `?after_seq=N` tailing when open, or the calm preserved-summary notice when chunks are absent, plus **Run Provenance** (`.prov-card`).
     - **Full-Screen Log Reader (`#console-modal`):** Uses the static `<dialog class="console-modal" id="console-modal" closedby="any">` in `workbench.html` (`min(1480px, 96vw) × 92dvh`, flex column on `[open]`, `overscroll-behavior: contain`, `pointerdown`/`pointerup` light-dismiss fallback), with live `#cm-filter`, Clean/Raw JSONL, Following/Paused, Copy log, `Esc` close, and live `?after_seq=N` streaming into `#cm-body` + `.cm-foot`.
   - Finalize `crates/dashboard/tests/fidelity.rs`: assert 100% CSS↔DOM class coverage across all templates and `assets/js/*.js` modules, zero inline `.style.*` grid/flex layout workarounds for styled prototype components, zero `innerHTML` in API-driven renderers, zero external origins, GET-only compliance, and full route coverage.

## Critical product statements

- **P0-01 — Single visual truth from committed prototype:** `docs/design/dashboard-v2-prototype.html` is committed in the repository and ported verbatim (CSS design system, `80px` grid, grain, `.brand-stamp`, calm 3-band layout, container cards, DAG, 2-column detail, `#console-modal`) with zero legacy v1 shell/CSS remnants and zero external font origins.
- **P0-02 — Zero unstyled UI classes (100% CSS↔DOM parity):** Every CSS class emitted by `workbench.html` and `crates/dashboard/assets/js/*.js` has a real matching rule in `crates/dashboard/assets/workbench.css`, enforced deterministically on every build in `crates/dashboard/tests/fidelity.rs` — eliminating the 78-unstyled-class failure mode permanently.
- **P0-03 — Truthful, human-readable Overview & Live Containers:** Overview rows display `ticket_name` (never raw UUIDs) with `ticket_summary` directly below, `3px` segmented progress bars, inline stage progression on `Running now`, per-row `Copy CLI` on `Needs your move`, no duplicate scope controls, and a styled 2-column Live Containers view streaming `?after_seq=N` deltas without flicker.
- **P0-04 — Full-width Ticket Detail, pixel-aligned DAG & full-screen Log Reader:** Program DAG snaps SVG bezier curves cleanly to node ports; Ticket Detail renders in the full-width 2-column `.detail-grid` with clickable Stage Timeline and sticky Stage Log (no side drawer); `Expand ⤢` opens the static `<dialog id="console-modal">` at `96vw × 92dvh` with live filtering and tailing.

## Invariants

- **INV-01:** `crates/dashboard` remains 100% strictly read-only (`default_transaction_read_only = on`, zero mutation SQL in `source_guard.rs`, zero `POST`/`PUT`/`PATCH`/`DELETE` handlers or client fetches in `fidelity.rs`, zero Docker socket mount).
- **INV-02:** Zero external origins in any served HTML/CSS/JS asset (self-hosted fonts only; no `fonts.googleapis.com` or CDN links), zero new Cargo/npm dependencies, zero bundler toolchains, and zero edits to `.lockedfiles` or `crates/dashboard/src/{api,transcript}.rs`.
- **INV-03:** Zero unstyled CSS classes across `workbench.html` and `assets/js/*.js` — enforced deterministically by `crates/dashboard/tests/fidelity.rs`.
- **INV-04:** All API-driven DOM rendering uses `createElement` + `textContent` (inline backticks via `<code>` elements, zero `innerHTML`).

## Dependency policy

Zero new Cargo, npm, or runtime dependencies. Reuse existing workspace crates, self-hosted fonts in `crates/dashboard/assets/fonts/`, and zero-build browser ES modules only.

## Acceptance criteria and traceability

- **AC-01 [P0-01, INV-02]:** `workbench.html` matches the clean prototype shell (`#home-btn.brand-stamp`, `#breadcrumb`, `.topbar-meta`, 3-tab `.seg`, `#app-root`, `#console-modal`, `#toast`) with zero `.proto-bar`, zero external font links, and zero legacy v1 mounts (`#running-now`, `#paused-items`, `#inspector-dialog`).
- **AC-02 [P0-01, P0-02, INV-03]:** `workbench.css` ports the Blue Note Cleanroom design system verbatim from `docs/design/dashboard-v2-prototype.html` (with self-hosted `@font-face`), deletes legacy v1 dead workbench rules, and passes the deterministic CSS↔DOM class-coverage test in `fidelity.rs` with zero unstyled classes.
- **AC-03 [P0-03, INV-04]:** Overview displays `ticket_name` (never raw UUIDs) with `ticket_summary` underneath, `3px` segmented progress bars from `programs`/`standalone`, inline stage progression + `.live-bar` on `Running now`, per-row `Copy CLI` on `Needs your move`, and a single unified filter/search header with no duplicate scope tabs.
- **AC-04 [P0-03, INV-01, INV-04]:** Live Containers renders the styled 2-column `.containers-grid` (1-column when 1 active, calm idle when 0), global Clean/Raw + Following/Paused toggles, surgical `?after_seq=N` appends every `2` seconds (operator-stated: live tail poll interval) with visibility pause and permanent stop on `stage_closed`, and post-mortem transcript links.
- **AC-05 [P0-04, INV-04]:** Program DAG snaps SVG bezier edges to measured left/right center ports with single-line IDs/footers; Ticket Detail renders the full-width 2-column `.detail-grid` with 4-column `.slice-row` grid, clickable proportional `.stage-row` timeline, sticky `.stage-log-card`, and `.prov-card`; `Expand ⤢` drives the full-screen `#console-modal` with live filtering and tailing.
- **AC-06 [INV-01, INV-02, INV-03, INV-04]:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` (including `source_guard.rs`, `dashboard_postgres.rs`, and the upgraded `fidelity.rs` CSS↔DOM coverage gate) all pass from `crates/`.

## Budget and authorization

- The total epic budget envelope is **$6 USD overall** (operator-stated: 3-ticket frontend prototype-fidelity rebuild budget), covering planning, execution, review, and verification.
- Each member ticket carries a sub-envelope of at most **$2.50 USD** (operator-stated: bounded single-ticket frontend execution ceiling).
- **Acceptance & merge authority:** Governed by `config/merge-bars.v1.toml` and `config/identity.v1.toml` (`operator/mario-guerra` is the accountable human acceptance authority for final acceptance and any `HoldForHuman` or `T3` approval; `operator-agent/antigravity` governs Gate P PRD ratification, Gate D DAG ratification, and reversible escalations).

## Out of scope

- Backend API, SQL, CAS, or orchestration changes (already completed and verified in `MAMBO-E-05`).
- Host-side loopback operator action bridge (`127.0.0.1:8089`) and `#action-modal`.
- Automated `stage_transcripts` TTL pruning migrations/jobs.
- Any edits to `docs/design/dashboard-v2-prototype.html`, `config/merge-bars.v1.toml`, or `.lockedfiles`.
