# MAMBO-5-12 — Unified pipeline run view: one page per ticket, plan through publish

**Sprint:** 5 · **Priority:** P0 · **Effort:** L · **Status:** MERGED (`9b29692`)

**Depends on:** MAMBO-5-10 (per-stage inspection — its routes and
rollups are the execution-plane half of this view). Touches
`crates/dashboard/**` and read-only additions in `crates/runs/**`.

**Spec basis:** operator directive (2026-12-07): "I want to be able to
inspect a full pipeline run from one interface with an excellent UI."
The current dashboard renders a planning run and its dispatched
execution run as two unrelated pages, joined only by a hash inside a
`consumer_key` — a split-brain presentation of what the operator
correctly understands as ONE ticket moving through ONE pipeline.

## 1. Why

The data model already knows the truth: execution `RunSummary` rows
carry `parent_request_id` (the planning request id), stage attempts
live in `execution_operations` keyed by the execution request id, and
the plan run's timeline records the dispatch. Only the presentation
splits the brain. An operator inspecting ticket X today must (a) know
that plan runs and execution runs are different things, (b) find the
child id embedded in an approval's consumer key, and (c) hand-navigate
to a second page. That fails the dashboard's own standard (SALSA-3-24:
answer the operator's question without archaeology) and it fails the
demo: the product's headline claim is end-to-end pipeline visibility.

## 2. Required change

### Part A — the unified run page

1. **One canonical page per pipeline.** The planning run's detail page
   becomes the pipeline page. When the plan has dispatched execution
   run(s), the page absorbs them: a single progress strip spanning
   BOTH planes and EVERY stage the pipeline ran — planning
   (intake-classify, prd-lint, architect, critique, revise, pm,
   tickets, happy-gate, product) and execution (code, test, review,
   fix, and their repeat cycles) — one "Stage attempts" section
   covering execution attempts, and one merged timeline. Visual plane
   separation (a labeled divider or grouped chips) is encouraged;
   separate pages are not.
2. **Deterministic stages are first-class.** The test gate and any
   other deterministic stage appear in the strip and the attempts
   history with the same prominence as agent stages — verdict, timing,
   and outputs — honestly labeled "no agent, no transcript" exactly as
   MAMBO-5-10 renders them at the drill-down level. The debug loop
   (test → fix → test …) must be legible as a loop: each test verdict
   adjacent to the fix attempt it provoked.
3. **Merged timeline.** Plan-run and execution-run evidence render in
   one timeline ordered by timestamp, each entry labeled with its
   plane. No entry currently rendered may be dropped.
4. **Unified spend.** One spend block: pipeline total plus a per-plane
   split (plan / execution), using the same attribution reads each
   page uses today.
5. **Re-arm generations.** When execution re-arms produced multiple
   generations (`retry_of` chains), the page renders each generation's
   attempts grouped and labeled, newest prominent — one page, full
   lineage, no hunting.

### Part B — no orphaned entry points

6. **Child URLs converge.** Visiting an execution run's URL must land
   the operator in the unified view (HTTP redirect to the parent page
   with a stage anchor, or an equivalent canonical banner + identical
   content). Existing per-stage routes (`/stages/{name}/attempts/{n}`)
   keep working unchanged — they are the drill-down level.
7. **Index collapses children.** The runs index shows ONE row per
   pipeline: child execution runs fold into their parent row, whose
   status reflects the furthest plane (an executing pipeline shows the
   execution sub-status, not "plan terminal"). Orphan execution runs
   (no resolvable parent) keep rendering as rows, flagged as orphans —
   never dropped. Queue tallies count pipelines consistently with the
   rows shown.

### Part C — quality bar

8. This is the demo-facing surface. Preserve the existing visual
   language (badges, chips, mono ids) but the hierarchy must read at a
   glance: pipeline → plane → stage → attempt. Zero dead links; every
   id rendered is either a link or explicitly terminal. Page remains
   server-rendered, bounded, and read-only (SELECT-only pool,
   no mutation surface) exactly like every existing dashboard route.

**Blast radius:** MEDIUM — dashboard presentation plus read-only query
additions; no schema changes, no writes, no new routes beyond
redirects. **Rollback:** revert the crate; data untouched.

## 3. Acceptance criteria

1. [ ] A plan run with a dispatched execution renders one page with
   both planes' stages in one progress strip; execution chips link to
   the existing per-stage views; a plan-only run renders unchanged.
2. [ ] The deterministic test stage appears in the strip and attempt
   history with verdict and timing; a fixture with two test→fix cycles
   renders the loop legibly (each test verdict adjacent to the fix
   attempt it provoked), with no stage of either plane omitted.
3. [ ] The timeline is merged and time-ordered with plane labels, and
   a fixture proves no evidence entry rendered by either old page is
   missing from the unified page.
4. [ ] Spend shows pipeline total and per-plane split, consistent with
   the two pages' previous totals on the same fixture.
5. [ ] The runs index shows one row per pipeline; a fixture with a
   plan + child execution shows exactly one row carrying the execution
   sub-status; an orphan execution still renders, flagged; tallies
   match the rows.
6. [ ] Requesting a child execution run's URL lands in the unified
   view (redirect or canonical-equivalent content, asserted); the
   per-stage drill-down routes are byte-stable on an
   execution-only fixture.
7. [ ] A multi-generation re-arm fixture renders all generations'
   attempts grouped on one page.
8. [ ] Full DoD green from `crates/` plus the dashboard Postgres
   integration suite under the `--ignored` gating convention; the
   mutation-rejection guard test extends to any new route.

## 4. Out of scope

- Client-side rendering frameworks, JS beyond the existing live
  polling script.
- Schema or evidence changes of any kind.
- MCP server changes (5-08/5-09 read the same stores independently).
- Editing or re-flowing the per-stage drill-down pages (5-10 owns
  that level).

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: the full DoD plus
`cargo test -p dashboard -- --ignored` against compose Postgres.
Manual smoke: open the MAMBO-10-01 pipeline (plan `01a24cee…`,
execution `aff7ce81…`) and verify the single-page arc: planning
stages, dispatch, code/review/fix attempts, publish, one timeline,
one spend block.
