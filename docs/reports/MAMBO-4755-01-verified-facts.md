# MAMBO-4755-01-LIVEDASH — phase-0 verified facts

**Ticket:** MAMBO-4755-01-LIVEDASH (self-serve live dashboard status: true
running-now, slice progress, and child rollup)
**Verified against:** base commit
`418d1880c296be73a67bcc0377a473f2bf3f5e0d` (`docs(tickets): add MAMBO-4755-01
self-serve live dashboard status ticket`, 2026-12-29).
**Verification method:** direct reading of the tree at the base commit (every
`file:line` below is the base line), plus `cargo check`, `cargo clippy` and
`cargo test -p dashboard` over the finished tree. This record is written
before the implementation decisions it justifies.

## 1. Overview projection (to be extended)

- `crates/dashboard/src/api.rs:67-74` — `pub(crate) struct OverviewResponse {
  generated_at, counts, total_spend_usd, needs_move, programs, standalone }`.
  The wire shape is additive-only in this ticket: `running_now` and
  `paused_items` are appended, no existing field is renamed or removed.
- `crates/dashboard/src/api.rs:87-96` — `struct ActionItemDto { kind, title,
  subtitle, program_id, request_id, member_id, command, age }`; the paused
  list reuses this exact shape so the operator sees the same rows.
- `crates/dashboard/src/api.rs:129-145` — `struct StandaloneEntryDto`; the
  ticket entry gains `live`, `slices`, `slice_progress` and `total_spend_usd`
  (the existing `spent_usd`/`live_stage`/`live_calls` stay).
- `crates/dashboard/src/api.rs:871-886` — `fn classify_standalone_status`
  reads **only** `summary.queue`/`sub_status`; a historical
  `execution-dispatched` plan (`Queue::InFlight`,
  `SubStatus::ExecutionDispatched`) therefore classifies `active` forever.
  That is the zombie-`active` defect the ticket names (live instance observed
  `active: 76` with one execution running).
- `crates/dashboard/src/api.rs:892-1233` — `overview_json`: one `list()`
  snapshot, per-program boards, batched `heartbeats`/`stage_operations`/
  `fetch_spend` over `active_exec_ids` (`api.rs:995-1011`), then per-entry
  assembly. `needs_move` is pushed from `waiting_details` human-kind rows
  (`api.rs:1052-1074`), program awaiting-ratification (`api.rs:1076-1097`)
  and standalone `needs-move` entries (`api.rs:1149-1171`) with no
  pause/staleness bucketing.
- `crates/dashboard/src/api.rs:592-648` — `fn build_live_stage(ops, beats,
  now)`: an open `StageOperation` or a heartbeat younger than 900 s is the
  existing "live stage" signal, reused unchanged as the liveness evidence.
- `crates/dashboard/src/api.rs:42-60` — the existing batched SQL constants
  (`EVIDENCE_NEWEST_SQL`, `SPEND_SQL`, `PLANNING_SQL`) and the
  `.unwrap_or_default()` posture show the "one batched read, degrade to
  empty" convention this ticket follows; **no new SQL is added** by this
  change.
- `crates/dashboard/src/api.rs:969-978` — the standalone-ticket filter: a
  top-level `plan` run that belongs to no program is a ticket entry point.

## 2. Run inspector projection (to be extended)

- `crates/dashboard/src/api.rs:248-268` — `pub(crate) struct
  RunInspectorResponse { … children: Vec<SliceSummaryDto> … }`; `slices`,
  `slice_progress`, `total_spend_usd`, `slice_id`, `slice_index`,
  `slice_total` are added; `children` is preserved untouched.
- `crates/dashboard/src/api.rs:1541-1950` — `run_inspector_json`. The ticket
  read uses `state.store.show(&request_id)` (`api.rs:1545`), whose
  `RunDetail.events` carries `TimelineEvent::Stage { name, artifacts, .. }`
  (`crates/runs/src/lib.rs:2472-2490`), the only existing source of stage
  artifact digests. Children come from
  `state.store.dispatched_executions(&request_id)` (`api.rs:1861-1865`,
  `crates/runs/src/lib.rs:2053-2067`, dispatch order).
- `crates/runs/src/lib.rs:2031-2042` — `RunsStore::artifact(digest)` is the
  existing read-only CAS lookup (`SELECT content, media_type FROM artifacts
  WHERE digest = $1`); the dashboard already serves artifacts through it
  (`crates/dashboard/src/lib.rs:955`). Used unchanged for the `tickets`
  artifact (digest shape validated before the query).
- `crates/runs/src/lib.rs:288-311` — `RunSummary` carries `parent_request_id`
  (serde-skipped lineage, `:302`) and `workflow_type`; `workflow_type ==
  "plan"` is how a plan is recognised today (`api.rs:969-978`).

## 3. Slice artifact grammar (consumed, not changed)

- `crates/orchestration/src/execution/tickets.rs:279-290` — `pub fn
  members(parent_id, decomposition)`; `:374-439` `pub fn select_member`
  defines the member-heading grammar: preamble `# <PARENT>: ` then boundaries
  `# <PARENT>-<ASCII alphanumerics>: `. It is **exported** (`pub mod
  tickets;`, `crates/orchestration/src/execution/mod.rs:34`) and the
  dashboard already links `orchestration`.
- Two facts make the exported parser unsuitable as-is for a read-only
  display projection, and the ticket's bar intent names both of them
  explicitly ("fenced-block/duplicate/malformed slice parsing"):
  - it scans `text.split_inclusive('\n')` with no code-fence awareness
    (`tickets.rs:387-404`), so a `# <PARENT>-X: …` heading quoted inside a
    fenced code block becomes a phantom slice;
  - it fails closed on a duplicate identifier
    (`TicketsError::DuplicateMemberId`, `tickets.rs:414-419`) — the correct
    posture for dispatch, and the behaviour this projection keeps (duplicate
    ⇒ malformed ⇒ `slices: []`).
- Decision: `api.rs` implements a local **fenced-code-aware** parser over the
  same grammar (preamble-derived parent, `<PARENT>-<alnum>` member ids,
  `: ` title separator), and a unit test pins it to
  `orchestration::execution::tickets::members` on a clean decomposition so
  the two grammars cannot drift.

### Read budget

Stage artifact digests are only reachable through `RunsStore::show`
(`crates/runs/src/lib.rs:1673-1810`, the full evidence chain). The overview
therefore reads each standalone plan's `tickets` artifact with one `show()`
plus one `artifact()` per entry that carries evidence, and the run inspector
does the same for the inspected plan (or the inspected execution's parent)
only. No query is issued per slice, and the existing batched reads
(`list`, `stage_operations`, `stage_heartbeats`, `fetch_spend`,
`transcript_links`) still cover every per-child fact.

## 4. Workbench shell, script and stylesheet (to be extended)

- `crates/dashboard/src/lib.rs:123-180` — `pub fn router`: every route is
  registered with `get(...)` only (`:130-131` `/`, `/api/overview`; `:133`
  `/api/runs/{request_id}`; `:138-139` the two workbench assets). No route
  is added or changed by this ticket, and **`lib.rs` is not touched**.
- `crates/dashboard/src/lib.rs:787-792` — `workbench_page` checks database
  reachability through `state.store.spend()` before serving
  `templates/workbench.html` (it therefore answers 500, not 200, over an
  unreachable pool — relevant to how the fidelity tests reach the page).
- `crates/dashboard/templates/workbench.html:38-43` — `<main class="shell"
  id="app">` is the single mount `renderOverview`/`renderProgramView`
  replace wholesale; `:61-67` `#inspector-body` is replaced wholesale by
  `renderInspector`. Stable mounts are added beside/inside them, so the
  running strip, paused list and inspector rollup/slice lists keep their
  identity across 4 s polls instead of being rebuilt from markup strings.
- `crates/dashboard/assets/workbench.js:214-485` — `renderOverview` (string
  templates with `esc()`); `:546-850` `renderProgramView`; `:897-1117`
  `renderInspector`; `:108-115` `esc()`. Every fetch is a bare `fetch(url)`
  GET (`:154`, `:159`, `:870`, `:878`, `:1105`), and the poll loop is
  `:151-188`. The new projections are rendered with `createElement`/
  `textContent` instead.
- `crates/dashboard/assets/workbench.css:32-89` — the design tokens
  (`--bg/--surface/--border/--ink*`, `--amber*`, `--radius-*`, `--font-*`)
  the new classes are built from; `:488-540` the semantic pills
  (`done`/`active`/`attention`/`danger`/`muted`), `:1064-1150` the slice row
  and stage chips, `:1427-1434` `empty-state`.
- `crates/dashboard/tests/fidelity.rs:519-585` —
  `every_route_is_preserved_and_read_only` pins the route table's GET-only
  registration; `:176-255`
  `semantic_colors_are_reserved_for_verified_and_refusal_states` pins the
  emerald/vermilion allowlist on `assets/app.css` (workbench.css is outside
  that scan, but the new rules stay inside the palette anyway); `:320-354`
  `templates_never_paint_artifacts_with_verdict_colors` scans every
  template's `class="…"` attributes.
- `crates/dashboard/src/lib.rs:4862-4925` — the crate's established DB-free
  router test pattern (`offline_router()` over `read_only_pool` +
  `tower::ServiceExt::oneshot`, POST/PUT/PATCH/DELETE ⇒ 405).

## 5. Frozen contracts, locked files, and scope conflicts

- `.lockedfiles` globs — none of the files this ticket changes match a locked
  glob: `crates/dashboard/{src,assets,templates,tests}` and
  `docs/reports/MAMBO-4755-01-verified-facts.md` sit outside
  `contracts/schemas/*`, `contracts/tests/*`, `docs/policies/*`,
  `docs/architecture/adr/*`, `docs/architecture/reference-architecture.md`,
  `docs/critiques/*`, `docs/tickets/phase-1/*`, `.agent/workflows/*`,
  `.github/workflows/*`, `infra/plane-b/*`, `.lockedfiles`, `.gitignore` and
  `AGENTS.md`.
- **No frozen contract changes** are required: the ticket's projections are
  additive JSON fields on the dashboard's own wire DTOs, not on the frozen
  CLI DTOs (`crates/runs/src/lib.rs` is consumed, never modified).
- **No `lib.rs` method-rejection change is required.** The router already
  registers every route with `get(...)` only (`lib.rs:130-139`), so axum
  answers 405 to POST/PUT/PATCH/DELETE with no handler change; the ticket's
  read-only intent is satisfied without touching `lib.rs`.
- **No `mcp-operator` semantic consumer change is required**: the ticket adds
  no MCP tool and changes no shared read path (`crates/dashboard/src/transcript.rs`
  is untouched).
- **No new dependency, migration, or schema change**: the change uses only
  existing `crates/dashboard` dependencies (`axum`, `chrono`, `serde`,
  `serde_json`, `sqlx`), the existing `RunsStore`/`ArtifactStore` reads, and
  existing CSS custom properties.
- **Escalation:** none. Nothing in this ticket requires widening scope or a
  locked-file edit, so the implementation proceeds.

## 6. Verified-facts → implementation trace (for the reviewer)

| Ticket requirement | Where it lands | Where it is proven |
| --- | --- | --- |
| zombie `execution-dispatched` plan never `active`, never in `running_now` | `api.rs` `classify_plan_liveness`, `classify_standalone_liveness_status`, `is_executing_now` | `api::tests::zombie_execution_dispatched_plan_is_never_active`, `api::tests::executing_now_requires_in_flight_and_a_live_stage` |
| `running_now` per-item fields + ordering + empty state | `api.rs` `RunningNowDto`, `order_running_now`; `workbench.html` `#running-now-empty`; `workbench.js` `renderRunningNow` | `api::tests::running_now_is_ordered_newest_activity_first`; `fidelity.rs::the_workbench_template_carries_the_running_now_and_paused_mounts` |
| ordered `slices` / `slice_progress` / `total_spend_usd` on plan + overview | `api.rs` `parse_plan_slices`, `map_plan_slices`, `project_plan_slices`, `slice_child_facts` | `api::tests::parses_ordered_member_headings_from_a_tickets_artifact`, `…member_headings_inside_fenced_code_blocks_are_not_slices`, `…duplicate_member_headings_fail_closed_to_no_slices`, `…malformed_artifacts_degrade_to_empty_slices_and_plan_only_rollup`, `…slice_parsing_agrees_with_the_orchestration_parser`, `maps_slices_by_ticket_name_then_dispatch_order`, `projects_ordered_slices_with_progress_and_spend` |
| `slice_id`/`slice_index`/`slice_total` on child execution, null otherwise | `api.rs` `run_inspector_json` parent-slice mapping | same `map_plan_slices`/`parse_plan_slices` implementation as above |
| `needs_move` live-only, `paused_items` additive, `Show paused (N)` toggle | `api.rs` `classify_action_bucket`, `partition_action_items`; `workbench.js` `renderPausedItems` | `api::tests::paused_resolved_and_stale_actions_move_to_paused_items`; `fidelity.rs::the_live_projections_render_through_text_safe_dom_apis` |
| read-only, GET-only, no mutation controls | unchanged router (`lib.rs:130-139`); JS `renderRunningNow`/`fillSliceRows` | `fidelity.rs::every_projection_route_rejects_mutation_methods`, `fidelity.rs::the_workbench_script_only_issues_get_fetches` |

The pure projection scenarios live as `#[cfg(test)] mod tests` inside
`crates/dashboard/src/api.rs` because `mod api;` is crate-private and the
ticket keeps `lib.rs` out of scope; `tests/fidelity.rs` carries the served
contract (mounts, text-safe DOM rendering, GET-only fetch discipline, 405 on
every projection route) through the public `router`.
