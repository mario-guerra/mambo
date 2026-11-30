# SALSA-3-16 — intake-server boots its runtime before its store (E3-08)

**Sprint:** 3 / W1 · **Priority:** P0 · **Effort:** S · **Status:**
PROPOSED

**Depends on:** SALSA-3-12 (merged). Touches `crates/intake` only.

**Spec basis:** escalation E3-08 (`docs/reports/phase-3/escalations.md`);
reference architecture fail-closed intake posture.

## 1. Why

The SALSA-3-12 durable-intake code is merged but cannot be deployed:
the rebuilt intake image crash-loops at startup. `intake-server.rs`
has a synchronous `main` (`crates/intake/src/bin/intake-server.rs:16`)
that calls `IntakeState::from_env`
(`crates/intake/src/bin/intake-server.rs:25`) — which reaches
`sqlx`'s `connect_lazy` (`crates/intake/src/lib.rs:254-255`), spawning
a background task that requires a live Tokio reactor — *before* the
Tokio runtime is constructed and entered
(`crates/intake/src/bin/intake-server.rs:30`). The process panics with
`this functionality requires a Tokio context` before binding its
socket. No existing test boots the real server binary: unit tests
construct their own runtime, and the Postgres integration tests are
env-gated `#[ignore]`. Until this merges, the deployed intake runs
rolled-back pre-3-12 code and E3-01 remains effectively unremediated.

## 2. Required change

1. The server binary MUST construct (and enter) its Tokio runtime
   before any store construction: `IntakeState::from_env` runs inside
   the runtime context, then `intake::serve` is awaited on the same
   runtime.
2. A regression test MUST boot the real compiled `intake-server`
   binary (e.g. via `CARGO_BIN_EXE_intake-server`) with a syntactically
   valid `FACTORY_WRITER_DATABASE_URL` pointing at an unreachable
   address and the remaining required env set, and assert the process
   survives startup long enough to answer its health endpoint (or at
   minimum does not exit within a bounded window). The test MUST fail
   against the current `main` ordering and MUST NOT require a live
   database (`connect_lazy` does not dial at construction).
3. The test MUST be unconditionally run (not env-gated), offline, and
   leave no residue (no containers, no database writes — per E3-06
   rules it must not touch the `factory` database).

## 3. Acceptance criteria

1. [ ] `cargo build --release --package intake --bin intake-server`
   succeeds and the binary, started with valid env, binds its socket
   and serves `/health` (manual verification recorded in the exit
   note is sufficient; the automated test of AC2 is the gate).
2. [ ] The new boot regression test exists, runs in the default test
   invocation, demonstrably fails on pre-fix code (evidence in the
   exit note: the panic message observed when the fix is reverted),
   and passes post-fix.
3. [ ] No behavior change to admission, store semantics, idempotency,
   or HTTP surface: the diff is confined to binary startup ordering
   plus the new test.
4. [ ] DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`.
5. [ ] Exit note in `docs/reports/phase-3/` records the defect, the
   fix, and the revert-proof test evidence.

## 4. Out of scope

- Rebuilding or redeploying the Docker image (operator/ops step,
  tracked by E3-08 closure and gap #34).
- Any change to `IntakeStore`, admission semantics, migrations, or
  the HTTP API.
- Deploy-on-merge automation (gap #34).
- Health-endpoint enrichment (e.g. reporting store connectivity).

## 5. Permitted new dependencies

None. The boot test uses std process spawning and existing dev
dependencies only.
