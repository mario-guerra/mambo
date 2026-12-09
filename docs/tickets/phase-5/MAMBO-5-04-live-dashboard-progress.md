# MAMBO-5-04 — Live run progress on the dashboard: stage pipeline, liveness, and stuck detection

**Sprint:** 5 · **Priority:** P1 · **Effort:** M · **Status:**
MERGED (`735f427`) (operator release ruling 2026-12-03 permits phase-5 work via
delegated lanes while program 10 runs; the dashboard container is
redeployable independently of the planning-endpoint and may be
rebuilt when this lands)

**Depends on:** nothing in-phase, but serialized behind MAMBO-5-03 in
the lane queue (shared working tree). Reuses, never forks: the `runs`
crate's rollup queries (queue, sub_status, stage, attempts, verdict,
activity window) and the dashboard's existing design tokens and
templates.

**Spec basis:** operator directive (2026-12-03): "All I see are
cards, I have no idea if something is still running, how far along it
is, or if it's stuck. Updates are subtle and easy to miss." Dashboard
source guards are binding: the dashboard is READ-ONLY — `lib.rs`
forbids the substrings "update ", "insert ", "delete " anywhere in
the crate source including comments; all aggregation lives in SQL;
model routing names never appear in source. Stage budgets come from
`contracts/stages/*.v0.json` (read, never edited). Stage timeout
reality: probabilistic stages run up to 75 minutes.

## 1. Why

The factory's whole value proposition is observable autonomy; a
dashboard that cannot distinguish "working", "idle", and "wedged" at
a glance undercuts it. Every needed fact is already durable: the
evidence chain carries stage, attempt, verdict, and timestamps, and
the status rollup already derives queue and sub-status. What is
missing is presentation: a liveness signal, a stage-level progress
model, honest staleness, and updates a human can actually see.

## 2. Required change

1. **Read-only JSON status endpoint:** a dashboard route returning
   the run-list and run-detail progress model (derived via the `runs`
   crate queries; no new SQL verbs, SELECT only). Same data the HTML
   sees; no auth change; no caching beyond what exists.
2. **Client-side live updates, zero new dependencies:** a small
   vanilla-JS module (served by the dashboard itself, no npm, no CDN,
   no framework) polls the JSON endpoint every 5 seconds and patches
   the DOM in place. Page never full-reloads for updates. A visible
   header affordance shows liveness: a pulsing dot plus "LIVE —
   updated Ns ago"; if a poll fails, the dot turns amber and the
   label says "reconnecting"; JS-disabled browsers keep today's
   meta-refresh behavior as the fallback.
3. **Stage pipeline strip on every run card and the run detail:**
   the run's stage sequence rendered as labeled segments — planning:
   architect → critique → pm → tickets → happy-gate → product;
   execution: code → review → fix → test — each segment in one of the
   states done / active / held / escalated / pending, derived from
   durable records only. The ACTIVE segment pulses. Attempt counters
   render against the contract budget where one exists (e.g. "review
   2/3" from the stage contract's max_loops); a held verdict shows
   amber with the hold count.
4. **Honest elapsed and staleness:** every in-flight run shows "in
   <stage> for <duration>" and "last evidence <age> ago" as live
   relative times. Staleness is tiered and honest about what is
   knowable: age > 10 minutes renders a "quiet" badge; age past the
   75-minute stage ceiling renders a "stalled — exceeds stage
   timeout" badge in the alert color. The dashboard never claims a
   percent-complete for a probabilistic stage; within a stage it may
   show elapsed against the 75-minute ceiling as a thin time bar,
   labeled as elapsed time, not progress.
5. **Change visibility:** when a poll changes a card (new stage, new
   attempt, verdict, queue transition), the changed card gets a brief
   highlight animation (one pulse, ~1.5s, then settles); newest-first
   ordering is preserved everywhere (regression-guarded by the
   existing ordering tests).
6. **Design conformance:** everything uses the dashboard's existing
   design tokens and typography; the result must read as the same
   professional tool — calm, restrained, no spinners spinning for
   the sake of motion. Where this section is silent, choose the
   quieter option.

(amended 2026-12-06 — operator-guidance action banners, gap #94: run
01a24cee sat in `awaiting-ratification` with the operator unable to
tell whether automation was running or an action was owed.)

7. **Action banner:** every run card and the run detail render
   exactly one plain-language banner derived from the existing
   queue/sub-status classification, presentation only (queue
   semantics stay frozen, no classification or evidence change):
   - in-flight states: "system working — no action needed", naming
     the active stage;
   - `awaiting-ratification`: "waiting on operator — plan converged;
     ratify and dispatch: `mambo execute <request-id>`" with the real
     request id rendered;
   - `escalated`: "waiting on operator — review defects and resolve:
     `mambo escalation resolve <request-id> ...`" with the gate named;
   - terminal states: "ended — <outcome>" with the recorded outcome
     word (completed, rejected, abandoned).
   The three banner families are visually distinct (working / waiting
   on operator / ended) using existing design tokens only.

**Blast radius:** MEDIUM-LOW — dashboard crate, templates, one new
static JS asset, possibly additive `runs` query surface. No
orchestration, CLI, or schema changes. **Rollback:** revert + rebuild
the dashboard container; no stored data or migration.

## 3. Acceptance criteria

1. [ ] With a run in flight, the run list and run detail update in
   place within one poll interval of new evidence, with the visible
   LIVE indicator counting since the last successful poll; killing
   the dashboard's network shows the reconnecting state; JS disabled
   falls back to today's behavior.
2. [ ] The stage strip renders correct per-stage states for: a
   planning run mid-critique with one hold; a converged plan; an
   execution run mid-review at attempt 2 of 3; an escalated run —
   covered by template/unit tests over the progress model (fixture
   evidence, no live DB required beyond the existing PG test
   harness).
3. [ ] A run with no evidence for >10 minutes shows the quiet badge;
   past 75 minutes shows the stalled badge; both derive from record
   timestamps only and are tested.
4. [ ] No percent-complete claim appears for any probabilistic
   stage; the elapsed bar is labeled as elapsed time.
5. [ ] Dashboard source guards still pass: no forbidden SQL-verb
   substrings in crate source, SELECT-only queries, no routing model
   names, no new dependencies (Cargo.lock unchanged; no npm/CDN
   assets).
6. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`,
   plus the runs Postgres integration suite
   (`cargo test -p runs --test runs_postgres -- --ignored`).
7. [ ] Every queue/sub-status combination exercised by the AC2
   fixtures renders exactly one action banner of the correct family
   (working / waiting on operator / ended), with the ratification and
   escalation banners carrying the run's real request id — covered by
   the same template/unit tests.

## 4. Out of scope

- WebSockets/SSE (polling is pinned; revisit only if 5s polling
  proves inadequate in practice).
- Writing anything to the database from the dashboard.
- New spend analytics (shipped separately), publish/approve actions
  in the UI, or any operator verb — the dashboard stays read-only.
- Mobile layout work beyond not regressing current rendering.

## 5. Permitted new dependencies

None. The polling client is hand-written vanilla JS served as a
static asset from the dashboard crate.
