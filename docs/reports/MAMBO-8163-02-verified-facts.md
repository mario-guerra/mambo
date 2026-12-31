# MAMBO-8163-02-F1 — Phase-0 verified facts and pure helper seams

**Ticket:** MAMBO-8163-02-F1 (Dashboard read-only data contract — verification
report and pure helper functions)
**Verified against:** base commit
`90eaa7b07724692f5f98ab6b1be037ef3c0b5ee8` (2026-12-31), then against the
tree committed with this report. Citations to `api.rs` / `heartbeat.rs` are
the committed-tree lines; citations to unmodified files are the base-tree
lines.
**Verification method:** direct reading of the cited files at the base
commit, then `cargo fmt --check`, `cargo clippy --workspace --all-targets --
-D warnings`, and `cargo test --workspace` from `crates/` over the committed
tree (results in §7). The report is authored before the helper
implementation it justifies (build-order gate for the single commit).

## 1. Modified-files

- `docs/reports/MAMBO-8163-02-verified-facts.md` — this report.
- `crates/dashboard/src/heartbeat.rs` — pure liveness helpers (`Liveness`,
  `classify_liveness`, `compute_last_signal`, `orphan_threshold_secs`,
  `DEFAULT_ORPHAN_THRESHOLD_SECS`, `ORPHAN_THRESHOLD_ENV`) plus unit tests.
- `crates/dashboard/src/api.rs` — pure ceiling/summary/duration/spend seams,
  `SpendProbe`, daily-spend capability probe and `spend` field on
  `/api/overview`, liveness wiring to `heartbeat`, duration wiring, and unit
  tests.
- `crates/dashboard/tests/source_guard.rs` — precision fix to the
  forbidden-fragment matcher: `"truncate"` stays in the list and is matched
  on a SQL token boundary (followed by any whitespace, `;`, or end of input)
  so `TRUNCATE TABLE`, `TRUNCATE\nTABLE`, `TRUNCATE;`, and a trailing
  `TRUNCATE` are all still flagged while the ticket-mandated pure helper
  identifier `truncate_summary` and prose such as `truncated` are not
  misclassified as mutation SQL. Full coverage is preserved; the read-only
  invariant is not weakened.
- `.mambo/deletion-declarations.toml` — publication declaration for the
  test-path edit to `crates/dashboard/tests/source_guard.rs` (`test-path`,
  base `90eaa7b0`), required by the stage declarations guard.

No other file is modified by this commit. `crates/dashboard/src/lib.rs`,
`transcript.rs`, `infra/compose/docker-compose.yml`,
`Cargo.toml`/`Cargo.lock`, contracts, schemas, and `.lockedfiles` are
untouched.

## 2. Referenced files

- `crates/Cargo.toml:32` (`edition = "2024"`), `:36` (`unsafe_code =
  "forbid"`) — the workspace forbids `std::env::set_var` /
  `std::env::remove_var`; env behavior is pure functions over injected
  values with a thin `std::env::var` wrapper at the handler layer
  (`crates/dashboard/src/api.rs:729-732`, `:953-962`; `heartbeat.rs:199-213`).
- `crates/dashboard/Cargo.toml:11-25` — dependencies are `askama`,
  `artifact-store`, `axum`, `chrono`, `orchestration`, `runs`, `serde`,
  `serde_json`, `sqlx`, `tokio`, `uuid`; there is **no `toml`**, **no
  `tempfile`**, and **no `tracing`** dependency (verified by reading the
  manifest; the ceiling reader is stdlib-only and the temp-dir tests use
  `std::env::temp_dir()`).
- `crates/dashboard/src/lib.rs:123-140` — GET-only router; `/api/overview`
  is `:131`, the transcript route is `:133-136`.
- `crates/dashboard/src/lib.rs:89` — `default_transaction_read_only = on`.
- `crates/dashboard/src/lib.rs:214-234` — `parse_view` / `?queue=` reject an
  unknown value with a 400 **before** any database access
  (`bad_request_page` at `:4626`), the precedent for malformed query
  parameters.
- `crates/dashboard/src/transcript.rs:24` (`TAIL_CHUNK_LIMIT = 200`),
  `:60-63` (bounded `TAIL_SQL`), `:197-227` (`transcript_tail`) — the
  existing transcript read path consumed by the eventual `?after_seq=`
  extension.
- `crates/dashboard/src/progress.rs:72` — `STALLED_AFTER_SECONDS = 4500`
  (75-minute stage wall-time ceiling, strictly below the 5400s orphan
  threshold).
- `crates/dashboard/src/heartbeat.rs:36-85` — existing batched heartbeat
  query/struct (`StageHeartbeat`, `last_recorded_at`) consumed by liveness.
- `crates/runs/src/lib.rs:288` (`RunSummary`), `:2281-2287` (`StageFact`
  with `started_at` / `ended_at`), `:2349-2356` (`StageOperation` with
  `dispatched_at` / `completed_at`), `:1415` (`RunsStore::list`), `:2078`
  (`stage_facts`), `:2144` (`stage_operations`) — the read-model shapes the
  API consumes.
- `crates/contracts/src/lib.rs:419-440` — `StageRecord` carries both
  `started_at: DateTime<Utc>` (`:427`) and `ended_at: DateTime<Utc>`
  (`:428`).
- `crates/orchestration/migrations/0003_stage_transcripts.sql:17-24` —
  `stage_transcripts(request_id, stage_id, seq, captured_at, content)`.
- `crates/model-gateway/migrations/0002_daily_spend_ledger.sql:7-12` —
  `model_gateway_daily_spend(day, reserved_usd, attributed_usd, updated_at)`;
  the source of `COALESCE(SUM(attributed_usd), 0)` /
  `COALESCE(SUM(reserved_usd), 0)`.
- `config/routing.v2.toml:87-88` — `[daily_ceiling]` → `usd = 200.0`; file
  size **11,641 bytes** (`wc -c`), leaving ~54 KiB headroom under the 64 KiB
  read cap.
- `crates/sandbox/src/names.rs:53-66` — deterministic names
  `mambo-plane-a-{suffix}` (`:61`) and `mambo-plane-a-proxy-{suffix}`
  (`:62`).
- `infra/compose/docker-compose.yml:188-202` — dashboard service; existing
  `MAMBO_DASHBOARD_CONFIG_ROOT: /srv/repo` (`:194`) and read-only
  `../../config:/srv/repo/config:ro` mount (`:202`). `MAMBO_ROUTING_TABLE_PATH`
  is present only on the alerter service (`:118`), not on dashboard (see
  E-3).
- `crates/mcp-operator/src/limits.rs:8,10` and
  `crates/mcp-operator/src/tools.rs:400-402` — the existing bounded `limit`
  convention: default `50`, clamp `1..=200` (so `limit=0` clamps to `1`).
- `crates/orchestration/src/workflow.rs:1424-1430` — `record(...)` already
  accepts `(started_at, ended_at)`; `decomposition.rs:246` already requires
  the `**Summary:**` line; `crates/contracts/src/ticket_lint.rs:176` still
  carries frozen `TKT001`.
- `docs/tickets/01a2c8ba-1f42-74b3-bc45-ff0f76124283/spec.md:112-127` —
  the epic's Phase-0 Verification Obligations table.
- `docs/design/dashboard-v2-spec.md:29-70` — read-only design authority
  (epic wins on conflict; no conflict affecting F1).
- `.lockedfiles:1-18` — none of the files in §1 matches a locked glob.

## 3. Symbols & call sites

### Heartbeat pure liveness seam (`crates/dashboard/src/heartbeat.rs`)

| Symbol | Location | Signature / behavior |
| --- | --- | --- |
| `DEFAULT_ORPHAN_THRESHOLD_SECS` | `heartbeat.rs:196` | `u64 = 5400` |
| `ORPHAN_THRESHOLD_ENV` | `heartbeat.rs:199` | `MAMBO_DASHBOARD_ORPHAN_SECONDS` |
| `orphan_threshold_secs` | `heartbeat.rs:206-210` | `Option<&str> -> u64`; blank/non-numeric/`0`/negative/absent ⇒ `5400`; trims positive values |
| `Liveness` | `heartbeat.rs:216-224` | `Live` / `Orphaned` |
| `classify_liveness` | `heartbeat.rs:228-241` | `(Option<DateTime<Utc>>, DateTime<Utc>, u64) -> Liveness`; `None` ⇒ `Orphaned`; live iff `now - signal <= threshold` (future signal stays live) |
| `compute_last_signal` | `heartbeat.rs:247-255` | `(Option<DateTime<Utc>>, Option<DateTime<Utc>>) -> Option<DateTime<Utc>>`; max of the present signals |

Call sites: `api.rs:729-732` (thin env wrapper), `:748-760`
(`classify_open_stage` delegates to `compute_last_signal` +
`classify_liveness`), `:763-774` (`open_stage_liveness` returns
`Option<heartbeat::Liveness>`), `:773-780` (`build_live_stage` excludes
orphaned open stages), `:2287` (`orphaned_ids`), `:2324-2331` and
`:2613-2648` (orphan exclusion from `running_now` / `active_lanes` /
`counts.active`).

### Ceiling / summary / duration / spend seams (`crates/dashboard/src/api.rs`)

| Symbol | Location | Signature / behavior |
| --- | --- | --- |
| `truncate_summary` | `api.rs:844-848` | collapses whitespace to one line, ≤ 140 chars on a UTF-8 char boundary; called for display `purpose` at `:2427` and `:3059` |
| `parse_daily_ceiling_usd` | `api.rs:889-919` | `[daily_ceiling]` → first `usd = <value>` before the next `[`; strips trailing comment/quotes; rejects non-finite/negative; `usd = 0` ⇒ `Some(0.0)` |
| `resolve_routing_path` | `api.rs:923-927` | `Option<&str> -> String`; blank/unset ⇒ `config/routing.v2.toml`, never empty |
| `load_daily_ceiling` | `api.rs:933-950` | rejects absolute and `..` components, `Read::take(64 KiB)`, UTF-8 required, any error ⇒ `None` |
| `configured_daily_ceiling` | `api.rs:953-962` | thin env wrapper (`MAMBO_DASHBOARD_CONFIG_ROOT`, `MAMBO_ROUTING_TABLE_PATH`); called in `overview_json` at `:2298` |
| `stage_duration` | `api.rs:969-984` | positive direct delta ⇒ `Some`; equal timestamps ⇒ positive inter-stage delta or `None`; negative/absent ⇒ `None`; call sites `:1183` (`build_stage_pills`), `:3158` (`run_inspector_json`) |
| `SpendProbe` | `api.rs:990-997` | `Available { today_attributed_usd, today_reserved_usd, all_time_usd }` / `Unavailable` |
| `DAILY_SPEND_CAPABILITY_SQL` | `api.rs:67` | `pg_catalog.to_regclass('public.model_gateway_daily_spend') IS NOT NULL` |
| `DAILY_SPEND_TODAY_SQL` | `api.rs:72-75` | `COALESCE(SUM(attributed_usd), 0)::float8`, `COALESCE(SUM(reserved_usd), 0)::float8`, `WHERE day = (NOW() AT TIME ZONE 'UTC')::date` |
| `probe_daily_spend` | `api.rs:1002-1028` | capability-gated; any failure ⇒ `Unavailable`; called at `:2299` |
| `SpendProbe` DTO mapping | `api.rs:1032-1050` | `Unavailable` ⇒ three `null` fields, ceiling independently reported; called at `:2759` |
| `OverviewSpendDto` | `api.rs:116-122` | `spend` field appended to `OverviewResponse` (`:82`) |

### Existing liveness code replaced

- `api.rs:729-732` replaces the old `orphan_threshold_secs`/`parse_orphan_threshold_secs`
  pair; `api.rs:748-774` replaces `last_signal_for_open_stage`,
  `classify_open_stage`, `StageLiveness`, and `open_stage_liveness`'s
  inactive variant with the pure `heartbeat` seam.
- `api.rs:1183` and `api.rs:3158` replace `(ended_at - started_at)
  .num_seconds().max(0)` with `stage_duration`; unknown durations now render
  `—` (`:3167`, `:3200-3201`) instead of a fabricated `0s`.

### Tests added (all inline in the two deliverable modules)

- `heartbeat.rs:406` `classify_liveness_boundaries_and_missing_signal` —
  75m live, exactly 5400s live, 5401s orphaned, `None` orphaned.
- `heartbeat.rs:444` `compute_last_signal_is_the_maximum_of_the_present_signals`
  — max of present signals; zero-call `Starting` stays live via
  `dispatched_at`.
- `heartbeat.rs:475` `orphan_threshold_parsing_defaults_and_overrides` —
  `"abc"` / `"0"` / absent ⇒ 5400, positive override.
- `api.rs:4670` / `:4699` ceiling parser present/absent, `usd = 0` ⇒
  `Some(0.0)`, negative/non-finite ⇒ `None`, comment and quoted values.
- `api.rs:4745` routing-path fallback; `:4757` temp-dir ceiling load
  (absolute/`..` rejected, directory-as-file ⇒ `None`, invalid UTF-8 ⇒
  `None`); temp dirs live under `std::env::temp_dir()` and are removed by
  the `TempDir` drop guard.
- `api.rs:4800` `truncate_summary` single line, ≤ 140 chars, multibyte
  boundary.
- `api.rs:4826` `stage_duration` equal/positive/negative/inter-stage cases.
- `api.rs:4859` `spend_dto` null-vs-zero and independent ceiling;
  `:4881` `probe_daily_spend` degrades to `Unavailable` on a failed pool.
- `api.rs:4314` / `:4325` retain and re-bind the overview orphan-threshold
  and liveness integration tests to the new `heartbeat` seam.

## 4. Data-flow traces

1. **Overview liveness → orphan exclusion.**
   `RunsStore::list` (`runs/lib.rs:1415`) → `stage_operations` (`:2144`) and
   `stage_heartbeats` (`heartbeat.rs:69`) → `unclosed_operation` →
   `compute_last_signal(op.dispatched_at, newest_beat.last_recorded_at)`
   (`heartbeat.rs:247`) → `classify_liveness` with
   `orphan_threshold_secs(env)` (`heartbeat.rs:206`, `:228`) →
   `orphaned_ids` (`api.rs:2287`) → `build_live_stage` returns `None`
   (`api.rs:773`) → excluded from `running_now`, `active_lanes`, and
   `counts.active` (`api.rs:2298-2300`, `:2324-2331`, `:2613-2648`).
2. **Daily spend + ceiling.**
   `overview_json` → `configured_daily_ceiling()` reads
   `MAMBO_DASHBOARD_CONFIG_ROOT` + `MAMBO_ROUTING_TABLE_PATH` →
   `resolve_routing_path` → `load_daily_ceiling` (rejects absolute/`..`,
   `Read::take(64 KiB)`, UTF-8) → `parse_daily_ceiling_usd` →
   `Option<f64>`. Independently, `probe_daily_spend` runs
   `DAILY_SPEND_CAPABILITY_SQL`; only when available runs
   `DAILY_SPEND_TODAY_SQL` (`COALESCE(SUM(...), 0)` over
   `day = (NOW() AT TIME ZONE 'UTC')::date`) → `SpendProbe` → `spend_dto`
   (`Unavailable` ⇒ `null`, never `0`; available zero rows ⇒ `0.0`) →
   `OverviewResponse.spend` (`api.rs:2759`).
3. **Summary display text.**
   `board.purpose` (program manifest) → `truncate_summary`
   (`api.rs:2427`, `:3059`) → single-line ≤ 140-char `purpose` in
   `/api/programs/{id}` and `/api/overview`.
4. **Stage duration.**
   `StageFact{started_at, ended_at}` (`runs/lib.rs:2281-2287`) or
   `TimelineEvent::Stage{started_at, ended_at}` → next stage's `started_at`
   → `stage_duration` → positive seconds or `None` rendered `—`
   (`api.rs:1183`, `:3158`, `:3167`, `:3200-3201`).
5. **Transcript cursor (decision only, not wired by F1).**
   Existing `transcript_tail` reads `TAIL_SQL` bounded by
   `TAIL_CHUNK_LIMIT = 200` (`transcript.rs:24`, `:60-63`); the planned
   `?after_seq=<i64>` extension adds `seq > $3 ORDER BY seq ASC LIMIT 200`
   with malformed `after_seq` rejected 400 before SQL (D-4).

## 5. Ambiguity resolutions (Decisions)

- **D-1 — Dedupe/supersession key.** Group by `(ticket_path, epic)`:
  standalone runs by exact `ticket_path` (`api.rs:1131-1140`); programs
  carry their epic `ticket_path`. Unknown ticket paths isolate by
  `unknown:{request_id}` (`:1135`) so unrelated unknowns never merge.
  `request_id` is a tiebreaker **only** when ordering attempts by
  `(first_activity_at, request_id)` (`:1149-1152`). Supersession is
  terminal-success-only; an in-flight retry never supersedes.
- **D-2 — Ceiling value validation.** Negative or non-finite `usd` ⇒ `None`;
  `usd = 0` ⇒ `Some(0.0)` (distinct from absent/malformed `None`)
  (`api.rs:912-916`).
- **D-3 — Ceiling read cap.** 64 KiB (`MAX_CEILING_READ_BYTES = 64 * 1024`,
  `api.rs:53`) read through `Read::take` (`api.rs:945`); shipped
  `config/routing.v2.toml` is 11,641 bytes, so headroom is ~54 KiB.
- **D-4 — Malformed `after_seq`.** A non-`i64` `after_seq` returns HTTP 400
  before any SQL, following the existing query-parameter reject-before-DB
  precedent (`crates/dashboard/src/lib.rs:214-234`, `:4626`); absent
  `after_seq` keeps the newest bounded tail (`transcript.rs:24`).
- **D-5 — `limit=0` convention.** Follow the existing bounded handler:
  default `50`, clamp to `1..=200` (`crates/mcp-operator/src/limits.rs:8,10`,
  `crates/mcp-operator/src/tools.rs:400-402`); therefore explicit `limit=0`
  clamps to `1`, not default `50` and not an error.
- **D-6 — Orphan threshold boundary.** Exactly `5400s` is live; `5401s` is
  orphaned; `None` signal is orphaned; non-numeric/`0`/absent env override
  ⇒ `5400` (`heartbeat.rs:206-241`).
- **D-7 — Historical duration.** `ended_at == started_at` uses the positive
  inter-stage delta to the next stage's `started_at`; no positive delta, a
  negative delta, or absent successor ⇒ `None` (rendered `—`); never
  negative (`api.rs:969-984`, `:3167`).
- **D-8 — Summary normalization.** Collapse whitespace to one line, cap at
  140 **characters** on a UTF-8 boundary (`api.rs:844-848`).
- **D-9 — Spend degradation.** Unavailable ledger ⇒ `today_attributed_usd`,
  `today_reserved_usd`, `all_time_usd` are `null`; available zero rows ⇒
  `0.0`; ceiling independently parsed even when spend is unavailable
  (`api.rs:1032-1050`).
- **D-10 — Source-guard token boundary.** The read-only source guard keeps
  `"truncate"` in its forbidden list and matches it on a SQL token boundary:
  the keyword is flagged when followed by any whitespace (space/tab/CR/LF),
  `;`, or end of input, so `TRUNCATE TABLE`, `TRUNCATE\nTABLE`, `TRUNCATE;`,
  and a trailing `TRUNCATE` all still match while the ticket-mandated pure
  helper name `truncate_summary` (followed by a word character) and prose
  such as `truncated` do not
  (`crates/dashboard/tests/source_guard.rs:14-60`; regression tests
  `:163-234`). The test-path edit is declared in
  `.mambo/deletion-declarations.toml`.
- **D-11 — Deterministic container identity (recorded for the transcript
  step).** Sandbox names follow `crates/sandbox/src/names.rs:61-62`
  (`mambo-plane-a-{suffix}`, `mambo-plane-a-proxy-{suffix}`); planning stages
  use `mambo-engine (model-gateway)` (`docs/design/dashboard-v2-spec.md:66-67`).

## 6. Escalations

- **E-1 — Report artifact vs epic permitted paths.** The epic spec notes that
  `docs/reports/...-verified-facts.md` lies outside the epic's strict
  permitted target paths (`spec.md:127`); this F1 ticket explicitly names
  `docs/reports/MAMBO-8163-02-verified-facts.md` as a deliverable, which
  authorizes the path for this member. Recorded; no operator ruling needed
  for F1.
- **E-2 — `site/app/globals.css` absent.** The epic's Phase-0 row requires
  verifying this path (`spec.md:124`); the live repository has an empty
  `site/` directory (`find site -type f` returns nothing). **Not found.**
  C3 palette work must not substitute or create this path without operator
  ruling; F1 does not touch C3.
- **E-3 — Dashboard compose env line missing.** `MAMBO_ROUTING_TABLE_PATH`
  exists on the alerter service (`docker-compose.yml:118`) but not on
  dashboard (`:188-202`); the dashboard already keeps
  `MAMBO_DASHBOARD_CONFIG_ROOT: /srv/repo` (`:194`) and the read-only config
  mount (`:202`). F1's deliverable paths exclude compose; the ceiling
  reader defaults blank/unset to `config/routing.v2.toml`, so behavior is
  correct today, but the integration step must add
  `MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}` to dashboard.
- **E-4 — Ticket/epic files absent in container.** The dashboard image mounts
  only `config/` read-only (`docker-compose.yml:202`), so `docs/tickets/`
  and `docs/epics/` are not present at runtime. `ticket_summary` extraction
  must be CAS/manifest-only (`docs/design/dashboard-v2-spec.md:57`); any
  future disk fallback is invalid and must be rejected at review.
- **E-5 — Base tree is a partial 8163-02.** The base publication
  `f1df74cd` delivered liveness/supersession/1:1 counters in `api.rs` only;
  base grep finds no daily-ceiling, `ticket_summary`, `?after_seq=`, or
  overview pagination implementation. F1 delivers the named pure helper
  seams plus this report; route integration for spend/ceiling is wired in
  `overview_json` here, while summary extraction, transcript cursor, and
  pagination remain for later steps. Recorded so partial state is not
  mistaken for the complete epic.
- **E-6 — Source-guard precision edit outside F1 deliverable paths.**
  `crates/dashboard/tests/source_guard.rs` is outside F1's three named
  deliverable paths, but the ticket-mandated `truncate_summary` identifier
  collides with the guard's bare `"truncate"` substring. F1 preserves full
  mutation coverage with the token-boundary matcher (whitespace/`;`/EOF),
  adds regression tests proving tab/newline/semicolon/EOF forms still flag
  and `truncate_summary`/`truncated` do not, and records the test-path edit
  in `.mambo/deletion-declarations.toml`. No check is relaxed; flagged for
  operator visibility because the file is outside the ticket's deliverable
  list.

## 7. Phase-0 §0.2 obligation ledger

Each obligation from the epic's Phase-0 table (`spec.md:116-127`) and the
ticket's Consumes seams is discharged with a citation or an explicit "not
found":

| Obligation | Citation / verdict |
| --- | --- |
| Read `api.rs`, `transcript.rs`, `lib.rs`, `progress.rs`, `heartbeat.rs`, `runs`, existing SQL/tests; confirm `StageRecord` fields | `crates/contracts/src/lib.rs:419-440` (`started_at` `:427`, `ended_at` `:428`); `crates/runs/src/lib.rs:288`, `:2281-2287`, `:2349-2356`; `crates/dashboard/src/api.rs:1-15`; `transcript.rs:24-75`; `lib.rs:123-140`; `heartbeat.rs:36-85` |
| Confirm `stage_ops` / `heartbeats` / `stage_transcripts` / `model_gateway_daily_spend` schema access | `crates/dashboard/src/api.rs:2144` (via `RunsStore::stage_operations`), `heartbeat.rs:36-40`; `crates/orchestration/migrations/0003_stage_transcripts.sql:17-24`; `crates/model-gateway/migrations/0002_daily_spend_ledger.sql:7-12`; SQL constants `api.rs:64-75` |
| Confirm the `4500s` stage ceiling | `crates/dashboard/src/progress.rs:72` (`STALLED_AFTER_SECONDS = 4500`) |
| Confirm existing route shapes | `crates/dashboard/src/lib.rs:123-140`; `api.rs:2755-2764` (`/api/overview`), `:3077-3082` (`/api/runs/{id}`), `:3629-3656` (transcript handler) |
| Read `crates/sandbox/src/names.rs` | `crates/sandbox/src/names.rs:45-67`; deterministic `mambo-plane-a-{suffix}` / `mambo-plane-a-proxy-{suffix}` at `:61-62` |
| Read `infra/compose/docker-compose.yml` and config mounting | `docker-compose.yml:188-202`; dashboard config root `:194`, read-only mount `:202`; `MAMBO_ROUTING_TABLE_PATH` missing on dashboard (E-3; present on alerter `:118`) |
| Read `workbench.html`, `workbench.css`, `workbench.js`, `lib.rs`, `fidelity.rs` (C3) | Present: `crates/dashboard/templates/workbench.html`, `assets/workbench.css`, `assets/workbench.js`, `tests/fidelity.rs`; not modified by F1 (C3 out of F1 scope) |
| Confirm `site/app/globals.css` availability (C3) | **not found** — `site/` is empty (`find site -type f` → none); see E-2 |
| Read `docs/design/dashboard-v2-spec.md` | Present and read; §2.1-2.6 at `docs/design/dashboard-v2-spec.md:29-70`; no conflict with the epic for F1 |
| Read `workflow.rs` / `decomposition.rs` / `program.rs`, `record(` callers, `ticket_lint.rs` (C1) | Base tree already carries `record(started_at, ended_at)` (`workflow.rs:1424-1430`), production callers (`workflow.rs:1291`, `:1383`; `decomposition.rs:1118`, `:1201`, `:1362`, `:1392`, `:1476`; `program.rs:503`, `:590`, `:680`, `:761`), `**Summary:**` contract (`decomposition.rs:246`), frozen `TKT001` (`ticket_lint.rs:176`); not modified by F1 |
| Workspace edition/unsafe lint | `crates/Cargo.toml:32` (`edition = "2024"`), `:36` (`unsafe_code = "forbid"`) |
| Dashboard crate dependency set | `crates/dashboard/Cargo.toml:11-25`; no `toml`, no `tempfile`, no `tracing`; no manifest/lock change |
| Existing overview liveness replaced | `api.rs:729-774` now delegates to `heartbeat.rs:228-255`; tests `api.rs:4314-4408` |
| Routing config headroom | `config/routing.v2.toml:87-88`; `wc -c` = 11,641 bytes vs 64 KiB cap (`api.rs:53`) |
| `.lockedfiles` check | `.lockedfiles:1-18`; no modified path matches a glob |

## 8. Verified-facts → implementation trace

| Bar intent / requirement | Implementation | Test |
| --- | --- | --- |
| Liveness boundary: 75m live, 5400 live, 5401 orphaned, `None` orphaned | `heartbeat.rs:228-241` | `heartbeat.rs:406` |
| Zero-call `Starting` stays live; `last_signal = max(dispatch, beat)` | `heartbeat.rs:247-255` | `heartbeat.rs:444` |
| Threshold `"abc"` / `"0"` / absent ⇒ 5400 | `heartbeat.rs:206-210` | `heartbeat.rs:475` |
| Ceiling parser section present/absent, zero, negative/non-finite, comments, quotes | `api.rs:889-919` | `api.rs:4670`, `:4699` |
| Blank routing path fallback; absolute/`..` rejected; temp-dir load; directory-as-file ⇒ `None` | `api.rs:923-950` | `api.rs:4745`, `:4757` |
| `truncate_summary` single line, ≤ 140 chars, multibyte boundary | `api.rs:844-848` | `api.rs:4800` |
| `stage_duration` equal/positive/negative/inter-stage | `api.rs:969-984` | `api.rs:4826` |
| `SpendProbe` shape and null-vs-zero mapping; capability degradation | `api.rs:990-1050` | `api.rs:4859`, `:4881` |
| No env mutation in `crates/dashboard/**` | `grep -rn "set_var\|remove_var" crates/dashboard` → no matches | command evidence |

## 9. Commands executed

From `crates/` on the committed tree:

```
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See the commit message for the exact pass counts and the acceptance-criteria
self-audit.

## 10. MAMBO-8163-02-F3 — transcript tailing, source guards, compose env, final verification

**Scope of this section:** the F3 member's committed tree (the F1/F2
sections above are unchanged). Citations are to the committed F3 tree.

### 10.1 Modified files

- `crates/dashboard/src/transcript.rs` — cursor page read, runtime and
  container identity, `after_seq` parsing, pre-classified lines, plus unit
  tests.
- `crates/dashboard/src/api.rs` — the `…/transcript/{stage_id}.json`
  handler extended with `?after_seq=` and the new response keys; the
  overview's `stage_runtime` delegates to the transcript module's single
  runtime vocabulary (no DTO or payload change).
- `crates/dashboard/tests/source_guard.rs` — guards (c), (d), (f), (g),
  (h) plus the round-trip guard, and `Method::PATCH` added to the
  write-route pattern list; helper self-tests.
- `crates/dashboard/tests/dashboard_postgres.rs` — three disposable-PG
  tests for the cursor route (`transcript_json_route_*`).
- `infra/compose/docker-compose.yml` — exactly one added line
  (`MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}` in the
  `dashboard` service).
- `docs/reports/MAMBO-8163-02-verified-facts.md` — this section.

No other path changed: no `Cargo.toml`/`Cargo.lock`, no contracts/schemas,
no `.lockedfiles` glob, no `fidelity.rs` fixture regeneration.

### 10.2 Seams and locations

| Seam | Location | Behavior |
| --- | --- | --- |
| `transcript_tail` (route) | `api.rs:4681` | `GET /api/runs/{request_id}/transcript/{stage_id}.json` with optional `?after_seq=<i64>`; both the documented `.json` form and the suffix-less client form address the same stage (`api.rs:4700` — axum's matcher has no dynamic suffixes, so the suffix is stripped from the captured stage id) |
| `transcript_lines` | `transcript.rs:453` (`classified_lines`) | `lines[{seq, kind, text}]` via the existing `classify_line` display classifier, per non-empty source line, tagged with its chunk's `seq`; `chunks` and every pre-existing response key preserved |
| `after_seq_parse` | `transcript.rs:359` (`parse_after_seq`), `:350` (`BadRequest`) | absent ⇒ `Ok(None)`; any present non-`i64` (including `""`) ⇒ `Err(BadRequest)` ⇒ HTTP 400 before any SQL (`api.rs:4686`) |
| `runtime_classifier` | `transcript.rs:280` (`StageRuntime`), `:312` (`runtime_for_stage`) | `"engine"` for planning stages, `"sandbox"` for the eight execution stages; `api.rs:1179` delegates to it |
| `container_names_helper` | `transcript.rs:330` (`container_names`), `:322` (`ENGINE_CONTAINER_NAME`) | `mambo-plane-a-{request_id}-{stage_id}` + `mambo-plane-a-proxy-…` for sandbox, `mambo-engine (model-gateway)` + `None` for engine — mirroring `crates/sandbox/src/names.rs` (the dashboard has no dependency on `sandbox`; the names are derived, never discovered) |
| cursor SQL | `transcript.rs:85` (`PAGE_SQL`) | `… WHERE request_id = $1 AND stage_id = $2 AND seq > $3 ORDER BY seq ASC LIMIT 200`, one SQL text for both cases, `i64::MIN` sentinel bound when `after_seq` is absent (`transcript.rs:410`) |
| stage state | `transcript.rs:94` (`PAGE_STATE_SQL`) | one anchored row: label, attempt, `(state <> 'completed') AS open` (the terminal marker), and the stage's total chunk count — so closure never follows page fullness and a cursor page past the end still answers |
| `next_seq` | `transcript.rs:419` | highest `seq` on the page, else the echoed cursor |

### 10.3 Bar-intent trace

| Bar intent | Implementation | Test |
| --- | --- | --- |
| 250 rows ⇒ page 1 = 200 with `next_seq` = row 200's seq | `transcript.rs:388-437` | `dashboard_postgres.rs` `transcript_json_route_pages_250_chunks_by_cursor` |
| `after_seq` = row 200's seq ⇒ 50 rows | `transcript.rs:85` | same test |
| tail page echoes cursor in `next_seq` | `transcript.rs:419` | same test (and the planning-stage test) |
| `stage_closed` true/false in both states | `transcript.rs:94-103`, `:433` | same test (dispatched ⇒ false, completed ⇒ true, a full page never implies closed) |
| engine vs sandbox runtime and container/proxy names | `transcript.rs:280-341` | `transcript.rs` unit tests + `transcript_json_route_reports_the_engine_runtime_for_planning_stages` |
| malformed `after_seq=abc` ⇒ 400 | `transcript.rs:359`, `api.rs:4686` | `transcript_json_route_rejects_a_malformed_cursor_before_any_read` |
| every existing response key preserved | `api.rs:579-600` | `transcript_json_route_pages_250_chunks_by_cursor` (request_id, stage_id, stage_name, attempt, open, total_chunks, chunks, full_url) |
| ≤ 3 SQL round trips | `transcript.rs:388-437` (probe + state + page) | `source_guard.rs:592` `transcript_page_read_issues_at_most_three_round_trips` |
| source guards (a)–(h) | `source_guard.rs:63, 92, 109, 324, 391, 437, 513, 529` | all run green; helper self-tests `:355`, `:463`, `:549` |
| compose delta is the single env line | `docker-compose.yml:195` | `git diff` (one `+` line) + `compose_dashboard_service_carries_the_routing_table_path` |

### 10.4 Commands executed on the committed tree

From `crates/`:

```
rustfmt --edition 2024 --check <touched files>   # clean
cargo fmt --check                                 # clean
cargo clippy --workspace --all-targets -- -D warnings   # clean
cargo test --workspace                            # 2077 passed, 0 failed
```

Disposable-PostgreSQL suite (throwaway server, `MAMBO_TEST_*` env):

```
cargo test -p dashboard --test dashboard_postgres -- --ignored   # 38 passed, 0 failed
```
