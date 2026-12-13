# ADR-0001: Durable orchestration via Restate

**Status:** Superseded by ADR-0014 (2026-12-13) · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
**Corpus traceability:** SF-DEC-003 (durable orchestration over chat context), SF-ORCH-001..006, §3.5 durability requirements, anti-pattern "keeping workflow state only in chat/model context".

## Context

Factory workflows are long-running (minutes to days), span human approval
suspensions, invoke flaky external dependencies (LLM providers, GitHub), and
mutate external state (branches, PRs). The corpus mandates: persisted state
outside model context, exactly-once-converging side effects, checkpoints after
expensive stages, bounded retries that distinguish transport from semantic
failure, pause/resume for approvals, and replayable failure evidence
(SF-ORCH-002..006). The SOLO Protocol's manual `/memory` + `/resume` loop is a
human-powered workaround for exactly this gap; durable orchestration eliminates it.

Constraint from ADR-0002: the control plane is Rust, so the orchestrator must
have an officially supported Rust SDK.

## Decision

Use **Restate** (self-hosted, single binary) as the durable execution engine.
Workflow handlers are written in Rust with the official `restate-sdk` crate.

**Honesty note on SDK maturity:** the Restate server is a mature product; the
Rust SDK is official but younger and less battle-tested than Restate's
TypeScript/Java SDKs. SDK maturity is this decision's **#1 risk**, and the
week-1 spike (suspend → resume → replay → fault-injection, in Rust) is its
validation gate. If the spike fails, the fallback is Restate with a thin
TypeScript handler shim calling Rust stage binaries — ugly, recorded here in
advance so the failure mode has a plan instead of a rewrite.

Stage logic lives in plain Rust functions that take a stage contract and
return an evidence fragment; handler code that touches Restate idioms stays in
`crates/orchestration`. This is a **coding convention to keep stage logic
testable without a running engine** — not an abstraction layer that promises
engine portability. Swapping engines would still be a real migration; the gap
ledger records Temporal as the enterprise-substitution path.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Temporal | Rejected for v1 | Strongest enterprise recognition, but its Rust application SDK is experimental; adopting it means fighting the platform or writing TS shims (polyglot mess). Noted in gap ledger as the enterprise-substitution path. |
| Build a minimal engine (Postgres event-sourced state machine) | Rejected | Weeks of replay/idempotency correctness work the corpus says to buy; subtle durability bugs would undermine the credibility the project exists to build. |
| Cloudflare Workflows / Durable Objects | Rejected | Cannot reach the required local macOS execution plane (ADR-0005); workflow logic would be split across trust boundaries. |
| GitHub Actions as the spine | Rejected | No durable state model, no suspension for approvals, no typed contracts; demotes the architecture to CI glue. |

## Consequences

- Positive: checkpoints, durable timers, idempotent invocation, suspension for
  approvals, and replay come from the engine, not bespoke code; single-binary
  self-hosting fits a solo operator and a laptop demo.
- Negative: weaker name recognition than Temporal (mitigated by the gap-ledger
  note); smaller community; a young Rust SDK is the accepted #1 risk with a
  named fallback; we accept engine-specific idioms in handler code but keep
  stage logic engine-agnostic by convention.
- Operational: Restate runs in the control-plane docker-compose stack; its
  journal is backed up as part of control-plane state, and journal growth is
  bounded by workflow retention settings (ref-arch N1).

## External side effects: reconciliation, not idempotency keys

GitHub's REST API has **no idempotency-key header**; sending one is fiction.
Exactly-once side effects against GitHub are achieved with two mechanisms:

1. **Deterministic markers + check-then-act reconciliation.** Every mutation
   the factory makes carries a deterministic marker derived from the stage
   contract's `idempotency_key`: branch names
   (`factory/<request_id>/<stage>`), PR body footers, and comment anchors
   (`<!-- fab-factory:<idempotency_key> -->`). On retry/replay, the activity
   first queries for the marker (does the branch exist? does a PR/comment with
   this anchor exist?) and creates only if absent — converging to the desired
   state rather than blindly re-issuing creates. **Read-path rule:** marker
   queries use only direct GET/list REST endpoints (get a branch ref, list PRs
   by head ref, list comments on an issue), which are read-after-write
   consistent for these resources — **never the Search API**, which GitHub
   documents as eventually consistent and which would make the reconciliation
   check (and the fault-injection test) pass only on Tuesdays.
2. **Single-writer serialization.** All GitHub mutations for one request are
   routed through one Restate virtual object keyed by `request_id`, so
   check-then-act races cannot occur between concurrent attempts of the same
   request. Cross-request writes touch disjoint branches/PRs by construction.

## Acceptance evidence (per corpus SF-ORCH acceptance pattern)

A fault-injection test must prove: kill the control plane **between the GitHub
mutation and the journal checkpoint** (the worst-case window), restart, and the
workflow resumes from the last checkpoint with **no duplicate side effects** —
verified by asserting exactly one branch/PR/comment carrying the expected
marker exists after recovery.

## Amendments

### Amendment A1 (2026-11-17): validation gate passed — Rust SDK confirmed, fallback not exercised

The week-1 spike named in the Decision section as this ADR's validation gate
was executed as ticket SF-1-02 and **passed 5/5 capabilities** against a real
local Restate server (1.8.1) with `restate-sdk` **=0.13.0** (Rust): journaled
steps replayed across process kill, a 60-second durable timer survived
endpoint restart, a bounded loop replayed without duplicate effects,
workflow-key idempotency returned HTTP 409 for duplicates, and typed
generated clients worked handler-to-handler. Evidence and reproduction
script: [docs/reports/phase-1/SF-1-02-report.md](../../reports/phase-1/SF-1-02-report.md).

**Decision (operator, 2026-11-17): adopt the native Rust SDK (Option A).**
The TypeScript handler-shim fallback recorded above is **not exercised**; its
trigger condition (spike failure) did not occur. It remains documented as the
contingency if the SDK pin becomes untenable mid-phase. Temporal remains the
gap-ledger enterprise-substitution path, unchanged.

Binding constraints carried into SF-1-17 from the spike's sharp edges:

1. `restate-sdk` stays **exactly pinned** (`=0.13.0`); upgrades are explicit
   ticketed compatibility work, never incidental.
2. Duplicate workflow starts surface as **HTTP 409** — callers must treat
   this as the expected idempotency outcome (or use invocation
   lookup/attach), not as an error.
3. `ctx.run` closures stay small, serializable, context-free, and
   immediately awaited to avoid journal-order nondeterminism.
4. Endpoint readiness is probed via the Restate admin API (discovery is
   HTTP/2); direct HTTP/1 probing of the SDK endpoint is unreliable.
5. Dev-loop note: the SF-1-04 compose stack exposes Restate ports
   in-network only; a host-side worker dev loop needs either a loopback
   port publish or an in-network worker container.
