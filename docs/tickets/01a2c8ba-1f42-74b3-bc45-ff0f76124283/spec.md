# MAMBO-E-05 — Dashboard v2 Control Plane Architecture Specification

**Status:** PROPOSED / NOT AUTHORIZED FOR DISPATCH  
**Scope authority:** `docs/epics/MAMBO-E-05-dashboard-v2.md` (pinned epic brief). `docs/design/dashboard-v2-spec.md` is read-only design authority; where narrative differs from the epic, the epic wins.  
Budget envelope: $2.00 USD (this planning run's model-spend ceiling only; product budgets remain **$8 USD overall** and **at most $3 USD per member ticket**).

## Component Boundaries

The epic is decomposed into exactly three implementation components. No additional member tickets, read-only discovery tickets, or out-of-scope surfaces are introduced.

### C1 — Orchestration Producer Truthfulness

**Owned paths:** `crates/orchestration/src/workflow.rs`, `crates/orchestration/src/decomposition.rs`, `crates/orchestration/src/program.rs`.

**Responsibility:** Produce truthful stage timing metadata and ticket-summary authoring instructions.

- Gate the signature change on caller enumeration: before `workflow::record`'s signature changes, enumerate every production `record(` caller crate-wide. If any caller lies outside `workflow.rs`, `decomposition.rs`, and `program.rs`, stop before the signature change and escalate to the product owner to widen the permitted path bound; do not edit out-of-scope files and do not leave the workspace uncompilable.
- Update `workflow::record` to accept `(started_at: DateTime<Utc>, ended_at: DateTime<Utc>)` instead of a single `now`.
- Capture `started_at = Utc::now()` before each stage invocation across every production caller in `workflow.rs`, `decomposition.rs`, and `program.rs`, including dispatch-timeout failure builders, and pass `(started_at, Utc::now())`.
- Update `DECOMPOSITION OUTPUT CONTRACT` so generated tickets include a single-line `**Summary:** <one concise plain-English sentence, at most 120 characters>` immediately after `**Spec basis:**`.
- Place the required orchestration unit tests in inline `#[cfg(test)] mod tests` blocks inside the owned `workflow.rs` and `decomposition.rs`; do not create orchestration test files outside the epic's permitted paths.
- Keep `crates/contracts/src/ticket_lint.rs` and all frozen `TKT001`–`TKT005` behavior unchanged.

**Non-responsibility:** Dashboard read contracts, API routes, UI, database schema, merge policy, and transcript storage.

### C2 — Dashboard Read-Only Data Contract

**Owned paths:** `crates/dashboard/src/api.rs`, `crates/dashboard/src/transcript.rs`, `crates/dashboard/src/lib.rs`, `crates/dashboard/tests/source_guard.rs`, `crates/dashboard/tests/dashboard_postgres.rs`, `infra/compose/docker-compose.yml`.

**Responsibility:** Define and serve the truthful, read-only data contract consumed by the operator UI.

- Preserve `default_transaction_read_only = on`, zero mutation SQL, zero `/api/v2/*` route sprawl, zero Docker socket mounts, and zero new Cargo dependencies.
- Implement liveness/orphan classification, terminal-only supersession, 1:1 counters, UTC-midnight-safe daily spend, CAS/manifest-only `ticket_summary`, bounded overview pagination, and `?after_seq=` transcript tailing with deterministic container metadata.
- Add only `MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}` to the `dashboard` service in compose; preserve the existing `MAMBO_DASHBOARD_CONFIG_ROOT` and read-only `config/` mount.

**Non-responsibility:** Browser rendering, CSS, ES modules, static asset routes owned by C3, and producer-side timestamp capture.

### C3 — Blue Note Cleanroom Modular UI

**Owned paths:** `crates/dashboard/templates/workbench.html`, `crates/dashboard/assets/workbench.css`, `crates/dashboard/assets/workbench.js`, `crates/dashboard/assets/js/**`, `crates/dashboard/src/lib.rs`, `crates/dashboard/tests/fidelity.rs`.

**Responsibility:** Render the operator control plane strictly from C2's read-only contracts.

- Split UI logic into zero-build browser ES modules under `assets/js/{api,format,components,dag,containers,detail,app}.js`, served by `include_str!` GET routes from `lib.rs`, loaded through `<script type="module" src="/assets/workbench.js"></script>`.
- Apply the Blue Note Cleanroom palette and typography exactly as specified in the epic, subject to the Phase-0 `site/app/globals.css` authorization gate.
- Implement the quiet `54px` topbar, calm three-band Overview, Live Containers view, pixel-aligned SVG Program DAG, full-width two-column Ticket Detail, and full-screen `<dialog class="console-modal" closedby="any">` log reader.
- Use safe DOM APIs (`createElement` + `textContent`) for all API-driven text and inline backtick formatting; zero `innerHTML`.

**Non-responsibility:** Any SQL, database reads, CAS reads, config parsing, producer timestamping, or backend route semantics beyond serving static assets.

### Boundary Rules

- C1 writes metadata at producer time; C2 reads persisted state, CAS, manifests, and mounted configuration; C3 consumes only HTTP JSON and static assets. No UI component queries the database or CAS directly.
- No component may modify `.lockedfiles`, `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`, `.agent/workflows/*`, `.github/workflows/*`, `infra/plane-b/*`, or `AGENTS.md`.
- `docs/design/dashboard-v2-spec.md` is read-only authority and is not a permitted edit target.
- No database schema migrations, Docker socket mounts, Node/bundler toolchains, `/api/v2/*` routes, or new Cargo/npm/runtime dependencies are permitted.
- Explicitly out of scope: host-loopback operator action bridge (`127.0.0.1:8089`), automated `stage_transcripts` TTL pruning, edits to `config/merge-bars.v1.toml` or `crates/merge/`, and any rewrite of merge-policy behavior.

## Contracts

### C1 Contracts

| Contract | Normative requirement |
|---|---|
| `workflow::record` | Accept `(started_at: DateTime<Utc>, ended_at: DateTime<Utc>)`; persist truthful start/end timestamps on `StageRecord`. |
| Producer call sites | Every production caller in `workflow.rs`, `decomposition.rs`, and `program.rs`, plus dispatch-timeout failure builders, captures `started_at` before invocation and passes `(started_at, Utc::now())`. This applies only after crate-wide caller enumeration confirms those three files are exhaustive; any production caller outside them stops the signature change and requires product-owner authorization to widen the permitted path bound. |
| Decomposition prompt | `DECOMPOSITION OUTPUT CONTRACT` requires `**Summary:** <one concise plain-English sentence, at most 120 characters>` immediately after `**Spec basis:**`. |
| Ticket lint compatibility | Frozen `TKT001`–`TKT005` behavior in `crates/contracts/src/ticket_lint.rs` remains unchanged; no schema or `ticket_lint.rs` edit. |
| Verification | Inline `#[cfg(test)]` unit tests in `workflow.rs` and `decomposition.rs` must prove non-zero elapsed durations for recorded stages and verify the `**Summary:**` prompt requirement is present; no orchestration test file outside the permitted paths may be added. |

### C2 HTTP and Data Contracts

| Contract | Normative requirement |
|---|---|
| Read-only posture | `crates/dashboard` remains strictly read-only: `default_transaction_read_only = on`, zero mutation SQL, zero write-method handlers or client fetches, zero Docker socket mount. |
| Overview route | Existing `GET /api/overview` remains the route; supports `?scope=recent|all&limit=50&offset=0`. `scope=recent` is the default 24-hour window and `scope=all` covers all history; both scopes are bounded by the same `limit` default `50`, max `200`, `offset`, `total_matching`, and `has_more`. |
| Liveness | Compute `last_signal = max(op.dispatched_at, newest_beat.map(|b| b.last_recorded_at))`. An unclosed stage is live only while `(now - last_signal) <= orphan_threshold_secs`, default `5400` seconds, overridable by `MAMBO_DASHBOARD_ORPHAN_SECONDS`. Older unclosed stages are classified `orphaned` and excluded from `running_now`, `active_lanes`, and `counts.active`. |
| Liveness edge cases | Zero-call `HeartbeatState::Starting` stages and valid `75m` stages remain live. Only stages exceeding the configured orphan threshold are classified `orphaned`. |
| Supersession | Mark older `escalated` / `abandoned` runs `superseded: true` only when a newer run for the exact same `ticket_path` reaches terminal success (`merged` or `completed`). Never mark a prior failure superseded while a retry is merely `in_flight`. |
| Deduplication and counters | Exclude `superseded` runs from `needs_move`. Deduplicate the default view to the latest attempt per ticket/epic with `prior_attempts: usize`. Compute `counts.running_now`, `counts.needs_move`, and `counts.paused` directly from their serialized arrays, 1:1. |
| Daily spend | Guard the query behind the existing read-only role grant for `model_gateway_daily_spend` (permission/table-availability check) before querying. If unavailable, return `spend.today_attributed_usd`, `spend.today_reserved_usd`, and `spend.all_time_usd` as `null` (not `0`) and continue serving the rest of `/api/overview`; `spend.daily_ceiling_usd` remains independently resolved from mounted config. When available, query `COALESCE(SUM(attributed_usd), 0)::float8` and `COALESCE(SUM(reserved_usd), 0)::float8` for `day = (NOW() AT TIME ZONE 'UTC')::date`; an available table with zero matching rows yields `0.0`. Expose `spend.today_attributed_usd`, `spend.today_reserved_usd`, `spend.all_time_usd`, and `spend.daily_ceiling_usd: Option<f64>`. |
| Ceiling configuration | Add `MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}` to dashboard compose environment. Parse `[daily_ceiling]` → `usd` with a zero-dependency stdlib reader from `${MAMBO_DASHBOARD_CONFIG_ROOT}/<routing-path>`. Unset or blank env values resolve to `config/routing.v2.toml`; absent, unreadable, or missing `[daily_ceiling].usd` yields `None`. |
| `ticket_summary` | `ticket_summary: Option<String>`, single line, at most `140` characters, operator-stated. Never read `docs/tickets/` or `docs/epics/` from container disk. Populate from CAS or ratified program manifest in priority order: (1) `**Summary:**` line, (2) H1 `# <ID> — <title>` suffix or manifest `title`, (3) first non-boilerplate sentence of `## 1. Why`, else `None`. Boilerplate stripping is a fixed case-insensitive prefix list, not open-ended matching: strip only a leading `Produce a Product Requirements Document for epic`, `Produce a Product Requirements Document`, `Produce a PRD for epic`, or `Produce a PRD` (and an immediately following colon or em dash), then take the first remaining sentence; no other prefixes are stripped. |
| Historical durations | For historical stages where `ended_at == started_at`, compute the inter-stage delta when strictly greater than `0s`; otherwise emit `duration: null` (rendered as `—`), not `0s`. |
| Transcript route | Existing `GET /api/runs/{request_id}/transcript/{stage_id}.json` accepts optional `?after_seq=<i64>`. Query returns `WHERE seq > $3 ORDER BY seq ASC LIMIT 200`. |
| Transcript response | Returns `next_seq`, `stage_closed: bool` derived from the persisted stage terminal status used by overview, `runtime` (`"engine"` for planning stages, `"sandbox"` for execution stages), deterministic `container_name` (`mambo-plane-a-{request_id}-{stage_id}` for sandbox stages, `mambo-engine (model-gateway)` for engine stages), `proxy_container_name`, raw `chunks`, and pre-classified display `lines` (`seq`, `kind`, `text`). Container naming must match `crates/sandbox/src/names.rs`. |
| `RunningNowDto` | Exposes `stage_id`, `runtime`, `container_name`, `proxy_container_name`, and `latest_activity`. |
| Auth, rate limits, versioning | No new auth, rate-limit, or public API versioning contract is introduced. Existing read-only exposure remains; no `/api/v2/*` route is added. |

### C3 UI Contracts

| Contract | Normative requirement |
|---|---|
| Module graph | `workbench.js` loads as an ES module and composes zero-build modules `api`, `format`, `components`, `dag`, `containers`, `detail`, and `app` under `assets/js/`. |
| Static asset routes | `lib.rs` serves `/assets/workbench.js` and every `/assets/js/*.js` via GET-only `include_str!` routes, with no write methods. |
| Polling | Overview polls every `5` seconds; `?after_seq=N` tails poll every `2` seconds only while `stage_closed` is `false` and the document is visible; polling pauses when `document.visibilityState !== "visible"` and stops permanently for a stage once `stage_closed` is `true`. |
| DOM safety | All API-driven rendering uses `createElement` and `textContent`; inline backtick formatting uses safe `<code>` nodes; zero `innerHTML` in API-driven renderers. |
| Overview | Calm three-band layout only: Needs your move (hidden at zero), Running now, Recent work / All history. No four-card KPI strip, no fixed bottom shortcut bar, no duplicate Running-now rows, and a single solid amber primary CTA in the Needs-your-move band. |
| Containers | Two-column active-container grid, one column when one active, calm idle line when zero; global **Clean / Raw JSONL** and **Following tail / Paused** toggles; surgical incremental DOM append from `?after_seq=N`; `Expand ⤢` opens the full-screen reader; recent post-mortem transcript list underneath. |
| Program DAG | SVG bezier edges snap to node left/right center ports; `member_id` and footer remain single-line (`white-space: nowrap`); node click routes to full-width Ticket Detail. |
| Ticket Detail | Full-width two-column layout, not a narrow side drawer. Left: four-column slice grid and clickable proportional Stage Timeline with real durations or `—`, proper `1 call` / `N calls`, and no emojis. Right sticky column: selected Stage Log and Run Provenance. |
| Log reader | Native `<dialog class="console-modal" closedby="any">`, `min(1480px, 96vw) × 92dvh`, flex column on `[open]`, `overscroll-behavior: contain`, light-dismiss `pointerdown`/`pointerup` fallback, live **Filter lines...**, **Clean / Raw JSONL**, **Following / Paused**, **Copy log**, and `Esc` close. |
| Fidelity tests | `fidelity.rs` verifies every asset route returns HTTP 200, GET-only compliance, zero `POST`/`PUT`/`PATCH`/`DELETE`, zero `innerHTML` in API-driven renderers, and updated mount/copy assertions. |

### Cross-Boundary Impact

- **C1 → execution/evidence state:** `StageRecord` timing changes are backward-compatible at read time; C2 must tolerate historical `duration: null` and future real timestamps.
- **C2 → C3:** C3 consumes the existing JSON routes and the new fields/query parameters. No separate mobile, worker, or third-party consumer is in scope. Existing dashboard consumers must continue to receive valid overview and transcript responses.
- **C2 → compose deployment:** Only the dashboard service environment gains `MAMBO_ROUTING_TABLE_PATH`; existing config mount and read-only posture remain.
- **C1 → `crates/contracts`:** No contract schema change; the ticket front matter addition must remain compatible with frozen lints.

### Phase-0 Verification Obligations

The provided repository map and source context do not include the live contents of the implementation files. The following verification obligations are therefore binding inside the owning implementation member before edits; verification is not deferred to a later addendum or a read-only discovery member.

| Obligation | Owning component | Required discharge |
|---|---|---|
| Read `workflow.rs`, `decomposition.rs`, `program.rs`; enumerate every `record(` caller and dispatch-timeout builder | C1 | Confirm exact signatures, imports, and call sites in the live repository before editing. Confirm the three owned files are exhaustive for production `record(` callers; if any caller lies outside them, stop before the signature change and escalate to the product owner to widen the permitted path bound. |
| Read `ticket_lint.rs` and its frozen `TKT001`–`TKT005` tests | C1 | Confirm `**Summary:**` placement does not violate frozen lint rules; do not edit lint code. |
| Read `api.rs`, `transcript.rs`, `lib.rs`, `progress.rs`, `heartbeat.rs`, `runs`, and existing dashboard SQL/tests | C2 | Confirm `StageRecord` fields, `stage_ops`/`heartbeats`/`stage_transcripts`/`model_gateway_daily_spend` schema access, the `4500s` stage ceiling, and existing route shapes before editing. |
| Read `crates/sandbox/src/names.rs` | C2 | Confirm deterministic container naming pattern before implementing `container_name`. |
| Read `infra/compose/docker-compose.yml` and config mounting | C2 | Confirm only the dashboard env line changes and existing config root/mount remain intact. |
| Read `workbench.html`, `workbench.css`, `workbench.js`, `lib.rs`, `fidelity.rs` | C3 | Confirm existing asset serving pattern, mount/copy assertions, and safe rendering baseline before splitting modules. |
| Confirm `site/app/globals.css` availability | C3 | The provided map does not list this path. Verify in the live repository before palette work. If absent, stop C3 palette implementation, do not create an out-of-scope path, and escalate to the product owner to confirm whether the epic's verbatim token list is the authorized substitute; AC-07 cites a nonexistent compliance target and requires an operator ruling before implementation. |
| Read `docs/design/dashboard-v2-spec.md` | C2/C3 | Treat as read-only design authority; if it conflicts with the epic, the epic wins and the conflict is escalated rather than silently reconciled. |

If a separate `docs/reports/...-verified-facts.md` artifact is considered mandatory, that path lies outside the epic's strict permitted target paths. The owning member must escalate that process conflict rather than create an out-of-scope file; verification must still be completed inside the same commit-deliverable member using permitted source/test changes.

## Data Flows

### Component and Data Path

```text
┌──────────────────────────────────────┐
│ C1 Orchestration Producer            │
│ workflow.rs / decomposition.rs /     │
│ program.rs                           │
│ record(started_at, ended_at)         │
└──────────────────┬───────────────────┘
                   │ truthful StageRecord timestamps
                   │ and **Summary:** prompt contract
                   ▼
┌──────────────────────────────────────┐
│ Persisted execution/evidence state   │
│ stage_ops · heartbeats               │
│ stage_transcripts · daily spend      │
│ CAS / ratified manifest              │
└──────────────────┬───────────────────┘
                   │ read-only queries
                   ▼
┌──────────────────────────────────────┐
│ C2 Dashboard Read-Only API           │
│ /api/overview                        │
│ /api/runs/{id}/transcript/{stage}.json│
│ read-only SQL + CAS + routing config │
└──────────────────┬───────────────────┘
                   │ GET JSON; no writes, no socket
                   ▼
┌──────────────────────────────────────┐
│ C3 Browser Workbench                 │
│ ES modules under assets/js/          │
│ Overview · Containers · DAG · Detail │
│ full-screen <dialog> log reader      │
└──────────────────────────────────────┘
```

### Flow 1 — Producer Timing Truth

1. A production caller captures `started_at = Utc::now()` before invoking a stage.
2. After the stage returns, the caller invokes `workflow::record(started_at, Utc::now())` or the dispatch-timeout builder equivalent.
3. `StageRecord` stores distinct start/end timestamps; dashboard duration reads can derive non-zero elapsed time.
4. Historical records with `ended_at == started_at` do not fabricate `0s`; C2 emits `duration: null` unless a positive inter-stage delta exists.

### Flow 2 — Overview Read and Counter Truth

1. Browser requests `GET /api/overview?scope=recent|all&limit=50&offset=0` every `5` seconds while visible.
2. C2 reads `RunsStore::list`, `stage_ops`, and `heartbeats` using the read-only session.
3. C2 computes `last_signal`, classifies unclosed stages older than the orphan threshold as `orphaned`, and excludes them from live arrays/counters.
4. Supersession is applied only when a newer run for the same `ticket_path` is terminal-success; deduplication keeps the latest attempt with `prior_attempts`.
5. C2 reads spend from `model_gateway_daily_spend` for the current UTC date and independently reads `[daily_ceiling].usd` from mounted config.
6. C2 resolves `ticket_summary` from CAS or ratified manifest and returns counters derived 1:1 from the serialized arrays.
7. C3 renders the three bands; items already in Running now are excluded from Recent work.

### Flow 3 — Incremental Transcript Tail

1. Browser polls `GET /api/runs/{request_id}/transcript/{stage_id}.json?after_seq=N` every `2` seconds while following, visible, and the last response reported `stage_closed: false`.
2. C2 queries `stage_transcripts` with `WHERE seq > $3 ORDER BY seq ASC LIMIT 200`.
3. C2 returns `next_seq`, `stage_closed`, raw `chunks`, pre-classified `lines`, `runtime`, deterministic `container_name`, and `proxy_container_name`.
4. C3 appends only new lines to the existing DOM node; it does not re-render the transcript container. When `stage_closed` is `true`, C3 stops polling that stage while preserving the current buffer.
5. If no chunks are preserved, C3 renders the calm preserved-summary notice rather than an empty or fabricated log.

### Flow 4 — Configuration and Ceiling Resolution

1. Compose passes `MAMBO_ROUTING_TABLE_PATH` to the dashboard container; unset/blank resolves to `config/routing.v2.toml`.
2. C2 resolves `${MAMBO_DASHBOARD_CONFIG_ROOT}/<routing-path>` using a zero-dependency stdlib reader.
3. If the file or `[daily_ceiling].usd` is absent/unreadable, `spend.daily_ceiling_usd` is `null`; C3 renders the ceiling honestly rather than inventing one.

### Flow 5 — Static Module Loading and Reader Expansion

1. `workbench.html` loads `/assets/workbench.js` as a module.
2. `lib.rs` serves `workbench.js` and every `assets/js/*.js` through GET-only `include_str!` routes.
3. Browser toggles **Clean / Raw JSONL**, **Following / Paused**, and `Expand ⤢`; the latter opens a native `<dialog>` that reuses the same line buffer and live filter.
4. Closing by `Esc`, dialog light-dismiss, or explicit close restores focus without mutating server state.

### Failure and Degradation Paths

- Orphaned stage: excluded from live arrays and rendered only through historical/terminal views.
- Missing `ticket_summary`: API returns `null`; UI renders no fabricated sentence.
- Missing ceiling file: `daily_ceiling_usd: null`; status string degrades honestly.
- Spend table unavailable: database-derived spend fields are `null`, not `0`; an available table with zero matching rows returns `0.0`; ceiling remains independently parsed.
- Missing transcript chunks: preserved-summary notice.
- Historical `ended_at == started_at` with no positive delta: `duration: null` → `—`.
- Zero active runs: Running now collapses to `No active executions right now`; Containers shows a calm idle line.
- Hidden browser tab: polling stops until visible again.
- No Docker socket and no mutation endpoints: live viewing is strictly transcript-table polling.

## Risks

1. **Unverified live source contracts (High).** The provided context contains the repository map and crate manifests but not implementation file bodies. Editing based on memory would risk wrong signatures, columns, or route shapes. **Mitigation:** every member performs the Phase-0 verification table inside its own commit-deliverable work before editing; no member relies on unstated types, defaults, or framework behavior. For C1, the same Phase-0 enumeration is a hard gate: an out-of-scope `record(` caller stops the signature change pending product-owner path authorization.

2. **Strict target-path bound versus verification artifact expectations (High).** Creating `docs/reports/...-verified-facts.md` would violate the epic's strict permitted paths. **Mitigation:** verification is discharged inside the owning member and reflected in permitted source/tests; if a separate report artifact is mandated, escalate to the product owner rather than silently expanding scope.

3. **Read-only invariant regression (High).** Adding transcript streaming or spend queries could tempt write helpers, arbitrary SQL, or unsafe route exposure. **Mitigation:** preserve `default_transaction_read_only = on`; extend `source_guard.rs`; keep `fidelity.rs` GET-only and zero-write checks; prohibit Docker socket mounts.

4. **False liveness or supersession regressions (High).** A wrong `last_signal` calculation can hide active stages or resurrect stale ones; premature supersession can hide genuine failures. **Mitigation:** implement the exact `max(dispatched_at, newest_beat.last_recorded_at)` rule, threshold default `5400s`, terminal-success-only supersession, and tests for zero-call `Starting`, `75m`, `>90m`, and in-flight retry cases.

5. **UTC-midnight spend errors (Medium).** Using local date or app-side date arithmetic can misattribute spend. **Mitigation:** keep the date predicate in SQL as `(NOW() AT TIME ZONE 'UTC')::date`, use `COALESCE(SUM(...), 0)`, and degrade ceiling parsing to `null` rather than failing the overview.

6. **Container-invisible filesystem assumptions (Medium).** Reading `docs/tickets/` or `docs/epics/` from container disk would silently produce empty summaries in deployment. **Mitigation:** enforce CAS/manifest-only extraction, test with container-absent paths, and strip prompt boilerplate.

7. **Transcript cursor duplication or omission (Medium).** Incorrect `after_seq` handling can duplicate lines or skip output. **Mitigation:** use `seq > after_seq`, ordered ascending, limit `200`, and return `next_seq` from the last returned chunk; C3 appends only returned lines after the current cursor.

8. **UI XSS through rendered API text (High).** Inline code formatting and transcript lines are untrusted content. **Mitigation:** zero `innerHTML`; build text via `createElement`/`textContent`; use `<code>` nodes; enforce in `fidelity.rs`.

9. **ES module serving and browser compatibility (Medium).** Splitting `workbench.js` requires correct GET routes and module MIME behavior. **Mitigation:** verify existing asset-serving pattern in `lib.rs`; ensure every `assets/js/*.js` route returns HTTP 200 and JavaScript content; add fidelity assertions for all module routes.

10. **Design-token source absent from repository map (Medium).** `site/app/globals.css` is referenced by the epic but not listed in the provided repository map. **Mitigation:** verify in the live workspace before palette work; if absent (as the map suggests), do not silently substitute or implement palette tokens. Stop C3 palette implementation, record the missing authority in the member's permitted verification notes without creating an out-of-scope path, and escalate to the product owner for a ruling that the epic's verbatim token list is the authorized substitute. Resume only with that authorization.

11. **Scope pressure on C3 (Medium).** The UI component is broad; adding another member ticket or bundler would violate the epic. **Mitigation:** keep the mandated module boundaries, reuse existing assets/fonts, and keep all behavior within the three-component decomposition.

12. **Ticket-lint compatibility drift (Medium).** Teaching decomposition to emit `**Summary:**` must not break frozen lints or schemas. **Mitigation:** no edits to `ticket_lint.rs` or contract schemas; run frozen compatibility tests.

13. **Compose/config drift (Medium).** Changing the dashboard service beyond one env line, or dropping the existing config mount, would break ceiling resolution and deployment assumptions. **Mitigation:** diff-only addition of `MAMBO_ROUTING_TABLE_PATH`; verify existing `MAMBO_DASHBOARD_CONFIG_ROOT` and read-only config mount remain.

14. **Observability gap (Low).** No new metrics or alerts are in scope. **Mitigation:** preserve existing dashboard behavior; surface unknown values as `null`/`—` rather than inventing telemetry requirements outside the epic.

## Build Order Rationale

### Explicit Component Build Order

```text
C1 Orchestration Producer Truthfulness  ──┐
                                          ├──> C3 Blue Note Cleanroom UI
C2 Dashboard Read-Only Data Contract    ──┘
```

**Dependency edges for decomposition:**

- **C1:** no predecessors.
- **C2:** no predecessors; parallel-ready with C1.
- **C3:** predecessor **C2 only**.
- No edge `C1 → C2`, no edge `C2 → C1`, and no edge `C1 → C3`.

**Dispatch order:** `(C1 ∥ C2) → C3`.

### Justification

1. **C1 and C2 are disjoint producer/consumer layers.** C1 edits only `crates/orchestration` timing and decomposition prompt contracts; C2 edits only dashboard read models, routes, tests, and one compose env line. They touch no common target files and can execute concurrently.

2. **C2 defines the contract C3 consumes.** C3 renders `ticket_summary`, liveness arrays, counters, spend, pagination, and `?after_seq=` transcript payloads. Building C3 first would force it to guess field names and semantics that C2 owns, creating rework and contract drift. `crates/dashboard/src/lib.rs` is shared by C2 and C3, so the C2→C3 edge is a hard sequencing constraint, not merely a contract dependency; C2 and C3 must not be parallelized.

3. **C1 is intentionally not a predecessor of C3.** The UI must render historical `duration: null` as `—` regardless of whether producer timestamps have landed. C1 improves future data truth but does not change the C2/C3 API contract required to build the UI.

4. **C2 must not depend on C1.** Dashboard historical compatibility requires graceful handling of existing records and missing real durations. C2's contract can be implemented and tested independently against existing persisted data.

5. **No additional tickets are introduced.** The epic explicitly requires a three-ticket decomposition along crate and layer boundaries. Any need for extra read-only discovery, report artifacts, or bundler work is resolved inside the owning component or escalated, not by widening the DAG.

6. **Ratification gate.** Planning presents the PRD, this architecture, and the three-ticket DAG for ratification before dispatch. No execution begins until the DAG and budgets are ratified. Ratification must also resolve the AC-07 `site/app/globals.css` authority question; absent explicit operator confirmation, C3 stops before palette implementation.

```verdict
REPORT
```