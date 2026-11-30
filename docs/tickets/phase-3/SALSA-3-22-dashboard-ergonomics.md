# SALSA-3-22 — Dashboard ergonomics: visual hierarchy, readable identifiers, humane defaults

**Sprint:** 3 / W3 · **Priority:** P1 · **Effort:** S · **Status:**
MERGED (discovery c6ae962, implementation de5b2a0)

**Depends on:** SALSA-3-19 (the dashboard being improved). Touches
`crates/dashboard/**` only (templates, embedded stylesheet, rendering
helpers, tests) plus `docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md §W3` (operator dashboard); operator
acceptance feedback 2026-11-30: the shipped dashboard is functionally
complete but "brutally basic" — unstyled tables, raw UUIDs, raw ISO
timestamps, full ticket paths, no visual hierarchy.

## 1. Why

The W3 dashboard (SALSA-3-19, MERGED) proved the read model end to
end, but its presentation imposes avoidable operator cost: every
identifier is rendered at full length, timestamps require mental
parsing, queue states are typographically identical regardless of
urgency, and critique defect text arrives as an undifferentiated
block. The operator asked for an ergonomics pass before W3 is
considered presentable. This is presentation-layer work only: the
read model, routes, and contracts are frozen and correct.

## 2. Required change

Within `crates/dashboard` only:

1. **Embedded stylesheet.** A single static CSS document served from
   the binary (new GET route `/assets/style.css` or inlined in
   `base.html` — discovery decides), no external requests, no
   JavaScript, no CSS framework. Typography, spacing, a restrained
   color system, and responsive table layout.
2. **Queue/status visual encoding.** Queue badges colored by
   severity: `escalated` red, `in-flight` blue,
   `awaiting-ratification` amber, `terminal` neutral gray; sub-status
   rendered as a secondary badge. The same encoding applies to the
   header counts, index rows, and detail header.
3. **Readable identifiers.** Request IDs render as a shortened prefix
   (first 8 hex chars) with the full UUID in the `title` attribute
   and in the link target (routes unchanged); ticket paths render as
   the file stem (e.g. `SALSA-3-19-dashboard`) with the full path in
   `title`; artifact digests render as `sha256:` + first 12 hex with
   full digest in `title`.
4. **Humane timestamps.** All timestamps render as relative age
   (`4m ago`, `2h ago`, `3d ago`) computed server-side at render
   time, with the exact ISO-8601 instant in `title`. Ages must be
   deterministic pure functions of (now, instant) with unit tests at
   the boundaries (59s/1m, 59m/1h, 23h/1d).
5. **Detail page timeline.** Stage events render as a vertical
   timeline: verdict badge (pass/go green, hold amber, fail/error
   red, report neutral), stage name prominent, per-stage spend and
   token counts as a muted metadata line, defect text inside a
   collapsed `<details>` element (plain HTML, no JS), artifact
   digests as a muted sub-list.
6. **Spend page.** Numeric columns right-aligned and
   locale-plain formatted (`$1.57`, `409,990`), group rows visually
   distinct from request subtotal rows, grand total emphasized.
7. **Empty states.** Each page renders an explicit empty-state
   message when there are no rows (no bare empty tables).

## 3. Acceptance criteria

- [ ] AC1: All four pages (`/`, `/?queue=…`, `/runs/{id}`, `/spend`)
  render with the stylesheet applied; zero external network requests
  (test asserts no `http(s)://` references in rendered HTML except
  `title`/text content); zero `<script>` elements.
- [ ] AC2: Queue badge color classes follow the severity mapping in
  §2.2 on index header, index rows, and detail header (template
  tests assert class presence per queue value).
- [ ] AC3: Request IDs, ticket paths, and artifact digests render
  shortened per §2.3 with full values preserved in `title`
  attributes and unchanged link targets (tests assert both short
  text and full `title`/href).
- [ ] AC4: Relative-age rendering is a pure function with boundary
  unit tests per §2.4; every rendered timestamp carries the exact
  ISO instant in `title`.
- [ ] AC5: Detail timeline renders verdict badges per §2.5 and wraps
  defect text in `<details>`; a run with critique defects (fixture)
  shows collapsed defects.
- [ ] AC6: The frozen SALSA-3-19 behavioral surface is unchanged:
  routes, query parameters, status codes (200/400/404/405/500),
  `/health` DB-independence, read-only pool, snapshot-consistency
  contract (one unfiltered `list` per page), and the
  mutation-method/HEAD tests all pass unmodified except where a test
  asserted exact HTML that legitimately changed (those updates must
  be presentation-only and called out in the exit note).
- [ ] AC7: Existing gated DB tests pass; `docker compose config`
  remains valid; no compose or Dockerfile changes are required (if
  the stylesheet is a new route, it is served from the binary).
- [ ] AC8: Exit note records before/after HTML size per page, the
  full list of modified tests with justification, and operator-owned
  remaining work (live redeploy + visual verification).

## 4. Out of scope

- Any change to `crates/runs`, `crates/salsa-cli`, or any non-dashboard
  crate; any schema, SQL, or read-model change.
- New routes beyond an optional static stylesheet route; any POST or
  mutation surface; any JavaScript, client-side state, auto-refresh,
  or polling.
- Charts, graphs, dark mode, user preferences, pagination, search, or
  filtering beyond the existing `?queue=` parameter.
- Authentication (loopback-only posture unchanged).
- Compose/Dockerfile changes.

## 5. Permitted new dependencies

None. askama templating and the existing workspace crates suffice;
the stylesheet is hand-authored static CSS embedded in the crate.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` (including
the gated dashboard DB suite against a throwaway postgres), plus the
ajv contract suite from `contracts/tests`. Operator performs live
redeploy and visual verification.
