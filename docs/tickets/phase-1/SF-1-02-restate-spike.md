# SF-1-02: Restate Rust SDK spike (timeboxed)

**Sprint:** 1 · **Priority:** P0 · **Effort:** M (timebox: 3 working days) · **Status:** DEFERRED UNTIL SF-1-01

## 1. Overview

ADR-0001 names Restate Rust SDK maturity as the decision's **#1 risk** and
mandates a P1-week-1 spike. Prove or disprove, with running code, that the
`restate-sdk` crate supports what the planning workflow needs. This ticket
produces **a report and a disposable prototype**, not production code.

## 2. Technical

Spec: ADR-0001 (decision, honesty note on SDK maturity, fallback), ref-arch
§8 (resilience expectations).

Prototype, in `crates/orchestration/examples/spike/` (or a scratch crate
under `crates/` deleted at ticket end — state which in the report):

1. A durable workflow handler with ≥3 sequential steps whose side effects
   are journaled (`ctx.run`) — kill the process between steps 2 and 3,
   restart, prove step 1–2 effects are not re-executed and the workflow
   completes.
2. A durable timer (sleep ≥60s) surviving process restart.
3. A loop with a bounded counter (models the critique→revise loop,
   `max_loops` 3) — prove journal replay does not re-run completed
   iterations.
4. Invocation idempotency: submit the same workflow key twice, prove single
   execution.
5. Service calls between two handlers (planning workflow → stage-runner
   service stub) with typed request/response.

Deliverable: `docs/reports/phase-1/SF-1-02-report.md` (reports dir is
writable; the ticket files themselves are T3-locked) with: SDK version
pinned; pass/fail per capability above with reproduction commands; sharp
edges found; **go/no-go recommendation**. If no-go, STOP after the report —
ADR-0001's fallback (TypeScript handler shim calling Rust stage binaries) is
an operator decision, not yours.

## 3. Validation

Each capability has a scripted reproduction (shell script or `cargo run`
invocation documented in the report) that the operator can re-run.

## 4. Acceptance criteria

- [ ] All five capabilities exercised with running code against a local
      Restate server (SF-1-04 stack or `restate-server` binary).
- [ ] Report committed with go/no-go and pinned SDK version.
- [ ] Prototype clearly marked disposable; no other crate imports it.
- [ ] Timebox respected: if blocked past 3 days, commit the report with
      findings-so-far and a no-go-yet status.

## 5. Dependencies

- Blocked by: SF-1-01. Blocks: SF-1-17 (planning workflow adopts the
  spike's patterns or the operator's fallback decision).

## 6. Cross-boundary impact

The report's go/no-go feeds SF-1-17. No contract impact.

## 7. Permitted new dependencies

`restate-sdk` (pin exact version), `tokio`, `serde`, `serde_json`,
`tracing`. Dev-only: none further.

## 8. Out of scope

Production workflow code; evidence integration; any gateway/model calls;
performance benchmarking beyond the capability checks.
