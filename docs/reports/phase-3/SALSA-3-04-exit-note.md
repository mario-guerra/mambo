# SALSA-3-04 exit note — factory-wide daily spend ceiling

Audit remediation row 1.5 (W0-4): the factory now enforces a global daily
spend ceiling at the gateway admission seam. Admission reserves the
expected-case charge against a durable UTC-day ledger before any provider
work; a reservation that would exceed the ceiling is refused with a typed,
chain-visible outcome. The ceiling value lives in configuration only.

## What shipped (SALSA-3-04-02/-03/-04)

### Configuration and durable ledger (02)

- `[daily_ceiling] usd = 50.0` in `config/routing.v2.toml` (≈ 4–5 dogfood
  requests at the observed ~$10.72/request). `RoutingTable` parsing
  fail-closes at startup on a missing, zero, negative, or non-finite
  ceiling (`crates/model-gateway/src/routing.rs`); nothing is hardcoded.
- Migration `crates/model-gateway/migrations/0002_daily_spend_ledger.sql`
  creates `model_gateway_daily_spend(day DATE PRIMARY KEY, reserved_usd,
  attributed_usd, updated_at)` with non-negativity CHECKs and
  SELECT/INSERT/UPDATE grants to `factory_writer`; registered in the
  `salsa-cli migrate` REGISTRY (completeness test enforces this).
- `DailySpendLedger` trait with two implementations
  (`crates/model-gateway/src/ledger.rs`): `PostgresDailySpendLedger`
  (production; single-statement conditional-upsert CTE inside the existing
  `client.transaction()` convention, UTC day computed server-side) and
  `InMemoryDailySpendLedger` (tests only; injectable day source). Money
  stays `f64` USD / `DOUBLE PRECISION` end-to-end. No new dependencies.

### Admission, refusal typing, and telemetry (03)

- `Gateway::start_session` is now async: per-request budget admission
  first (a request-budget refusal consumes no ledger capacity), then an
  atomic reservation of `expected_case_usd × safety_factor` against the
  ceiling. Both production construction sites (orchestration planning and
  the execution facade wiring) pass a `PostgresDailySpendLedger` on its
  own connection; the stage-runner bridges the synchronous `FacadeAccess`
  seam via a stored runtime `Handle` (`GatewayFacadeAccess`).
- Refusal is `BudgetStop::DailyCeilingReached` — distinct from the
  per-request `AdmissionRefused` — and emits a `daily_ceiling_refusal`
  span event carrying the exhausted UTC day (`budget_clamp_truncation`
  precedent). Ledger persistence failure refuses admission too
  (`GatewayError::Ledger`, fail closed). No panics on any refusal path.
- Stage-runner taxonomy `BudgetDailyCeiling` → `FailBeforeInvocation`;
  the verdict loop reports `pre_invocation_budget_refusal` with the new
  taxonomy. On the planning path the workflow fails the request with
  `PlanningError::DailyCeiling`, whose stage record carries the greppable
  `factory-daily-ceiling:` defect string and types
  `pre_invocation_failure` as `budget-admission-refused` — the closed
  `pre_invocation_failure` contract enum's admission class; `contracts/*`
  is untouched.
- Reconciliation: each successful invocation moves the metered cost into
  `attributed_usd` and releases the matching reservation slice
  (`GREATEST(reserved − release, 0)` guard). In-flight sessions are never
  severed by the ceiling; it binds at admission only.

## Verification evidence (04)

All green on 2026-11-30 from `crates/`:

- DoD: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
  warnings`, `cargo test --workspace`.
- Mock-integration gateway suite (`cargo test -p model-gateway --features
  mock-integration`): exhausted ceiling refuses admission with the typed
  stop, performs no provider work, writes **no attribution row**, and
  emits the correlated span event; request-budget refusal stays distinct
  and consumes no ledger capacity; failing ledger fails closed; a
  successful invocation reconciles reservation → attributed spend.
- Pool-backed suite (`cargo test -p model-gateway --test ledger_postgres
  -- --ignored`, run against the live SF-1-04 dev stack): first
  reservation initializes the day row; inclusive ceiling boundary; **64
  concurrent reservations across 8 connections admit exactly the ceiling
  and never oversubscribe**; reservations survive a gateway restart
  (fresh connection still refuses); **UTC rollover restores capacity**
  (yesterday's exhausted row does not bind today); reconciliation
  semantics including the non-negative reservation guard.
- Evidence typing: `crates/orchestration/src/workflow.rs` tests prove a
  ceiling-failed stage records `budget-admission-refused` plus the
  `factory-daily-ceiling:` defect, while other no-invocation failures
  keep `dispatch-timeout`; the telemetry sink test proves the
  `daily_ceiling_refusal` event with its `utc_day` attribute.

Remediation row 1.5 is flipped to REMEDIATED (pending re-audit) in
`docs/audit/remediation-plan-2026-11-29.md` in this same commit.

## Honest limitations

- **No live refusal evidence record yet.** The row-1.5 evidence column
  asks for a live refusal record; producing one requires spending the
  factory to the $50 ceiling (or temporarily lowering it) on a dogfood
  run. That artifact is deferred to the next dogfood; until then the
  proof is the mock-integration and pool-backed suites above.
- **Pool-backed tests are opt-in** (`#[ignore]`, `FACTORY_*_DATABASE_URL`
  + the SF-1-04 stack), matching the evidence-store convention; CI runs
  the deterministic suites only.
- **Reservation stranding at UTC rollover is by design.** A session
  admitted late yesterday reconciles into today's row; yesterday's
  stranded reservation stays on the closed day (fail-closed, slightly
  conservative). Reservations released only by rollover mean a crashed
  gateway can pin capacity for the rest of the UTC day — acceptable at
  the current $50 / ~5-request scale.
- **Admission reserves the expected case, not the worst case.** Spend in
  excess of the reservation (up to each request's own budget clamp) is
  reconciled after the fact, so the attributed day total can modestly
  exceed the ceiling for already-admitted work; the ceiling bounds
  admission, not in-flight completion. The per-request budget module
  still bounds each session's absolute spend.
- **The in-memory ledger is non-durable by design** and exists only for
  tests and mock harnesses; production wiring constructs
  `PostgresDailySpendLedger` at both construction sites.
- **Two DB connections per gateway** (attribution + ledger) following the
  existing one-connection-per-concern precedent; connection pooling
  remains out of scope, as discovered.
