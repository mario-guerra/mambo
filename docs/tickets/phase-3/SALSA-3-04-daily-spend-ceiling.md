# SALSA-3-04 — Factory-wide daily spend ceiling

**Sprint:** 3 / W0 · **Priority:** P0 · **Effort:** M · **Status:**
MERGED (discovery b967498; implementation 65d7d00 — config-sourced
$50/UTC-day ceiling, durable atomic reservation ledger, typed
chain-visible refusal; live refusal evidence deferred to next dogfood
per exit note)

**Depends on:** nothing (parallel-safe with 01/03/05/07). Touches
`crates/model-gateway`, `config/routing.v2.toml`, and whichever
durable store the plan selects for the day's running total (the
factory Postgres is the obvious candidate — the gateway already holds
a `PgPool` seam via its callers; verify during planning).

**Spec basis:** audit row 1.5; remediation plan row 1.5; Phase-3 SCOPE
W0-4; ADR-0006 (thin model gateway: routing, budgets, attribution).

## 1. Why

Every existing budget control is request-scoped. Verified facts:
`crates/model-gateway/src/budget.rs` enforces `StageBudget` (per-stage
cost/wall-time) and `remaining_request_usd` (per-request), both
threaded through the facade
(`crates/model-gateway/src/facade.rs`). Nothing bounds the **sum
across requests**: N concurrent or sequential runaway requests can
each spend to their own cap. The Phase-2 exit dogfood alone cost
$10.72 across 18 attempts — a factory left polling an intake (W2)
needs a global ceiling before any front door opens.

## 2. Required change

1. **Config**: a `[ceiling]`-style section in `config/routing.v2.toml`
   with a daily USD limit (UTC day boundary). Absent or non-positive
   value fails closed at gateway startup — a factory without a
   configured ceiling refuses model calls (the audit's posture:
   fail-closed, not fail-open).
2. **Durable accounting**: the day's accumulated spend survives
   gateway restarts. Spend attribution already exists per call (ADR-
   0006 mechanism 2 cost arithmetic in `budget.rs`); the ceiling check
   folds those amounts into a durable per-day total keyed by UTC date.
3. **Enforcement point**: admission — a new stage/facade session is
   refused when the day's total has reached the ceiling, with a typed
   refusal distinct from per-request `BudgetStop::AdmissionRefused`
   (operators must be able to tell "this request is too expensive"
   from "the factory is done for today"). Mid-session calls may
   complete under their already-admitted stage budget: the ceiling
   gates admission, it does not sever in-flight work (the kill switch,
   SALSA-3-03, is the severing tool).
4. **Evidence/observability**: ceiling refusals appear on the evidence
   chain for the refused request (same pattern as existing budget
   refusals) and as a gateway span event (SALSA-2-21 telemetry
   conventions).

## 3. Acceptance criteria

1. [x] Unit tests: admission under the ceiling admits; at/over the ceiling
   refuses with the distinct typed refusal; the day rollover (UTC)
   resets the gate; missing/zero/negative config fails closed at
   startup.
2. [x] Restart durability test: accumulated spend is not forgotten across
   a gateway process restart (pool-backed test, same discipline the
   approvals/evidence crates already use).
3. [x] Concurrency: two sessions racing the last dollar cannot both be
   admitted past the ceiling (atomic read-check-reserve, test proves
   it).
4. [x] Remediation plan row 1.5 flipped to `REMEDIATED (pending
   re-audit)` with the refusal-test reference, in the same commit.
   The live refusal evidence record the plan's verification column
   names may be produced at the next dogfood and noted as pending in
   the exit note.
5. [x] DoD green from `crates/`.

## 4. Out of scope

Per-team/per-principal limits (gap ledger #29); monthly ceilings;
spend alerting/dashboards (W3); changing per-request or per-stage
budget semantics; any `contracts/*` change.

## 5. Permitted new dependencies

None expected. If durable accounting needs a migration, use the
ADR-0009 `salsa migrate` mechanism — a new migration file is not a
new dependency.
