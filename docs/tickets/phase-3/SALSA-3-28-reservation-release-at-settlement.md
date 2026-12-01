# SALSA-3-28 — Release daily-ledger reservations at stage settlement

**Sprint:** 3 · **Priority:** P0 · **Effort:** S · **Status:** PLANNED

**Depends on:** SALSA-3-04 (the daily ceiling this ticket repairs).

**Spec basis:** gap ledger row #42; operator ruling 2026-12-01
("permanently parked requests blocking forward progress is a design
defect — address it, don't work around it"); ADR-0006 (budget
mechanisms); SALSA-3-04.

## 1. Why — stranded reservations convert the ceiling into an availability cliff

Stage admission (`Gateway::start_session`, reached through
`GatewayFacade::register`) reserves `expected_case_usd ×
safety_factor` against the factory-wide daily ledger
(`model_gateway_daily_spend`). As invocations attribute real cost,
`take_ledger_release` swaps reservation for attributed spend — but
when the stage ends, **the unspent remainder of the reservation is
never released**. It evaporates only at UTC day rollover
(`crates/model-gateway/src/ledger.rs`).

Consequence, observed live twice on 2026-12-01: requests that
escalated and were permanently parked kept their reservations all
day. By 15:19 UTC the ledger held $52.76 reserved against $21.84
actually spent — ~$31 belonging to dead requests — and the ceiling
(already operator-raised once that day) refused further admissions at
$0.00 marginal spend (escalations seq 51 and seq 75). The ceiling was
consumed by accounting, not by money.

## 2. Required change

In `crates/model-gateway`: when a stage's gateway session ends,
release the remaining (unconsumed) portion of its daily-ledger
reservation, so the ledger's `reserved_usd` reflects only live,
in-flight stages.

- Settlement points: `GatewayFacade::revoke` (the normal end of every
  stage window) and `GatewayFacade::shutdown` (which revokes any
  remaining registrations). Both must release each affected session's
  remaining `ledger_reserve_usd` via the existing
  `DailySpendLedger::reconcile` path (attribute `0.0`, release the
  remainder), which already guards against over-release with
  `GREATEST(reserved - x, 0)`.
- **Settlement is awaited inline, not spawned.** Make `revoke` an
  `async fn` (its callers run in async contexts) and `await` the
  reconcile before `revoke` returns; `shutdown` is already async and
  does the same for every remaining registration. Fire-and-forget
  `tokio::spawn` settlement is forbidden: a spawned task can be lost
  at process exit, which recreates this very bug. Take the session
  out of the registration map exactly once (double revocation settles
  nothing twice), and complete its settlement before `revoke`
  returns.
- **Reconciliation failures are observable.** Report a settlement
  reconcile failure through the existing `SpanSink` (the same
  mechanism admission uses for `DailyCeilingRefusal` span events —
  add a settlement-failure event variant), not `let _ =` discard and
  not a bare println.
- Attribution-time incremental release (`take_ledger_release`)
  remains exactly as is; settlement releases only what is left.
- A ledger persistence failure during settlement must not panic or
  abort revocation; log/span it and continue (the rollover backstop
  still exists). Admission remains fail-closed as today.

## 3. Acceptance criteria

1. [ ] After a stage session is revoked, the day's `reserved_usd` has
   been reduced by that session's unconsumed reservation remainder
   (reservation minus the sum already released by attribution), never
   below zero.
2. [ ] A session that attributed nothing releases its full
   reservation at revoke; a session that attributed more than its
   reservation releases nothing further (no negative release, no
   double release).
3. [ ] `GatewayFacade::shutdown` settles every still-registered
   session the same way.
4. [ ] Double revocation of the same registration does not release
   twice.
5. [ ] A `reconcile` failure at settlement is reported (span/log) but
   does not fail the revocation path.
6. [ ] Unit tests cover criteria 1–4 against the in-memory ledger,
   including the exhausted-reservation (attributed ≥ reservation → no
   further release) and zero-attribution (full release) edges.
7. [ ] A test with a failing ledger proves revoke and shutdown still
   complete AND the failure is visible via the recorded span events.
8. [ ] Settlement completion is asserted deterministically — revoke
   is awaited and the ledger state checked directly afterward; no
   `yield_now`/sleep-based scheduling assumptions.
9. [ ] Existing admission, invocation, and rollover behavior is
   unchanged; `cargo test --workspace` green.

## 4. Hard constraint — publishable through the current brace guard

SALSA-3-27 is not merged yet, so this candidate publishes through the
byte-counting brace guard. Every modified `.rs` file must keep equal
counts of raw `{` and `}` bytes (today: `lib.rs` 105/105, `facade.rs`
137/137, `budget.rs` 38/38, `ledger.rs` 60/60). Pair every
brace-bearing literal you add, or compensate inside a comment, and
verify with
`python3 -c "s=open('<file>','rb').read(); print(s.count(b'{'), s.count(b'}'))"`
before committing.

## 5. Out of scope

- Changing ceiling values, `routing.v2.toml`, or admission semantics.
- Request-level or plan-level budget bookkeeping (stage-granularity
  settlement makes it unnecessary).
- Backfilling or mutating existing ledger rows.
- Any change outside `crates/model-gateway`.

## 6. Permitted new dependencies

None.

## 7. Amendment — plan-shape rules (inherited from SALSA-3-25 §6 / SALSA-3-27 §7)

- **Every plan member must produce at least one commit beyond the
  pinned base.** Read-only or evidence-only members cannot be
  accepted; discovery happens inside the implementing member.
- **Maintain exactly one candidate commit at all times.** Apply later
  changes with `git commit --amend`; never stack a second commit.
  Configure git author identity before committing.
- Exit notes must not contain credential-shaped strings (no
  `scheme://user@host` URIs, even passwordless).

## 8. Done means

`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D
warnings`, `cargo test --workspace` all green from `crates/`; exactly
one commit, subject `SALSA-3-28: release daily-ledger reservations at
stage settlement`, no trailers.
