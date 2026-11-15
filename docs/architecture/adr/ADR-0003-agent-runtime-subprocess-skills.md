# ADR-0003: Agent runtime — supervised headless CLI agents with versioned skills

**Status:** Accepted · **Date:** 2026-11-15 · **Owner:** Mario Guerra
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
   happy gate's `GO`/`HOLD` + named defects); a parse failure is a semantic
   failure, never silently coerced.
4. Emits the stage record (duration, attempts, cost, artifacts, verdict) into
   the evidence envelope.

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
