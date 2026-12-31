# MAMBO-8163-03-FOUNDATION — Phase-0 verified facts, GET-only asset routes, module shell

**Ticket:** MAMBO-8163-03-FOUNDATION (Phase-0 verification, GET-only asset
routes, module shell; slice of `docs/tickets/01a2c8ba-1f42-74b3-bc45-ff0f76124283/MAMBO-8163-03.md`).
**Verified against:** base commit
`bcf564461b8eb9ef220226cadf3c7f3a59e600d5` (2026-12-31), then against the
tree committed with this report. Citations to the four modified files are
committed-tree lines; citations to unmodified files are base-tree lines.
**Verification method:** direct reading of the cited files at the base
commit, then `cargo fmt --check`, `cargo clippy --workspace --all-targets --
-D warnings`, and `cargo test --workspace` from `crates/` (results in §8).
This report is authored before the production edits it justifies (build-order
gate for the single commit).

## 1. Scope and modified files

Deliverable paths named by the ticket:

- `docs/reports/MAMBO-8163-03-verified-facts.md` — this report.
- `crates/dashboard/src/lib.rs` — three inline tests establishing the
  asset-route, module-mount, and Cleanroom-token contracts; no production
  route behaviour changed (see §5).
- `crates/dashboard/templates/workbench.html` — the workbench shell now
  loads `/assets/workbench.js` through
  `<script type="module" src="/assets/workbench.js"></script>`
  (`workbench.html:102`); every verified mount and required copy string is
  preserved.
- `crates/dashboard/assets/workbench.css` — Blue Note Cleanroom palette and
  typography, 54px topbar, calm three-band layout rules, `console-modal`
  sizing, sticky detail rail, DAG nowrap rules.

No other path is modified. In particular:
`crates/dashboard/assets/workbench.js`, `crates/dashboard/assets/js/**`,
`crates/dashboard/tests/fidelity.rs`, `crates/dashboard/src/api.rs`,
`crates/dashboard/src/transcript.rs`, `site/app/globals.css`, contracts,
schemas, `Cargo.toml`/`Cargo.lock`, and `.lockedfiles` are untouched.

## 2. Phase-0 verification obligations (spec.md:112-127)

| Obligation | Verdict and `file:line` evidence |
| --- | --- |
| Read `workflow.rs`, `decomposition.rs`, `program.rs`; enumerate every `record(` caller and dispatch-timeout builder (C1) | `workflow::record` already takes `(started_at, ended_at)` at `crates/orchestration/src/workflow.rs:1424-1430`; the enumeration note is `workflow.rs:1415-1423`. Production `record(` callers are confined to `workflow.rs:1291,1383`; `decomposition.rs:1118,1201,1362,1392,1476`; `program.rs:503,590,680,761` (`program.rs:1217` and `decomposition.rs:2353` are test-only helpers). No caller lies outside the three owned files. |
| Read `ticket_lint.rs` and frozen `TKT001`–`TKT005` tests (C1) | `crates/contracts/src/ticket_lint.rs:176` (`TKT001`), `:209` (`TKT005`); the `**Summary:**` prompt contract is already present at `crates/orchestration/src/decomposition.rs:231-249` and asserted at `:3191-3210`. `ticket_lint.rs` is unchanged by this ticket. |
| Read `api.rs`, `transcript.rs`, `lib.rs`, `progress.rs`, `heartbeat.rs`, `runs`, existing SQL/tests (C2) | Dashboard route table `crates/dashboard/src/lib.rs:123-175` (GET-only); read-only session `lib.rs:89`; `StageRecord` carries `started_at`/`ended_at` at `crates/contracts/src/lib.rs:419-440` (`:427-428`); `RunsStore::list` at `crates/runs/src/lib.rs:1415`; `StageFact` `:2281`, `StageOperation` `:2349`; `STALLED_AFTER_SECONDS = 4500` at `crates/dashboard/src/progress.rs:72`; heartbeat read/classifiers at `crates/dashboard/src/heartbeat.rs:36-85`, `:196-255`; `stage_transcripts` schema `crates/orchestration/migrations/0003_stage_transcripts.sql:17-24`; `model_gateway_daily_spend` schema `crates/model-gateway/migrations/0002_daily_spend_ledger.sql:7-12`. |
| Read `crates/sandbox/src/names.rs` (C2) | Deterministic names `mambo-plane-a-{suffix}` and `mambo-plane-a-proxy-{suffix}` at `crates/sandbox/src/names.rs:61-62`; dashboard mirrors them at `crates/dashboard/src/transcript.rs:330-341`. |
| Read `infra/compose/docker-compose.yml` and config mounting (C2) | Dashboard service `infra/compose/docker-compose.yml:188-202`; `MAMBO_DASHBOARD_CONFIG_ROOT: /srv/repo` `:194`, `MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}` `:195`, read-only `../../config:/srv/repo/config:ro` mount `:202`. No Docker socket mount. |
| Read `workbench.html`, `workbench.css`, `workbench.js`, `lib.rs`, `fidelity.rs` (C3) | Existing embedded-asset pattern: `crates/dashboard/src/lib.rs:138-139` routes, `:791` template `include_str!`, `:794-816` CSS/JS handlers with `text/css; charset=utf-8` / `text/javascript; charset=utf-8`, `X-Content-Type-Options: nosniff`, `Cache-Control: no-store` (same convention as `live_js` `:744-756`, `app_css` `:758-769`, `floor_js` `:771-782`). Mount/copy assertions at `crates/dashboard/tests/fidelity.rs:1623-1648`; safe-DOM assertions `:1651-1681`; GET-only client fetches `:1684-1707`; write-method rejection `:1710-1745`; route inventory `:526-578`. `workbench.js` is the existing 1,447-line legacy client and is untouched here. |
| Confirm `site/app/globals.css` availability (C3) | **Not found.** `site/` is an empty directory (`find site -type f | wc -l` → `0`; `ls -la site` lists only `.` and `..`). Per this foundation ticket's explicit bar intent, `site/app/globals.css` is neither created nor edited, and the epic's verbatim Blue Note Cleanroom token list (`docs/epics/MAMBO-E-05-dashboard-v2.md:53`) is the palette authority. See §4 for the escalation-trigger disposition. |
| Read `docs/design/dashboard-v2-spec.md` (C2/C3) | Read as read-only design authority. Its palette block (`docs/design/dashboard-v2-spec.md:16-21`) adds three shades beyond the epic's list (`#B8C0CC`, `#5E6773`, and an 80px grid tint); where they differ the epic wins (`docs/tickets/01a2c8ba-1f42-74b3-bc45-ff0f76124283/spec.md:4`), and this ticket requires the epic's verbatim token list, so only the epic tokens are committed. No other conflict. |

## 3. Consumed C2 contract (all present; none missing)

| Consumed field/route | Citation |
| --- | --- |
| `GET /api/overview` → `counts`, `spend`, `running_now`, `needs_move`, `paused_items`/`paused`, `runs`, `total_matching`, `has_more`, `programs`, `standalone` | `crates/dashboard/src/api.rs:165-184` (`OverviewResponse`), handler `:3079`; `?scope=recent|all&limit&offset` parse `:1983-2020` |
| `ticket_summary: Option<String>` on run/program/standalone rows | `api.rs:204-219` (`RunRowDto:215`), `:297-305` (`ProgramEntryDto:303`), `:325-340` (`StandaloneEntryDto:332`); extraction `:1148` and tests `:6473-6545`; `stage_duration` `:1574` |
| `GET /api/runs/{request_id}/transcript/{stage_id}.json?after_seq=<i64>` → `stage_closed`, `next_seq`, `runtime`, `container_name`, `proxy_container_name`, `chunks`, `lines` | `api.rs:577-599` (`TranscriptTailResponse`: `stage_closed:585`, `next_seq:587`, `runtime:591`, `container_name:592`, `proxy_container_name:593`, `chunks:594`, `lines:597`); handler `:4681-4738` (`after_seq` rejected 400 at `:4686-4690`); cursor SQL `transcript.rs:85`, terminal marker `transcript.rs:94`, parse `:359`, runtime/container names `:312`, `:330`, classified lines `:453` |
| `RunningNowDto` container/stage payloads (`stage_id`, `runtime`, `container_name`, `proxy_container_name`, `latest_activity`, `transcript_url`, `detail_url`) | `api.rs:272-295` (`:281-285`, `:294-295`) |
| Program DAG nodes: `ProgramDetailResponse.members` + `DagEdgeDto{from,to}`; `MemberDetailDto` (`member_id`, `position`, `status_tone`, `live_stage`, `slices`) | `api.rs:352-367` (`edges:362`, `members:365`), `:369-372`, `:472-494`; route `:132`, handler `:3825`, edge projection `:4098-4112` |
| Ticket detail/provenance: `RunInspectorResponse` (`spend`, `slices`, `slice_progress`, `stages`, `escalation`, `artifacts`, `events`) | `api.rs:496-522` (`spend:512`, `slices:513`, `stages:515`, `escalation:516`, `artifacts:518`, `events:519`), stage rows `:534-550`, provenance/timeline DTOs `:561-575`; route `:133`, handler `:4129`, response build `:4641-4678` |
| Daily spend + ceiling consumed for the topbar status string | `api.rs:227-232` (`OverviewSpendDto`), probe `:1611`, DTO mapping `:1791`, routing-path/ceiling reader `:1528-1560` |
| DAG node/edge and detail payloads are served over GET-only routes | `lib.rs:123-175`; `fidelity.rs:526-578`, `:1710-1745` |

## 4. Escalation-trigger check (none fired)

| Trigger (ticket bar intent) | Evidence | Verdict |
| --- | --- | --- |
| Missing C2 field/route | Every consumed field and route cited in §3 exists in the base tree (`api.rs`, `transcript.rs`, `lib.rs`). | **Not fired.** |
| Frozen-contract change | No contract, schema, ADR, policy, lockfile, or workflow is modified. The four deliverable paths do not match any glob in `.lockedfiles:5-18`. | **Not fired.** |
| Absent verbatim Cleanroom token list | Present verbatim at `docs/epics/MAMBO-E-05-dashboard-v2.md:53`: `#0C0E11`, `#07080A`, `#13171E`, `#1A202A`, `#262C36`, `#F4F1EA`, `#8B949E`, `#10B981`, `#F59E0B`, `#E11D48`, self-hosted `Space Grotesk`/`Inter`/`JetBrains Mono` (`tabular-nums`), and `-1.6deg` on the `MAMBO` brand stamp only. | **Not fired.** |
| Locked in-scope path | `.lockedfiles:5-18` globs (`contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`, `docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`, `infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`, `.gitignore`, `AGENTS.md`) do not match any deliverable path. | **Not fired.** |

Process notes (no escalation required by this ticket):

- **P-1 — `site/app/globals.css` absent.** The architecture spec's Phase-0
  row (`spec.md:124`) asks for an operator ruling when the path is absent;
  the parent ticket (`MAMBO-8163-03.md` §2) and this foundation ticket's bar
  intents explicitly resolve that case by making the epic's verbatim token
  list the palette authority and forbidding creation/edit of the path. The
  path remains absent and untouched.
- **P-2 — report artifact vs epic permitted paths.** `spec.md:127` notes
  `docs/reports/...-verified-facts.md` lies outside the epic's strict target
  path list; this ticket names the report as a deliverable, which authorizes
  the path for this member (same disposition as MAMBO-8163-02-F1 E-1).
- **P-3 — no `/assets/js/*.js` modules exist at this slice.** `crates/dashboard/assets/js/`
  is absent at base (`ls crates/dashboard/assets` shows only legacy `app.css`,
  `board.js`, `floor.js`, `fonts/`, `live.js`, `workbench.css`,
  `workbench.js`). The module split under `assets/js/{api,format,components,dag,containers,detail,app}.js`
  is outside this foundation slice's four deliverable paths and would break
  the existing `fidelity.rs` renderer-body assertions if `workbench.js` were
  split now (`fidelity.rs:1592-1681` extracts named functions from the served
  `/assets/workbench.js`). No placeholder or stub module was created. The
  asset-routes seam is therefore delivered for the existing entry
  `/assets/workbench.js` plus a contract test that enumerates any
  `assets/js/*.js` file and requires a GET-only `include_str!` route for it
  (`lib.rs:4925-5012`).

## 5. Asset routes and module shell

- **Route table is GET-only by construction**: every route is registered
  with `get(...)` (`crates/dashboard/src/lib.rs:123-175`); axum's method
  router answers `405` for POST/PUT/PATCH/DELETE. The workbench entry is
  `.route("/assets/workbench.js", get(workbench_js))` at `lib.rs:139`.
- **Verified MIME convention**: `workbench_js` serves `include_str!("../assets/workbench.js")`
  (`lib.rs:806-816`) with `text/javascript; charset=utf-8`,
  `X-Content-Type-Options: nosniff`, and `Cache-Control: no-store` — the same
  header triple used by `live_js` (`lib.rs:744-756`), `app_css` (`:758-769`),
  and `floor_js` (`:771-782`). The `workbench_css` handler (`:794-804`) uses
  the matching `text/css; charset=utf-8` convention.
- **Module shell**: `crates/dashboard/templates/workbench.html:102` is now
  `<script type="module" src="/assets/workbench.js"></script>` (module
  scripts are deferred by default, preserving the old `defer` timing). The
  stylesheet link remains `workbench.html:8`.
- **Preserved mounts and copy**: `running-now` (`:41`), `running-now-empty`
  (`:49`), `running-now-list` (`:50`), `app` (`:53`), `paused-items` (`:63`),
  `paused-toggle` (`:64`), `paused-list` (`:65`), `inspector-dialog`
  (`:69`), `inspector-rollup` (`:88`), `inspector-slices` (`:89`),
  `inspector-detail` (`:90`), `toast` (`:100`); required copy
  `No active executions right now` (`:49`), `Show paused (0)` (`:64`), and
  `Loading pipeline hierarchy…` (`:56`).

## 6. Blue Note Cleanroom tokens and layout seams (`workbench.css`)

| Epic token (`docs/epics/MAMBO-E-05-dashboard-v2.md:53`) | Committed location |
| --- | --- |
| `#0C0E11` obsidian canvas | `workbench.css:33` (`--bg-dark`) |
| `#07080A` deep terminal | `workbench.css:34` (`--term-bg`, used by `.console-modal:1757`, `.console-modal-body`, `.brand-mark`, `.primary-cta`) |
| `#13171E` slate cards | `workbench.css:35` (`--surface-dark`) |
| `#1A202A` hover | `workbench.css:36-37` (`--surface-2-dark`, `--surface-3-dark`) |
| `#262C36` steel borders | `workbench.css:38-39` (`--border-dark`, `--border-strong-dark`) |
| `#F4F1EA` warm cream ink | `workbench.css:40` (`--ink-dark`) |
| `#8B949E` muted ink | `workbench.css:41-42` (`--ink-muted-dark`, `--ink-dim-dark`) |
| `#10B981` emerald (merged/verified only) | `workbench.css:58` (`--emerald`) |
| `#F59E0B` amber (active/running/primary CTA) | `workbench.css:62` (`--amber`) |
| `#E11D48` vermilion (blocked/escalated only) | `workbench.css:66` (`--vermilion`) |
| Self-hosted `Space Grotesk`, `Inter`, `JetBrains Mono` (`tabular-nums`) | `@font-face` blocks `workbench.css:6-25`; `font-variant-numeric: tabular-nums` at `:144` (`.mono`), `:935`/`:957` (DAG), `:1783` (`.console-modal-body`) |
| `-1.6deg` tilt on the `MAMBO` brand stamp only | `workbench.css:182` (`.brand { transform: rotate(-1.6deg); }`); a single occurrence in the file |

Layout seams (all in `workbench.css`):

- **54px topbar** — `.topbar { height: 54px; }` `:155`.
- **Calm three-band layout** — `.overview-bands` `:1691`, `.overview-band`
  `:1698`, `.overview-band[hidden]` `:1705-1707`, vermilion rail
  `.overview-band-needs-move` `:1709`, amber rail
  `.overview-band-running-now` `:1713`, single solid amber `.primary-cta`
  `:1717-1724`.
- **Full-width two-column detail + sticky rail** — `.ticket-detail`
  `:1727-1734` (`minmax(0, 1.45fr) minmax(0, 1fr)`), `.detail-rail`
  `:1735-1746` (`position: sticky`, `overscroll-behavior: contain`).
- **`console-modal` sizing** — `.console-modal` `:1748-1760`
  (`width: min(1480px, 96vw)`, `height: 92dvh`, `overscroll-behavior:
  contain`), `.console-modal[open]` `:1762-1765` (`display: flex;
  flex-direction: column`), `.console-modal:modal` `:1767-1769`,
  `.console-modal::backdrop` `:1771-1774`, `.console-modal-body` `:1776-1786`.
- **DAG nowrap rules** — `.dag-node-id` `:930-939` and `.dag-node-foot`
  `:950-961` carry `white-space: nowrap` with overflow ellipsis; the existing
  `.dag-node-title` `:941-948` remains single-line.

## 7. Bar-intent → implementation → test trace

| Bar intent | Implementation | Test |
| --- | --- | --- |
| Phase-0 verification committed with `file:line` citations before implementation relies on it | This report (§2–§4) | Committed ahead of/with the edits; every citation re-read against the tree |
| Escalation triggers recorded; implementation halts if fired | §4 (none fired); absent `site/app/globals.css` resolved by ticket authority | n/a — verification artifact |
| Every `/assets/js/*.js` and `/assets/workbench.js` route GET-only; write methods non-2xx | `lib.rs:138-139`, `:806-816`; GET-only router `:123-175` | `lib.rs:4925-5012` (`every_js_asset_route_serves_embedded_module_bytes_and_rejects_writes` — GET 200, exact embedded bytes, JS MIME/nosniff/no-store, POST/PUT/PATCH/DELETE 405, enumerating `assets/workbench.js` and every `assets/js/*.js` present); existing `fidelity.rs:1710-1745` |
| `workbench.html` loads the ES-module entry and preserves verified mounts/copy | `workbench.html:102` + preserved mounts/copy §5 | `lib.rs:5017-5057` (`workbench_template_loads_the_es_module_entry_and_preserves_mounts`); existing `fidelity.rs:1623-1648` |
| Blue Note Cleanroom tokens taken verbatim from the epic; `site/app/globals.css` neither created nor edited | `workbench.css:33-42,58-66,144,155,182,1691-1786`; §6 | `lib.rs:5064-5126` (`workbench_css_carries_the_cleanroom_tokens_and_layout_seams` — parses `workbench.css` rules for each verbatim token, typography, 54px topbar, single tilt, three-band rails, modal sizing/flex column/overscroll, sticky rail, DAG nowrap); `git status` shows `site/` untouched |

## 8. Commands executed on the committed tree

From `crates/`:

```
cargo fmt --check
  -> clean (no diff)

cargo clippy --workspace --all-targets -- -D warnings
  -> clean (Finished `dev` profile)

cargo test -p dashboard --lib
  -> 272 passed, 0 failed
cargo test -p dashboard --test fidelity --test source_guard
  -> fidelity 25 passed, 0 failed; source_guard 15 passed, 0 failed

cargo test --workspace --exclude contracts
  -> all test binaries pass, 0 failed
cargo test -p contracts --no-fail-fast
  -> FAILED: contracts/tests/stage_contracts.rs:310
     `assert_eq!(review["budgets"]["cost_usd"], 10.0)`
     (review.v0.json cost_usd is 0.75 since base commit 1031923c
      "chore(stages): tighten code/fix/review turn and cost ceilings (Gap #130)")
```

**Pre-existing failure note.** `cargo test --workspace` fails on the base
tree at `contracts/tests/stage_contracts.rs:310` because base commit
`1031923c` tightened `contracts/stages/review.v0.json` (`"cost_usd": 0.75`
at `contracts/stages/review.v0.json:52`) without updating that assertion.
The failing test path is under the locked glob `contracts/tests/*`
(`.lockedfiles:6`), and reverting the contract would undo the unrelated
Gap #130 change; this ticket neither modifies nor bypasses either. Every
other workspace test passes, including all dashboard, fidelity, and source
guard tests. This criterion (`cargo test --workspace` green) is therefore
**not met**, and the reason is recorded here rather than masked.
