# SF-1-02 — Restate Rust SDK spike report

**Date:** 2026-11-17

**Recommendation:** **GO** for the Phase 1 planning workflow, with the sharp edges below carried into SF-1-17.

## Scope and versions

The disposable prototype is in `crates/orchestration/examples/spike/`. No production crate imports it. It is an example target only and its module-level documentation marks it disposable.

- Rust SDK: `restate-sdk` **=0.13.0** (exactly pinned in `crates/orchestration/Cargo.toml` and `Cargo.lock`)
- SDK minimum Rust version: 1.90.0
- Tested Rust toolchain: 1.95.0
- Local Restate server: **1.8.1-hotfix.2**
- Host: arm64 macOS

## Reproduction

From the repository root:

```bash
crates/orchestration/examples/spike/scripts/reproduce.sh
```

The script downloads the pinned native Restate server release on first use, verifies its published SHA-256 checksum, builds the example, starts a fresh local server, registers the endpoint, and exercises all five capabilities. Runtime artifacts and logs are written only to `.tmp/sf-1-02/`.

Expected final output:

```text
[1/5] sequential journal replay
[2/5] durable 60-second timer across endpoint restart
[3/5] bounded loop replay
[4/5] workflow-key idempotency
[5/5] typed workflow-to-service call
PASS: all five capabilities reproduced (timer elapsed: 60s)
sequential:step-1
sequential:step-2
sequential:step-3
timer:completed
loop:iteration-1
loop:iteration-2
loop:iteration-3
idempotency:executed
```

## Capability results

| Capability | Result | Running-code evidence |
|---|---|---|
| Three sequential journaled steps | **PASS** | The script invokes `SpikeWorkflow/sequential-restart/run`, waits until steps 1 and 2 append their external-effect markers, kills the Rust endpoint before step 3, and restarts it. The workflow completes with exactly one marker for each step. |
| Durable timer of at least 60 seconds | **PASS** | The script starts a 60-second `ctx.sleep`, kills the Rust endpoint after 3 seconds, restarts it, and observes completion after 60 seconds wall-clock with exactly one completion marker. |
| Bounded critique/revise-style loop | **PASS** | `max_loops` rejects 0 or values above 3. With 3 iterations, the script kills the endpoint after iteration 2 and verifies replay produces exactly one marker for each of iterations 1–3. |
| Invocation idempotency | **PASS** | The same workflow key is submitted twice while the first execution is active. Restate returns HTTP 409 for the duplicate and the external-effect log contains exactly one `idempotency:executed` marker. |
| Typed call between handlers | **PASS** | The workflow sends serialized `StageRequest` to the generated `StageRunnerClient`; the `StageRunner` handler returns `StageResponse`. The observed response is `plan:accepted:request-42`. |

The external-effect log is deliberately outside Restate. Consequently, exactly-one markers after endpoint restart demonstrate that completed `ctx.run` blocks were replayed from the journal rather than executed again.

## Sharp edges

1. **The SDK is young and moves with a high Rust floor.** Version 0.13.0 requires Rust 1.90.0. Keep the SDK exactly pinned and treat upgrades as compatibility work.
2. **`ctx.run` is intentionally constrained.** Its result must serialize, it cannot use the Restate context, and it must be awaited immediately to avoid journal-order nondeterminism. Stage adapters should keep journaled closures small and explicit.
3. **Workflow-key duplicates are rejected, not attached.** A second active invocation for the same workflow key returns HTTP 409. Callers must treat that as the expected idempotency outcome or use invocation lookup/attach when they need the original result.
4. **Explicit loopback binding was required locally.** Restate server startup was reliable with `--bind-address 127.0.0.1:5122` and `--advertised-address http://127.0.0.1:5122`; the default IPv6 wildcard did not auto-provision successfully in this environment.
5. **Endpoint discovery uses HTTP/2.** Direct HTTP/1 curl probing of the SDK endpoint is misleading (`HTTP/0.9` error). Registration through the Restate admin API is the reliable readiness test used by the script.
6. **The native reproduction script is macOS-specific.** It supports arm64 and x86_64 macOS release assets. The production dev stack can use the pinned container/server equivalent.

## Recommendation

**GO.** `restate-sdk` 0.13.0 demonstrated all required planning-loop primitives against a real local Restate server: journal replay, durable timers, bounded replay-safe loops, workflow-key idempotency, and typed generated service clients. SF-1-17 should adopt these direct SDK patterns, preserve the exact pin until an explicit upgrade, and encode HTTP 409 handling for duplicate workflow starts. The ADR-0001 TypeScript fallback is not needed for Phase 1.
