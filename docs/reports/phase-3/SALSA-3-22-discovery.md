# SALSA-3-22 discovery — dashboard ergonomics (member 01)

Read-only discovery for SALSA-3-22 (dashboard ergonomics: visual
hierarchy, readable identifiers, humane defaults). No implementation
file changed in this commit; this report is the sole deliverable.

**Exact implementation ref:** `c5ce4fbc9e40ee82b75bb0da0de2c370af574300`
(branch `build/salsa-3-22`) — identical to the ref the converged plan
was analyzed against, so no target-ref delta re-analysis is required.
Every `file:line` citation below is at this ref.

## 1. File inventory — everything implementation will touch

Production sources (all under `crates/dashboard/**`, the only writable
code path per the ticket):

| File | Role | Citations |
|---|---|---|
| `crates/dashboard/src/lib.rs` | handlers, view models, templates structs, responses, unit tests | detailed below |
| `crates/dashboard/src/main.rs` | binary boot (env → runtime → lazy pool → serve) | `main.rs:14-59` — **not modified** |
| `crates/dashboard/templates/base.html` | layout, inline `<style>` (lines 7-24), nav, queue-depth header (lines 31-36) | modified |
| `crates/dashboard/templates/index.html` | runs table, filter links (lines 7-13), empty state (line 15) | modified |
| `crates/dashboard/templates/detail.html` | summary table (7-19), spend table (21-35), timeline loop (37-55) | modified |
| `crates/dashboard/templates/spend.html` | group sections (10-39), grand total (41-56) | modified |
| `crates/dashboard/src/present.rs` | **new** — pure presentation helpers + their unit tests | created |

Tests:

| File | Role | Impact |
|---|---|---|
| `crates/dashboard/src/lib.rs:665-911` (mod tests) | DB-free unit + offline-router tests | mostly unchanged; see §7 matrix |
| `crates/dashboard/tests/dashboard_postgres.rs` | gated DB suite (7 tests) | 2 assertions must change (§7) |
| `crates/dashboard/tests/boot.rs:76` | compiled-binary boot regression | unchanged |
| `crates/dashboard/tests/source_guard.rs:43,58` | no-SQL/no-sqlx tripwires | unchanged (scans `src/` + `templates/`; new `present.rs` is covered and must stay SQL-free — it will be) |

Key `lib.rs` symbols at the exact ref:

- Pool/router/handlers: `read_only_pool` lib.rs:62; `router` lib.rs:93
  (routes lib.rs:94-99); `health` lib.rs:120; `index` lib.rs:133;
  `run_detail` lib.rs:163; `spend` lib.rs:187.
- Queue plumbing: `parse_queue` lib.rs:215; `QueueDepths` lib.rs:220;
  `QueueDepths::tally` lib.rs:228.
- Formatting helpers: `ts` lib.rs:253 (RFC3339 seconds, Z); `opt_ts`
  lib.rs:257 (`-` when absent); `opt_text` lib.rs:261; `cost` lib.rs:265
  (`format!("{cost_usd:.2}")` — no `$`, no grouping).
- View models: `RunRowView` lib.rs:270 / `from_summary` lib.rs:283;
  `EventField` lib.rs:299; `EventView` lib.rs:305 / `from_event`
  lib.rs:336; `field` lib.rs:311; `spend_fields` lib.rs:315; `joined`
  lib.rs:326 (comma-joins lists, `-` when empty); `DetailView` lib.rs:505;
  `SpendTotalsView` lib.rs:522; `RequestSpendView` lib.rs:542;
  `SpendGroupView` lib.rs:547; `SpendReportView` lib.rs:553.
- Templates structs: `IndexTemplate` lib.rs:588; `DetailTemplate`
  lib.rs:596; `SpendTemplate` lib.rs:603.
- Responses: `render` lib.rs:612; `status_page` lib.rs:622;
  `bad_request_page` lib.rs:626; `not_found_page` lib.rs:635;
  `internal_error_page` lib.rs:644; `database_error_page` lib.rs:653.

Frozen `runs` DTO fields consumed (read-only; `crates/runs` is out of
scope): `Queue::as_str` runs/src/lib.rs:60-68 (`in-flight`,
`awaiting-ratification`, `escalated`, `terminal`); `SubStatus::label`
runs/src/lib.rs:139-153 (ten reserved labels + `EscalationGate(gate)`
verbatim); `RunSummary` runs/src/lib.rs:197-207; `RunSpend`
runs/src/lib.rs:957; `RunDetail` runs/src/lib.rs:993; `SpendReport`
runs/src/lib.rs:1002; `SpendGroup` runs/src/lib.rs:1010; `RequestSpend` runs/src/lib.rs:1019;
`EscalationDisposition` runs/src/lib.rs:1027; `TimelineEvent`
runs/src/lib.rs:1040-1110 (seven variants). Stage verdict vocabulary
(frozen by `contracts/schemas/evidence-envelope.v0.schema.json:83`):
`pass`, `fail`, `go`, `hold`, `report`. Stage `schema_version` is the
declaring record's string verbatim (runs/src/lib.rs:406-413):
`evidence-envelope.v0|v1|v2`. Every needed presentation input is present
in the frozen DTOs — **no `runs` change is required**.

## 2. Route → store → template data flow (current, frozen)

- `GET /` (`index`, lib.rs:133-156): parse `?queue=` **before** any DB
  access (unknown → 400, lib.rs:135-141); exactly one unfiltered
  `store.list` (lib.rs:142); `QueueDepths::tally` + filtered
  `RunRowView` rows from that single vector (lib.rs:146-151);
  `IndexTemplate` render.
- `GET /runs/{request_id}` (`run_detail`, lib.rs:163-182): non-UUID →
  404 before DB (lib.rs:167-169); `list` then `show` sequentially,
  either failing → generic 500 (lib.rs:170-178); `Ok(None)` → 404;
  `DetailTemplate` render.
- `GET /spend` (`spend`, lib.rs:187-200): `list` then `spend`,
  all-or-nothing 500; `SpendTemplate` render.
- `GET /health` (lib.rs:120-122): static `"ok"`, never touches state.

## 3. Current rendered representation (the "before")

Baseline fixture (documented in §6; three runs mirroring the gated
suite's `seed_universe`, dashboard_postgres.rs:291-307, plus declared
ticket paths and a stage carrying defects + artifacts):

- **Queue** — plain text cell, `Queue::as_str` verbatim
  (index.html:37, detail.html:12); header depths are plain `<li>`
  text `label: count` (base.html:32-35). No severity encoding anywhere.
- **Sub-status** — plain text cell (index.html:38, detail.html:13),
  `SubStatus::label` verbatim.
- **Stage verdict** — plain `<dd>` text inside the generic field list
  (detail.html:47-50); verdict and verdict_kind are just two of 13+
  uniform `dt/dd` rows (lib.rs:355-371 field order).
- **Artifact labels** — `joined(artifacts)` comma-string in one `<dd>`
  (lib.rs:366, detail.html:49): e.g.
  `sha256:aaaa…(64 hex), plan converged after 2 iterations`. Never
  shortened, no `title`, no per-item markup.
- **Defects** — `joined(defects)` comma-string in one `<dd>`
  (lib.rs:367, escalation variant lib.rs:433): an undifferentiated
  block, always expanded.
- **Timeline variants** — all seven (`stage`, `approval`,
  `consumption`, `escalation`, `disposition`, `unreadable-record`,
  `unattributed-stage-spend`, lib.rs:338-497) render through one
  uniform `<section class="event"><h3>{kind} — {at}</h3><dl>…` block
  (detail.html:42-53) in library order (`detail.events` iterated
  verbatim, lib.rs:515). Event `at` and all timestamps are raw ISO-8601
  (`ts`, lib.rs:253).
- **Identifiers** — request ids render full-length as link text
  (index.html:34: `href="/runs/{{ row.request_id|urlencode_strict }}"`,
  text `{{ row.request_id }}`); ticket paths full-length
  (index.html:36, detail.html:11); no `title` attributes anywhere.
- **Spend numbers** — `cost` = `{:.2}` without `$` (`1.75`); token
  counts ungrouped (`1500`); left-aligned (base.html:15 sets
  `text-align: left` for all th/td). Group totals are `<th>` cells in
  the body (spend.html:28-35); grand total is a separate plain table.
- **Empty states** — already present: `No runs in this view.`
  (index.html:15), `No timeline events.` (detail.html:39),
  `No attributed spend.` (spend.html:8), all `p.empty` (base.html:18).
- **`now` capture** — none: no wall-clock read exists anywhere in
  `src/` (verified: zero `now()`/`Utc::now` matches). Relative age is
  a new, additive concern.
- **External references / scripts** — none: zero `http(s)://` in
  templates, zero `<script>`.

## 4. Frozen behavioral surface (must not change)

Per SALSA-3-19-discovery.md §2-§7 / SALSA-3-19-exit-note.md (route
table + invariants), all verified at this ref:

1. **Routes & methods**: exactly `/health`, `/`, `/runs/{request_id}`,
   `/spend`, each `get()` only (lib.rs:94-98); POST/PUT/PATCH/DELETE →
   405 (test lib.rs:821); HEAD served by GET handlers with empty body
   (test lib.rs:840).
2. **Query params**: only `?queue=` with the four frozen spellings
   (lib.rs:215-217); unknown → 400 before DB (test lib.rs:863).
3. **Status codes**: 200 / 400 / 404 (non-UUID, unknown run, unknown
   path) / 405 / 500 (generic, DB detail to stderr only —
   lib.rs:644-655, test lib.rs:886).
4. **Call sequences**: index = one unfiltered `list`; detail = `list`
   then `show`; spend = `list` then `spend`; all-or-nothing 500s.
   Header counts and rows always derive from the same `list` vector
   (snapshot-by-construction, lib.rs:11-18 doc invariant).
5. **Pool**: `read_only_pool` (lib.rs:62-69) —
   `default_transaction_read_only = on`, 10s acquire timeout,
   `connect_lazy_with` (offline boot). Gated test
   dashboard_postgres.rs:522 proves PostgreSQL-level write rejection.
6. **`/health` DB-independence** (lib.rs:120, boot.rs:76).
7. **Totals**: SQL-produced aggregates rendered verbatim, never
   re-summed (lib.rs:501-504 doc, SpendTotalsView passthrough).
8. **Encoding**: askama auto-escape on all interpolations;
   `|urlencode_strict` on the one path-segment value (index.html:34,
   spend.html:21); round-trip test lib.rs:776.
9. **Error pages** (lib.rs:626-651): kept byte-identical — tests
   assert substrings `unknown queue filter`, `run not found`,
   `dashboard unavailable`; restyling them buys nothing and risks the
   frozen surface. **Decision: error pages unchanged.**
10. **`main.rs` boot order and env contract**: unchanged.

## 5. Resolved presentation decisions (implementation delta)

All decisions below are final; implementation (members 02-04) executes
them without further interpretation.

### 5.1 CSS: inline in `base.html` — no new route

The plan constrains the ticket's "or" to: extend the existing inline
`<style>` block, **base.html lines 7-24** (insertion point: replace
that block in place). `/assets/style.css` is **rejected** — no new
route, no `Cargo.lock` change, no new dependency, templates compile
into the binary (askama `#[template(path=…)]`, lib.rs:586-606), so the
stylesheet ships in the binary automatically and appears on every page
via `{% extends "base.html" %}`. Hand-authored CSS only: semantic badge
classes, timeline, muted metadata, numeric right-alignment, spend
hierarchy, empty states, responsive table overflow
(`overflow-x: auto` wrapper or `display:block` table), visible
`:focus-visible` outlines. No selector incorporates user-derived
values. Zero `<script>`, zero external URLs (asserted by new tests).

### 5.2 Severity color mapping (stable class names)

Helper `queue_class(queue: &str) -> &'static str` over the four frozen
spellings (exhaustive, falls back to neutral for impossibility):

| queue | class | color intent |
|---|---|---|
| `escalated` | `queue-escalated` | red |
| `in-flight` | `queue-in-flight` | blue |
| `awaiting-ratification` | `queue-awaiting-ratification` | amber |
| `terminal` | `queue-terminal` | neutral gray |

Applied as `<span class="badge {class}">` on: header depth chips
(base.html — static per-chip classes), index queue cells, detail
header queue cell. Sub-status renders as a secondary badge
(`badge badge-sub`), subordinate styling, label verbatim.

Verdict badge classes (detail timeline, stage events only):
`verdict-pass`/`verdict-go` → green, `verdict-hold` → amber,
`verdict-fail`/`verdict-error` → red, `verdict-report` and any other
value → neutral (`verdict-neutral`). (`error` is not in the frozen v0
verdict enum — contracts schema line 83 — but the ticket names it;
mapped defensively, costs nothing.)

### 5.3 Shortened identifiers (display text only; href/title full)

- **Request id**: display the first 8 characters **only when** the
  value's first 8 chars are ASCII hex digits (`[0-9a-f]`,
  case-insensitive) and the value is longer than 8 chars; otherwise
  display unchanged. Slicing is char-boundary-safe by construction
  (8 leading ASCII chars checked before slicing; non-ASCII input is
  left unchanged). Full original escaped value always in `title`;
  `href` stays `/runs/{{ request_id|urlencode_strict }}` — byte-
  identical to today.
- **Ticket path**: display `std::path::Path::file_stem` of the path
  (e.g. `SALSA-3-19-dashboard`) when non-empty, else the original
  unchanged; full original escaped path in `title`.
- **Artifact digest**: shorten **only** complete validated
  `sha256:` + exactly-64-lowercase-hex values **and only** when the
  stage event's `schema_version` is `evidence-envelope.v1` or
  `evidence-envelope.v2` → display `sha256:` + first 12 hex, full
  value in `title`. **v0 artifacts are never shortened** — including
  digest-shaped v0 text — because v0 `artifacts` are legacy free text
  (schema v0: unconstrained `array of string`,
  evidence-envelope.v0.schema.json:90); malformed digests, non-digest
  values, and uppercase-hex values render unchanged. No `sha256:`
  prefix is ever fabricated.

### 5.4 Relative age — pure function, boundaries fixed

`relative_age(now: DateTime<Utc>, instant: DateTime<Utc>) -> String`,
never reads the clock internally. `now` is captured **once per
request**, in each handler immediately after the store reads succeed,
and threaded into view-model constructors (`from_summary` /
`from_detail` gain a `now` parameter) — call count/order of store
methods unchanged.

| elapsed (now − instant) | output |
|---|---|
| negative (future instant) | `just now` |
| < 1s (sub-second) | `just now` |
| 1s..=59s | `{n}s ago` (59s → `59s ago`) |
| 60s..=3599s | `{n}m ago` (60s → `1m ago`, 3599s → `59m ago`) |
| 3600s..=86399s | `{n}h ago` (3600s → `1h ago`, 86399s → `23h ago`) |
| ≥ 86400s | `{n}d ago` (86400s → `1d ago`) |

Integer division, floor semantics. Unit tests at all four specified
boundaries (59s/1m, 59m/1h, 23h/1d) plus future and sub-second. Every
rendered timestamp keeps the exact ISO-8601 instant (`ts` output,
lib.rs:253 — unchanged format) in `title`. Timestamps inside timeline
*field lists* (`started_at`, `ended_at`, `granted_at`, …) keep ISO
text as the value (they are data, not ambient age); the per-event
header `at` and index/detail activity columns become relative.
`chrono` is already a direct dependency (dashboard/Cargo.toml:14) —
`signed_duration_since` suffices; **no new dependency**.

### 5.5 Timeline / badge / details markup

- Keep one loop over `run.events` in library order (lib.rs:515
  ordering preserved). `EventView` gains an `Option<StageEventView>`
  (populated only for `TimelineEvent::Stage`); non-stage variants keep
  the generic `<dl>` field list **unchanged in content and order**
  (lib.rs:379-497 field vectors untouched), each section gaining
  `class="event event-{kind}"` and a kind badge.
- Stage events render the enhanced treatment: vertical-timeline CSS on
  the event list; prominent stage `name`; verdict badge (§5.2);
  muted metadata line (spend `$`/tokens/invocations/attempts/plane);
  defects inside collapsed `<details><summary>defects (n)</summary>`
  with one `<li>` per defect (askama-escaped); artifacts as a muted
  `<ul>` sub-list, one `<li>` per artifact with §5.3 digest treatment;
  `schema_version`, `stage_id` (full, `title` not needed — muted),
  `started_at`/`ended_at` ISO in `title` with relative/ISO display.
- No JavaScript; `<details>` is the only disclosure mechanism.

### 5.6 Spend numeric formatting

- Money: `format_usd(cost_usd: f64) -> String` → `$` + grouped integer
  part + `.` + exactly two decimals (`$1.57`, `$1,234.56`). Negative
  values (impossible from SQL sums of non-negative costs, but total):
  `-$0.12` form.
- Integers: `group_i64(n: i64) -> String` → thousands separators
  (`409,990`; `-1,234` for negatives). Std-lib implementation
  (digit-chunking over the decimal string) — **confirmed: no locale
  dependency is needed for locale-plain grouping**.
- All numeric cells right-aligned (CSS class `num`); ticket group
  header rows, per-request rows, and the grand total visually distinct
  (`spend-group`, `spend-request`, `spend-grand-total` classes). The
  SQL-provided zero grand total (`RunSpend::zero` semantics,
  runs/src/lib.rs:969-977) renders as `$0.00` with the existing
  "No attributed spend." empty state preserved.

### 5.7 Empty states

Keep the three existing explicit messages (§3) verbatim; style
`p.empty` more prominently. No page renders a bare empty table today;
none will after.

### 5.8 Helper placement and signatures (new `src/present.rs`)

`pub(crate) mod present` (declared in lib.rs), pure functions only, no
I/O, no clock, no SQL (source_guard.rs scans will pass):

```text
queue_class(&str) -> &'static str
verdict_class(&str) -> &'static str
short_request_id(&str) -> String        // §5.3 rule
ticket_stem(&str) -> String             // §5.3 rule
artifact_display(&str, schema_version: &str) -> (String, String) // (display, full)
relative_age(DateTime<Utc>, DateTime<Utc>) -> String
format_usd(f64) -> String
group_i64(i64) -> String
```

Unit tests live beside them in `present.rs`.

## 6. Baseline rendered-HTML evidence (AC8 "before")

Reproducible capture at `c5ce4fb…` (commands run verbatim during this
discovery; throwaway `postgres:16` on `127.0.0.1:15991`, never the
live stack on 15432; container removed afterward):

```sh
docker run -d --name salsa322-baseline-pg -e POSTGRES_PASSWORD=scratchpw \
  -p 127.0.0.1:15991:5432 postgres:16
docker exec salsa322-baseline-pg psql -U postgres \
  -c "CREATE ROLE factory_migrate LOGIN PASSWORD 'pw'" \
  -c "CREATE ROLE factory_writer LOGIN PASSWORD 'pw'" \
  -c "GRANT USAGE, CREATE ON SCHEMA public TO factory_migrate" \
  -c "CREATE DATABASE salsa322_baseline OWNER factory_migrate"
# apply, as factory_migrate: evidence 0001, intake 0001 + 0002,
# approvals 0001, model-gateway 0001 (same set the gated suite uses,
# plus intake 0002 so declared ticket paths render)
# seed: the gated suite's three-run universe
# (dashboard_postgres.rs:291-307 — terminal/in-flight/awaiting at
# epoch base 1766992800) with declared_ticket_path set for the two
# intake rows and the terminal stage carrying two defects and two
# artifacts (one 64-hex sha256-shaped, one free text); two attribution
# rows (1000/200/$1.25 + 500/100/$0.50) on stage
# 019b0000-0000-7000-8000-0000000000d1
cargo build -p dashboard   # from crates/
FACTORY_WRITER_DATABASE_URL=postgres://factory_writer:pw@127.0.0.1:15991/salsa322_baseline \
  SALSA_DASHBOARD_PORT=18089 ./target/debug/dashboard &
curl -s http://127.0.0.1:18089/… > page.html && wc -c page.html
docker rm -f salsa322-baseline-pg
```

| Page | URL | Bytes | sha256 (first 12) |
|---|---|---|---|
| index | `/` | 3157 | `a4e7d41adc8f` |
| filtered index | `/?queue=terminal` | 2446 | `f6fce47d5584` |
| filtered index (empty) | `/?queue=escalated` | 1818 | `e1961fe0e423` |
| detail | `/runs/11111111-1111-7111-8111-111111111111` | 3602 | `78866ce25414` |
| spend | `/spend` | 2533 | `135b3ca61385` |

Structure (verified in the captures): raw UUIDs as link text; full
ticket paths; raw ISO timestamps; plain-text queue/sub-status; the
stage event as 18 uniform `dt/dd` rows; artifacts/defects as
comma-joined single `<dd>` blocks; spend as left-aligned `1.75` /
`1500`. Gated DB suite at this ref against the same throwaway
PostgreSQL: **7 passed, 0 failed** (fixture availability and capture
repeatability confirmed).

## 7. Test-impact matrix

| Test | File:line | Impact |
|---|---|---|
| `parse_queue_accepts_exactly_the_four_frozen_spellings` | lib.rs:687 | unchanged |
| `tally_counts_every_queue_including_zero` | lib.rs:702 | unchanged |
| `filtering_preserves_list_order_and_drops_nothing_else` | lib.rs:717 | unchanged |
| `index_template_percent_encodes_links_and_escapes_html` | lib.rs:735 | **assertion review**: href assertion unchanged; the escaped-`<script>` ticket-path assertion continues to hold via the `title` attribute (full escaped path); display text becomes the stem — presentation-only update if the substring position assumption breaks |
| `index_template_leaves_uuid_links_verbatim` | lib.rs:760 | unchanged (href frozen) |
| `generated_href_round_trips_through_axum_path_decoding` | lib.rs:776 | unchanged (href frozen) |
| `mutation_methods_are_rejected_on_every_route` | lib.rs:821 | unchanged |
| `health_is_database_independent_and_serves_head` | lib.rs:840 | unchanged |
| `invalid_queue_filter_is_a_400_before_any_database_access` | lib.rs:863 | unchanged (error page frozen) |
| `malformed_run_id_is_a_404_before_any_database_access` | lib.rs:874 | unchanged |
| `database_failures_are_all_or_nothing_500s` | lib.rs:886 | unchanged |
| `unknown_paths_are_404` | lib.rs:908 | unchanged |
| `index_serves_counts_and_rows_from_the_same_snapshot` | dashboard_postgres.rs:334 | **update**: `in-flight: 1` depth-chip text assertions must track the new badge markup; row-id assertions hold via href/title |
| `filtered_view_keeps_full_header_counts_from_one_list` | dashboard_postgres.rs:377 | **update**: same depth-chip text; `!page.contains(RUN_IN_FLIGHT)` still holds (row absent entirely) |
| `detail_page_matches_the_library_show` | dashboard_postgres.rs:404 | **update**: `"stage —"` header assertion tracks new timeline markup; `{:.2}` cost substring remains inside `$…`; token count assertions must track grouping |
| `unknown_but_well_formed_run_id_is_404` | dashboard_postgres.rs:442 | unchanged |
| `index_links_resolve_to_the_matching_detail_page` | dashboard_postgres.rs:457 | unchanged (hrefs frozen) |
| `spend_page_matches_the_library_report` | dashboard_postgres.rs:487 | **update**: cost/token formatting assertions track `$`/grouping; depth chips as above |
| `dashboard_pool_cannot_write_while_the_writer_pool_can` | dashboard_postgres.rs:522 | unchanged |
| `compiled_binary_boots_with_lazy_unreachable_store` | boot.rs:76 | unchanged |
| `production_sources_contain_no_mutation_sql` | source_guard.rs:43 | unchanged (new sources must comply) |
| `production_sources_issue_no_direct_sqlx_queries` | source_guard.rs:58 | unchanged |

Every "update" row is presentation-only (exact-HTML assertions tracking
restyled markup); each will be listed with justification in the exit
note per AC6/AC8. New tests to add (member 04): helper boundaries
(§5.4, §5.3, §5.6), badge-class presence per queue value (AC2),
short-text + full-`title`/href retention (AC3), ISO `title` on
timestamps (AC4), verdict badges + `<details>` defects (AC5),
zero-`<script>` and no-external-resource structural checks (AC1),
empty states, spend hierarchy markup.

## 8. `.lockedfiles` audit — every prospective path

`.lockedfiles` globs at this ref: `contracts/schemas/*`,
`contracts/tests/*`, `docs/policies/*`, `docs/architecture/adr/*`,
`docs/architecture/reference-architecture.md`, `docs/critiques/*`,
`docs/tickets/phase-1/*`, `.agent/workflows/*`, `.github/workflows/*`,
`infra/plane-b/*`, `infra/plane-b/sudoers.d/*`, `.lockedfiles`,
`.gitignore`, `AGENTS.md`.

| Prospective path | Locked? |
|---|---|
| `docs/reports/phase-3/SALSA-3-22-discovery.md` (this file) | no — approved reports path |
| `docs/reports/phase-3/SALSA-3-22-exit-note.md` | no — approved reports path |
| `crates/dashboard/src/lib.rs` | no |
| `crates/dashboard/src/present.rs` (new) | no |
| `crates/dashboard/templates/{base,index,detail,spend}.html` | no |
| `crates/dashboard/tests/dashboard_postgres.rs` | no |

No manifest, `Cargo.lock`, compose, Dockerfile, schema, SQL,
migration, or non-dashboard-crate change is required or planned.
`docker compose config --quiet` will be run as a no-change regression
check only.

## 9. Verdict

**GO.** The exact ref matches the plan's analysis ref; every
presentation requirement is satisfiable inside `crates/dashboard/**`
with zero dependency, route, store, DTO, or contract changes; every
prospective path is writable; baseline evidence is captured and
repeatable. No escalations.
