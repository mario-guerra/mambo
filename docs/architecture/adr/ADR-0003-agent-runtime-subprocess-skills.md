# ADR-0003: Agent runtime — supervised headless CLI agents with versioned skills

**Status:** Accepted · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
**Corpus traceability:** §3.4 ("skill: versioned instructions/evaluation bundle"; agent delegation contract), §3.5 budget/loop caps, SF-LIFE-008 isolated execution, anti-patterns "one giant autonomous agent with broad credentials" and "dumping all tools and all context into every prompt".

## Context

Probabilistic stages (architect, critique, revise, happy gate, code, review,
fix) need an agent capable of multi-step tool use inside a repository. Building
an agent framework is explicitly out of scope: the factory's value is the
governance envelope around commodity agents, not agent internals. The SOLO
Protocol already encodes each stage persona as a workflow file in `.agent/`.

## Decision

Each probabilistic stage runs a **headless CLI coding agent** (e.g., Copilot
CLI, Claude Code, Codex CLI — selected per stage by the model-routing policy,
ADR-0006) as a **supervised subprocess** inside an isolated, ephemeral
workspace on an execution plane (ADR-0005). The control plane wraps every
invocation in a deterministic **stage adapter** that:

1. Materializes the workspace: repo checkout at a pinned ref, the stage's
   **skill** (the versioned `.agent/workflows/*.md` persona, content-hashed in
   the evidence envelope), and only the inputs named by the stage contract.
2. Injects scoped credentials (ADR-0004) and per-stage budget limits: wall
   time, token/cost ceiling, and max turns; enforces them by supervision
   (timeout + kill) and by gateway budget accounting (ADR-0006).
3. Parses agent output into the stage contract's **typed verdict** (e.g., the
   happy gate's `GO`/`HOLD` + named defects), applying the failure taxonomy
   below; a verdict is never silently coerced.
4. Emits the stage record (duration, attempts, format repairs, cost, artifacts,
   verdict) into the evidence envelope.

## Failure taxonomy

Agent/stage failures fall into four classes with four distinct responses —
conflating them is how retries become either useless or dangerous:

| Class | Example | Response |
|---|---|---|
| **Transport** | Provider 5xx/timeout, agent process killed by OOM | Orchestrator re-executes the stage with backoff + jitter, up to `retry.max_attempts`. Safe because stage adapters are reconciling (ADR-0001). |
| **Format** | Agent did the work but its output fails verdict parsing (malformed verdict block, missing required section) | **Bounded format-repair loop**, up to `retry.max_format_repairs` (default 2), each repair counted in the evidence envelope. The contract is defined by *inputs*, not session mechanics: the repair invocation receives the agent's prior output plus the exact parse error and the required format. Where a vendor offers reliable session continuation it may be used as an optimization; the baseline every adapter must support is a **fresh invocation carrying the prior output + parse error**, because headless CLI agents are processes that exit and resumption flags are vendor-specific and not uniformly trustworthy. This is the most common failure mode for CLI agents and must be the cheapest to recover. |
| **Semantic** | Output parses but the verdict is HOLD/fail, or repairs are exhausted | Routed per the stage contract's `verdict_spec` (`route_on_hold`, bounded by `max_loops`), then to the exception queue. Never blind-retried — same inputs produce correlated failures. |
| **Policy** | Budget exceeded, tool-allowlist violation, credential-scope denial | **Never retried.** Terminal for the attempt; surfaces as a policy decision in the envelope and, where applicable, the exception queue. Retrying a policy denial is an escalation-of-privilege attempt by loop. |

A completion with `finish_reason: length` is **not** a format failure when the
model gateway reduced `max_tokens` below the adapter's requested value to fit
the remaining stage budget (ADR-0006). The gateway marks that condition as
`budget_clamp_truncation`; the adapter routes it directly to checkpoint +
escalate as a policy/budget event and never starts format repair. A repair
against a smaller remainder is known-futile spend, not recovery.

One explicit carve-out across all four classes: **security events are not
failures.** A one-shot dispatch token rejected as already spent, or a worker
submission failing with *token already used* (ADR-0005), is never classified
as transport and never retried — it holds the request, pauses dispatch to
the plane, and pages the operator. A retry loop around a security signal is
how an implementer converts a compromise detector into log noise.

The `.agent/` directory is thereby promoted from "prompt library" to the
factory's **skills registry**: versioned, content-addressed, cited in evidence.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Raw LLM API + bespoke agent loop | Rejected | Rebuilds commodity agent machinery (tool use, editing, test running) with worse quality; contradicts "reuse before rebuild". |
| Agent framework (LangGraph etc.) | Rejected | Adds a framework dependency where the orchestrator (ADR-0001) already owns control flow; frameworks blur the deterministic/probabilistic boundary the design depends on. |
| IDE-bound agents | Rejected | Not headless; cannot run unattended under orchestration. |

## Consequences

- Positive: agent vendors are swappable per stage; the factory's story is
  "governance around commodity agents", which survives model churn.
- Negative: CLI agents differ in flags, output formats, and determinism; each
  needs a small adapter, and output-parsing contracts must be defended by tests.
- Constraint: agents never receive credentials beyond the stage's scoped token,
  and never run outside their workspace sandbox; cross-stage memory travels
  only through typed artifacts, never shared conversation state.
