# MAMBO-4757-01-ENGINEAUTONOMY — verified facts and implementation record

**Slice:** autonomous local publish, merge, mirror refresh, and next-slice
enqueue for MAMBO-4757-01 (`docs/tickets/autonomous-delivery/MAMBO-4757-01.md`).
**Verified against:** base commit `e829071d` (post-`MAMBO-4757-01-MERGEHELPER`).
**Method:** direct reading of the cited files plus the executed checks in §4.

## 1. Consumed seams (base tree)

- `crates/orchestration/src/engine.rs` — `auto_merge_after_execution` (base
  `:369-407`) returned the base outcome when `MAMBO_LOCAL_PUBLISH_REPO` was
  unset and otherwise called `auto_merge_take` directly. It never called
  `delivery::publish_execution`, never refreshed checkout mirrors, and never
  advanced a plan.
- `crates/orchestration/src/engine.rs` — `auto_merge_take` serializes
  main-touching attempts behind `engine_merge_gate()` and drives
  `delivery::delivery_auto_merge_once`.
- `crates/orchestration/src/engine.rs` — the execution-converged hook is
  reached from `drive_execution_run` / `drive_execution_resume_run` only when
  the response status is `converged`.
- `crates/delivery/src/lib.rs` — `publish_execution(pool, repository_root,
  publish_repository, request_id)` is the existing local publication path
  (whole-chain verification, identity policy, pinned scanner configuration).
- `crates/delivery/src/lib.rs` — `delivery_auto_merge_once` skips with
  `AutoMergeSkip::NotPublished` unless a `publication_records` row exists,
  which is why a standalone execution previously parked at
  `publication-parked`.
- `crates/delivery/src/lib.rs` — the error path of `publish_execution`
  surfaces scanner findings and declaration guard refusals as `Err(String)`.
- `crates/orchestration/src/autonomy/mod.rs` — `plan_autonomy_step` is the
  existing `policy/risk-tiers-v0` plan-approval path: it reads the plan tier,
  returns `AutonomyStep::AwaitingHuman` for T3, reconciles or mints the
  digest-bound reserved plan approval via `approve_plan_inner`, and prepares
  the next eligible member's deterministic `ExecutionRequest`.
- `crates/orchestration/src/autonomy/mod.rs` — direct read of
  `publication_records` (existing pattern) keeps the crate dependency
  direction intact.
- `crates/orchestration/src/execution/dispatch.rs` — `execution_dispatches`
  persists `planning_request_id` at dispatch time.
- `crates/run-state/src/lib.rs` — `RunStateStore::enqueue` is the existing
  next-slice enqueue API.
- **Checkout-mirror helper: absent.** No existing crate helper refreshes the
  local checkout mirrors under `MAMBO_CHECKOUT_ROOT` after a merge.
  `crates/orchestration/src/checkout.rs` only aligns one pinned checkout to a
  planning request's pinned commit (`align_pinned_checkout`) and reads fresh
  origin heads. Per the slice seam, this slice therefore owns a crate-internal
  refresh step (`engine::refresh_checkout_mirrors`).

## 2. Delivered implementation

- `crates/orchestration/src/engine.rs` — `autonomous_delivery_transition`:
  publish (only when `publication_needed`) → auto-merge → mirror refresh
  after a performed merge → plan advance. Every non-success path short-circuits
  before the later effects.
- `crates/orchestration/src/engine.rs` — `refresh_checkout_mirrors`: fetches
  the merged head from the local publication repository into every git clone
  under `MAMBO_CHECKOUT_ROOT` and checks it out detached; non-git entries are
  untouched; missing roots and malformed heads fail with named errors.
- `crates/orchestration/src/engine.rs` — `auto_merge_after_execution`: reads
  `publication_records` (publish when absent), resolves the planning request
  (explicit for execution runs, `execution_dispatches` for resumes; an
  absent dispatch row is the legacy no-op while a lookup or parse error
  fails closed and parks at `execution-advance-parked`), and maps failures
  to `DriveOutcome::Parked` after recording the failure once.
- `crates/orchestration/src/autonomy/mod.rs` — `PlanAdvance`,
  `apply_autonomy_step`, and `advance_plan_after_merge`: reuse
  `plan_autonomy_step` to reserve the next digest-bound approval and enqueue
  only a fresh `T0`–`T2` dispatch; `AwaitingHuman` (T3) and `Parked`
  enqueue nothing.
- `crates/orchestration/tests/autonomous_delivery.rs` — ordering, fail-closed
  stops, T3/no-enqueue, real Git mirror refresh, and end-to-end
  publish/merge/refresh/enqueue over the public seams.

## 3. Locked files and dependencies

- No path modified matches `.lockedfiles`.
- No new crate, dependency, table, or remote-publication fallback.

## 4. Verification executed

- `cargo test -p orchestration --test autonomous_delivery` — 13 passed.
- `cargo fmt --check` — clean.
- `cargo clippy --workspace --all-targets -- -D warnings` — see commit body.
