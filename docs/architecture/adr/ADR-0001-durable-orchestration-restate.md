# ADR-0001: Durable orchestration via Restate

**Status:** Accepted · **Date:** 2026-11-15 · **Owner:** Mario Guerra
**Corpus traceability:** SF-DEC-003 (durable orchestration over chat context), SF-ORCH-001..006, §3.5 durability requirements, anti-pattern "keeping workflow state only in chat/model context".

## Context

Factory workflows are long-running (minutes to days), span human approval
suspensions, invoke flaky external dependencies (LLM providers, GitHub), and
mutate external state (branches, PRs). The corpus mandates: persisted state
outside model context, idempotency keys on side effects, checkpoints after
expensive stages, bounded retries that distinguish transport from semantic
failure, pause/resume for approvals, and replayable failure evidence
(SF-ORCH-002..006). The SOLO Protocol's manual `/memory` + `/resume` loop is a
human-powered workaround for exactly this gap; durable orchestration eliminates it.

Constraint from ADR-0002: the control plane is Rust, so the orchestrator must
have a production-grade Rust SDK.

## Decision

Use **Restate** (self-hosted, single binary) as the durable execution engine.
Workflow handlers are written in Rust with the official `restate-sdk` crate.
All orchestration access goes through a thin internal boundary
(`crates/orchestration` port/adapter) so the engine remains substitutable at
the contract boundary.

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
  note and clean port boundary); smaller community; we accept engine-specific
  idioms in handler code but keep stage logic engine-agnostic.
- Operational: Restate runs in the control-plane docker-compose stack; its
  journal is backed up as part of control-plane state.

## Acceptance evidence (per corpus SF-ORCH acceptance pattern)

A fault-injection test must prove: kill the control plane mid-workflow, restart,
and the workflow resumes from the last checkpoint with **no duplicate side
effects** (verified via idempotency keys on GitHub mutations).
