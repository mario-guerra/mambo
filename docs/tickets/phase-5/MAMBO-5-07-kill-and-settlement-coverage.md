# MAMBO-5-07 — Kill-switch coverage for every dispatch path; reservation settlement on every termination path

**Sprint:** 5 · **Priority:** P0 · **Effort:** L · **Status:**
MERGED (`04d5d77`) (dispatch gated: per the phase-5 README, nothing in this
phase dispatches while program 10 has a run in flight)

**Depends on:** nothing in-phase. Sibling precedents it must follow,
not fork: SALSA-3-28 (release-at-settlement: settlement awaited
inline, reconcile with the GREATEST over-release guard, FacadeEvent
observability, no logging dependency in `model-gateway`) and the kill
switch's fail-closed discipline (refuse rather than guess; every kill
appends evidence).

**Spec basis:** gap-ledger #78 and #80 — one family: every
termination path must be visible to the kill switch and must settle
its money. #78: 2026-12-03, execution e8e02778 (the MAMBO-10-02
resubmission) needed cancellation; `mambo kill` refused fail-closed
("no durable request envelope in the CAS"); the operator cancelled
invocation inv_19weMrVb… via the Restate admin API and stopped
sandbox containers by name; no kill evidence exists for it and plan
run 01a23def shows in-flight/execution-dispatched indefinitely. #80:
the same out-of-band cancellation leaked the execution's in-flight
stage reservations; the `model_gateway_daily_spend` 12-03 row closed
at $34.90 reserved / $38.58 attributed, and the next granted fix
stage was refused `stage-failure (BudgetDailyCeiling)` (seq 299) at
$73.49 of the $75.00 ceiling while real attributed spend was under
it. Frozen contracts and schemas conform-to, never change: if any
part of this design requires editing `contracts/schemas/*` or
`docs/policies/*`, STOP and escalate per the standing invariants.

## 1. Why

The emergency stop is the control an operator reaches for precisely
when the system is misbehaving. `mambo kill` resolves its target
exclusively through a `request-envelope.v0` document in the CAS
(`PostgresContextPort::resolve`,
`crates/salsa-cli/src/kill.rs:780-854`) and refuses fail-closed when
none exists (`crates/salsa-cli/src/kill.rs:1071`). But only the
planning-side `intake-classify` stage ever persists that artifact
(`crates/orchestration/src/workflow.rs:718-721`). Execution dispatch
— the shared tail of the server autonomy driver, `mambo execute`, and
`mambo execute --retry` (`prepare_member_dispatch`,
`crates/orchestration/src/autonomy/mod.rs:633-680`) — persists only
runs-index visibility (`record_dispatch`,
`crates/orchestration/src/execution/dispatch.rs:44`) and submits the
`ExecutionRequest` to ingress; no durable request envelope exists for
the execution request id until its terminal record. So a live,
spending execution is exactly the thing the kill switch cannot see,
and the only fallback (raw Restate cancel plus `docker stop`) leaves
no kill evidence, strands an orphaned `dispatched` operation row, and
pins the parent plan run at execution-dispatched.

The money half compounds it. Admission reserves
`expected_case_usd × safety_factor` against the factory-wide daily
ledger (`Gateway::start_session`,
`crates/model-gateway/src/lib.rs:211-233`, reached through
`GatewayFacade::register`, `crates/model-gateway/src/facade.rs:212`).
SALSA-3-28 releases the unspent remainder at settlement — but
settlement runs only inside the gateway process, at
`GatewayFacade::revoke` (`crates/model-gateway/src/facade.rs:271`)
and `shutdown` (`crates/model-gateway/src/facade.rs:311`). Kill the
process out-of-band and neither runs; the ledger is one aggregate row
per UTC day (`crates/model-gateway/src/ledger.rs:1-10`,
`crates/model-gateway/migrations/0002_daily_spend_ledger.sql:7`) with
no per-reservation identity, so nothing can tell which slice of
`reserved_usd` belongs to the dead execution, and the leak stands
until UTC rollover — starving same-day admission exactly when
operators are already handling an incident.

## 2. Required change

Two halves, one family; deliver in this order.

1. **Every dispatch path writes the durable envelope before the first
   stage runs (gap #78).**
   - `prepare_member_dispatch`
     (`crates/orchestration/src/autonomy/mod.rs:633`) persists the
     prepared `ExecutionRequest`
     (`crates/orchestration/src/execution/mod.rs:44`) to the CAS
     before returning, alongside the existing dispatch-visibility
     write and with the same fail-closed rule: a request that cannot
     be made durable is not submitted. Because every dispatch path —
     server driver, `mambo execute`, `mambo execute --retry` — shares
     this tail, all of them are covered by one change. The write is
     idempotent: re-preparing the same deterministic request id
     stores byte-identical content at the same digest.
   - Kill target resolution (`crates/salsa-cli/src/kill.rs:780-854`)
     learns the execution request shape: it resolves either a
     `request-envelope.v0` (planning) or a persisted
     `ExecutionRequest` (execution) by request id, keeping the
     existing strict decoding, exact-id match, and
     ambiguity-refusal semantics. The kill evidence record cites the
     resolved envelope's digest exactly as it does today for
     planning requests.
   - **A kill of a child execution also closes the parent plan run's
     queue state:** the persisted `ExecutionRequest` carries
     `planning_request_id`, so the kill flow records the child's
     termination such that the parent plan run's rollup leaves
     execution-dispatched instead of showing in-flight indefinitely.
     Derivation is from durable records only.
2. **Reservations carry identity and a lease; every termination path
   settles (gap #80).**
   - An additive migration in `crates/model-gateway/migrations/`
     introduces per-reservation rows: owning request id, reserved
     amount, remaining (unreleased) amount, and a liveness lease
     timestamp. `Gateway::start_session` writes the row at admission;
     every attribution/reconcile for the session refreshes its lease
     and decrements its remainder; SALSA-3-28 settlement closes it.
     The day-aggregate `model_gateway_daily_spend` row remains the
     admission authority and its fail-closed conditional
     check-and-increment (`crates/model-gateway/src/ledger.rs:70-83`)
     is unchanged; per-reservation rows reconcile INTO it only
     through the existing `DailySpendLedger::reconcile` path with its
     GREATEST over-release guard.
   - **Lazy reaping at the admission seam:** before evaluating the
     ceiling, `reserve` releases reservation rows whose lease has
     expired (the owning process died without settling), reconciling
     each released remainder into the day aggregate. The lease TTL is
     configurable with a default above the 75-minute stage ceiling,
     so a live stage between model calls can never be reaped, and a
     leaked reservation blocks admission for at most one TTL instead
     of until UTC rollover. No new process, no scheduler, no Restate
     dependency inside `model-gateway`.
   - **The kill path settles as part of teardown:** `mambo kill` of a
     request (including gap #78's newly covered executions) releases
     that request's open reservation rows under the same reconcile
     semantics (the GREATEST-guarded release into the day aggregate)
     and reports the released amount in the kill output, so an
     emergency stop returns its budget the moment the cord is pulled.
   - Observability follows SALSA-3-28's rule: reap and
     kill-settlement failures surface through the existing
     `FacadeEvent` buffer or the kill command's own output —
     `model-gateway` gains no logging dependency.

**Blast radius:** MEDIUM-HIGH — dispatch tail, kill resolution and
teardown, gateway admission seam, one additive migration. No schema
(`contracts/schemas/*`), policy, or stage-contract change; crate-local
migrations are not under any `.lockedfiles` glob. **Rollback:**
revert the commit; the new table is additive and ignored by reverted
code; persisted execution envelopes are inert CAS content.

## 3. Acceptance criteria

1. [ ] Every dispatch path persists the `ExecutionRequest` to the CAS
   before ingress submission; a test proves a dispatched-but-not-yet-
   terminal execution is resolvable by `mambo kill` and that a failed
   CAS write refuses the dispatch fail-closed.
2. [ ] `mambo kill <execution-request>` fences the invocation, stops
   the containers, appends kill evidence citing the resolved
   envelope digest, and closes the parent plan run's queue state; a
   test proves the parent rollup leaves execution-dispatched after a
   child kill, from durable records only.
3. [ ] Kill refusal semantics are preserved and tested: an unknown
   request id still refuses with the no-durable-envelope message; an
   ambiguous CAS match still refuses; already-terminal remains a
   no-op.
4. [ ] Admission writes a per-reservation row; settlement closes it;
   a test proves the day aggregate and the reservation rows stay
   consistent through admit → attribute → settle.
5. [ ] An expired-lease reservation is released by the next `reserve`
   call before the ceiling check: a test drives admit → simulated
   process death (no settle) → lease expiry → a second request is
   admitted where it would previously have been refused; a live
   (fresh-lease) reservation is never reaped.
6. [ ] `mambo kill` releases the killed request's open reservations
   and reports the released amount; a test proves same-day admission
   capacity returns immediately after a kill, without lease expiry.
7. [ ] No file under `contracts/schemas/*`, `docs/policies/*`, or any
   other `.lockedfiles` glob is touched; `model-gateway` gains no
   logging dependency.
8. [ ] `cargo fmt --check`, `cargo clippy --workspace --all-targets
   -- -D warnings`, `cargo test --workspace` green from `crates/`.

## 4. Out of scope

- Changing the day-aggregate ceiling semantics, the safety factor, or
  any admission formula — only reservation identity, release timing,
  and kill coverage change.
- A standalone reaper daemon or scheduler (lazy reaping at the
  admission seam plus kill-path settlement cover both leak shapes).
- Retroactive repair of historical leaked reservations or the
  stranded e8e02778 records (operator archaeology, not code).
- Kill coverage for non-request targets (programs, services) beyond
  what `kill --all` already correlates.
- Any Restate admin-API dependency inside `model-gateway`.

## 5. Permitted new dependencies

None.
