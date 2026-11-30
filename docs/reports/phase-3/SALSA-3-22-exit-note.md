# SALSA-3-22 exit note — dashboard ergonomics

Builder exit note for SALSA-3-22 (visual hierarchy, readable
identifiers, humane defaults). Implements exactly §5.1–§5.8 of
`SALSA-3-22-discovery.md` (architect-accepted at `c6ae962`). All
changes live in `crates/dashboard/**`; no manifest, `Cargo.lock`,
compose, Dockerfile, schema, SQL, or other-crate change.

## 1. What changed

| File | Change |
|---|---|
| `crates/dashboard/src/present.rs` | **new** — pure presentation helpers (`queue_class`, `verdict_class`, `short_request_id`, `ticket_stem`, `artifact_display`, `relative_age`, `format_usd`, `group_i64`), no I/O/clock/SQL, 10 unit tests beside them |
| `crates/dashboard/src/lib.rs` | `mod present`; handlers capture `Utc::now()` once per request **after** store reads (call count/order unchanged); view models gain display-only fields (`request_id_short`, `ticket_stem`, `queue_class`, `*_age`); `EventView` gains `stage: Option<StageView>` (Stage variant only — the six other variants keep their field vectors byte-identical in content and order); `SpendTotalsView` pre-formats `$`-cost and grouped tokens; 9 new rendered-HTML tests |
| `templates/base.html` | inline `<style>` block (§5.1 — no new route, dep, or `Cargo.lock` change); queue-depth chips become badges, inner text `in-flight: {{ … }}` unchanged |
| `templates/index.html` | shortened id link text (full id in `title` + href), ticket stems, queue/sub-status badges, relative ages with ISO `title`, `.num` right-aligned counts |
| `templates/detail.html` | header badges; `ol.timeline` with enhanced stage entries (prominent name, verdict badge, muted metadata, defects in collapsed `<details>`, artifact list with §5.3 shortening) and untouched generic `dl` field lists for non-stage variants |
| `templates/spend.html` | single hierarchical table (`spend-group` header rows / `spend-request` rows), separate emphasized grand-total table, `$`/grouped formatting |
| `tests/dashboard_postgres.rs` | two presentation-only assertion updates + local `grouped` helper (see §3) |

Zero JavaScript, zero `<script>`, zero external requests (enforced by a
new structural test on every page). Error pages (400/404/500) are
untouched string literals — byte-identical, as ratified. Routes, query
params, status codes, `/health` DB-independence, read-only pool,
one-unfiltered-list-per-page snapshot contract, hrefs, and SQL are all
unchanged (frozen-surface inventory, discovery §4).

## 2. Before/after rendered HTML (AC8)

Same fixture, same capture commands as the discovery baseline
(three-run universe at epoch base 1766992800; throwaway `postgres:16`,
baseline on `127.0.0.1:15991`, after-capture on `127.0.0.1:15992`;
containers removed afterward; live 15432 never touched).

| Page | URL | Before (bytes, sha256₁₂ @ c5ce4fb) | After (bytes, sha256₁₂) |
|---|---|---|---|
| index | `/` | 3157, `a4e7d41adc8f` | 6544, `4f135dcec4df` |
| filtered index | `/?queue=terminal` | 2446, `f6fce47d5584` | 5382, `e901220b4bdc` |
| filtered index (empty) | `/?queue=escalated` | 1818, `e1961fe0e423` | 4487, `222b03b8e7f0` |
| detail | `/runs/11111111-…-111111111111` | 3602, `78866ce25414` | 6824, `4008afee618e` |
| spend | `/spend` | 2533, `135b3ca61385` | 5621, `78f90a8cbb05` |

Growth is the inline stylesheet (~3.3 KB, shared markup) plus `title`
attributes carrying full identifiers/ISO instants. No external fetch
offsets it; pages remain single-request, 7 KB worst case.

Verified in the after-captures: shortened `11111111` link text with
full UUID in `title` and href; ticket stems with full path in `title`;
queue/sub-status/verdict badges; relative ages (`336d ago`) with ISO
`title`; stage timeline entry with `defects (2)` collapsed in
`<details>`; the two v0 artifacts rendered **unshortened** (v0 is free
text by contract); `$1.75` / `1,500` spend formatting; group →
request → grand-total hierarchy; error pages byte-identical.

## 3. Modified tests (all presentation-only, per ticket allowance)

| Test | File | Change | Justification |
|---|---|---|---|
| `detail_page_matches_the_library_show` | `tests/dashboard_postgres.rs` | `"stage —"` header assertion → `"event event-stage"` marker; `input_tokens.to_string()` → `grouped(…)` | stage header markup replaced by the §5.5 timeline entry; token counts render grouped per §5.6. Library-parity semantics unchanged — the assertions still compare rendered content against `RunsStore::show` output |
| `spend_page_matches_the_library_report` | `tests/dashboard_postgres.rs` | `totals.input_tokens.to_string()` → `grouped(…)` | grouped token rendering per §5.6; cost assertions unchanged (`{:.2}` substring holds inside `$…`) |
| `index_template_percent_encodes_links_and_escapes_html` | `src/lib.rs` | signature-only: `from_summary(&row)` → `from_summary(&row, test_now())` | `now` threading (§5.4); all three original assertions pass unchanged |
| `index_template_leaves_uuid_links_verbatim`, `generated_href_round_trips_through_axum_path_decoding` | `src/lib.rs` | signature-only, as above | hrefs frozen; assertions unchanged |

A local `grouped` helper was added to `dashboard_postgres.rs` because
the crate's presentation helpers are `pub(crate)` (discovery §5.8, as
ratified). Every other test — including all mutation/HEAD, status-code,
snapshot, pool, and source-guard tests — is unmodified.

New tests: 10 unit tests in `present.rs` (boundaries: 59s/1m, 59m/1h,
23h/1d, future→"just now", digest validation, v0 never shortened,
`$`/grouping, stem fallbacks) and 9 rendered-HTML tests in `lib.rs`
(badge classes per queue, short-text + full `title`/href retention,
ISO titles, verdict badge + `<details>` defects + artifact shortening,
v0-unshortened guard, all-7-variant visibility in library order, spend
hierarchy/formatting, inline-CSS/no-script/no-external-URL structural
check, empty states on all pages).

## 4. DoD results (from `crates/`)

| Check | Result |
|---|---|
| `cargo fmt --check` | clean |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo test --workspace` | **721 passed, 0 failed, 111 ignored** (gated) |
| gated dashboard DB suite (`--test dashboard_postgres -- --ignored`, throwaway postgres:16 on 15992) | **7 passed, 0 failed** |
| ajv suite (`contracts/tests && npm test`) | **195 passed, 0 failed** (71 + 71 + 48 + 5) |
| `docker compose config --quiet` (no-change regression, `infra/compose/`) | clean |

## 5. Operator-owned remaining work

1. **Redeploy the live dashboard** (`infra/compose/`): rebuild the
   dashboard image and restart the service so the live instance on
   8088 picks up the new templates. No config, env, schema, or port
   change is required.
2. **Browser visual verification** on the live instance: index badge
   colors, detail timeline with collapsed defects, spend hierarchy,
   and `title` hover for full identifiers — presentation judgment per
   AC8 rests with the operator.

## Live acceptance (architect, post-merge)

Recorded after rebuilding/redeploying the dashboard image at
`de5b2a0` against the live stack (127.0.0.1:8088):

- `/health` 200, `/` 200, `/spend` 200, `POST /` 405 — frozen surface
  intact.
- Index renders severity badges for all four queues
  (`queue-escalated`, `queue-in-flight`, `queue-awaiting-ratification`,
  `queue-terminal`) and relative ages (`45m ago`, `1h ago`); zero
  `<script>` tags served.
- Detail page for run `01a22e33-029b-7a94-b4c2-2d1d98d86fca` (this
  ticket's own plan run) renders `ol.timeline`, verdict badges
  (4 pass / 2 hold / 4 neutral), two collapsed
  `<details><summary>defects (1)</summary>` disclosures for the
  critique holds, and the full request id preserved in `title`.
- Spend page renders grouped currency (`$1.57`, `$1.14`, grand total
  `$2.71`).

Browser-level visual judgment (AC8 final word) rests with the
operator.
