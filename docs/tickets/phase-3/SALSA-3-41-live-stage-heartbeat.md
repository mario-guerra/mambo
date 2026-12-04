# SALSA-3-41 — Live stage heartbeat and operation timeline on the dashboard

**Sprint:** 3 / W3 · **Priority:** P1 · **Effort:** S · **Status:** MERGED (`46d64af`)

**Depends on:** SALSA-3-19 (dashboard), SALSA-3-22 (ergonomics),
SALSA-3-33 (work-item status). Touches `crates/dashboard/**` only
(read model additions, templates, tests) plus `docs/reports/phase-3/`.

**Spec basis:** `SCOPE.md §W3` (operator dashboard); operator
acceptance feedback 2026-12-03: during execution d319d597 (the first
Claude-harness code stage) the dashboard showed no change for 17+
minutes while the stage was demonstrably alive — `model_gateway_attribution`
recorded 106 completed model calls ($4.81) over that window at a
~20-second cadence. "Waiting 17+ minutes with no update sucks."

## 1. Why

Every signal the dashboard renders today is a *durable* signal:
evidence envelopes land at stage boundaries and `execution_operations`
rows land at operation boundaries. A probabilistic execution stage is
the longest-running unit in the factory (30–40 minutes observed) and
emits neither until it closes, so the operator stares at a frozen page
exactly when the most expensive and most failure-prone work is
happening. Meanwhile the attribution store already carries a
near-real-time heartbeat for every open stage: one row per completed
model call with model, cost, tokens, and timestamp. The gap is purely
a read-model and presentation gap — no new plumbing, no new writers,
no schema change.

## 2. Required change

Within `crates/dashboard` only:

1. **Attribution heartbeat read.** The read model gains a SELECT-only
   batched read over `model_gateway_attribution` for the set of
   non-terminal runs the index/detail already fetches: per
   `(request_id, stage_id)` — call count, summed `cost_usd`, the
   `model` value, and `max(recorded_at)`. Same read-only pool, same
   snapshot-consistency posture as existing reads (one batched query
   per page render, no N+1).
2. **Index live-activity cell.** In-flight runs render a heartbeat
   summary in the existing row layout: current open stage (from the
   progress view), call count, spend, and relative last-activity age
   (`active 12s ago`), using the SALSA-3-22 relative-age function.
   Terminal runs render nothing new.
3. **Detail page heartbeat.** The open stage on the run detail page
   renders a heartbeat line: model, calls, spend, tokens if cheaply
   available, last-activity age. Closed stages are unchanged (their
   durable rows already carry final spend).
4. **Stalled-stage indicator.** A pure function of
   (now, last_activity) classifies an open stage with a heartbeat as
   `active` (< 2m since last call) or `stalled` (≥ 2m), rendered as a
   badge using the existing severity color system (stalled = amber).
   An open stage with zero attribution rows yet renders `starting`.
   Thresholds are constants with boundary unit tests.
5. **Operation timeline.** The run detail page renders the
   `execution_operations` rows the read model already fetches as a
   per-stage vertical timeline (operation name, relative age, outcome
   if recorded), giving the operator provisioning/launch visibility
   between dispatch and first model call. Reuse the SALSA-3-22
   timeline presentation idiom.
6. **Refresh semantics unchanged in kind.** The existing
   auto-refresh/progress-fingerprint mechanism must consider
   heartbeat changes material (a new attribution row for a rendered
   run changes the fingerprint) so the live client actually repaints;
   polling cadence stays as-is.

## 3. Acceptance criteria

- [ ] AC1: With a fixture run mid-stage (attribution rows present, no
  terminal envelope), the index row and detail page render call
  count, spend, model, and relative last-activity age; with zero
  attribution rows the stage renders `starting`.
- [ ] AC2: The heartbeat read is one batched SELECT per page render
  over exactly the rendered run ids (test asserts query count /
  shape), on the existing read-only pool.
- [ ] AC3: Stalled classification is a pure function with boundary
  tests at 1m59s/2m00s; the badge appears only for open stages.
- [ ] AC4: The operation timeline renders all `execution_operations`
  rows for a fixture run in order with relative ages; runs without
  operations render the existing layout unchanged.
- [ ] AC5: The progress fingerprint changes when a new attribution
  row lands for a rendered in-flight run (test asserts fingerprint
  inequality before/after insert).
- [ ] AC6: Frozen dashboard surface unchanged: routes, query params,
  status codes, `/health` DB-independence, read-only pool, zero
  `<script>` beyond whatever the existing live client already ships;
  all existing dashboard tests pass unmodified except presentation
  asserts that legitimately changed (called out in the exit note).
- [ ] AC7: Full DoD green from `crates/` including the gated
  dashboard DB suite.

## 4. Out of scope

- Any write path, new table, migration, or change outside
  `crates/dashboard`; streaming the agent transcript (SALSA-3-42);
  websockets/SSE; per-call drill-down pages; charts; pagination.
- Any change to attribution producers or the gateway.

## 5. Permitted new dependencies

None.

## 6. Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace
--all-targets -- -D warnings`, `cargo test --workspace` (including the
gated dashboard DB suite). Operator performs live redeploy during an
in-flight run and confirms the heartbeat ticks without a stage
boundary.
