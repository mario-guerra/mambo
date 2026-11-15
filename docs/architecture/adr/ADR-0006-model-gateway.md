# ADR-0006: Thin in-process model gateway (routing, budgets, attribution)

**Status:** Accepted · **Date:** 2026-11-15 · **Owner:** Mario Guerra
**Corpus traceability:** §3.6 (gateway/routing/cost controls), §3.12 economics, SF-Q-018 budgets, job-description evidence for model access management; anti-pattern "measuring tokens as value".

## Context

Every probabilistic stage consumes models through either direct API calls
(evaluators, classifiers) or CLI agents (ADR-0003) that call providers
themselves. The corpus requires: route by task class/cost/quality, attribute
every interaction to request/stage/principal, enforce budgets with graceful
degradation, and never treat token volume as value. Options range from "raw SDK
calls everywhere" to deploying a gateway product.

## Decision

Build a **thin gateway crate** (`crates/model-gateway`) — a library + small
service, not a proxy product:

- **Routing policy as data:** a versioned routing table maps stage class →
  model tier (e.g., critique triage → cheap tier; architect/review → strong
  tier; codegen → Luna/Terra). Policy version is recorded in evidence.
- **Budget enforcement:** per-request and per-stage ceilings (USD, tokens,
  calls) from the request envelope; the gateway refuses calls that would exceed
  ceilings and signals the orchestrator to checkpoint + escalate rather than
  die mid-mutation (reserve budget for validation/recovery per §3.6).
- **Attribution:** every invocation records request id, stage id, principal,
  provider, model, token counts, and cost into the evidence/attribution store.
  Cost-per-accepted-outcome is computed from this, not estimated.
- **CLI-agent accounting:** agents that call providers directly are configured
  to route through the gateway where the agent supports a base-URL override;
  where it does not, the adapter ingests the agent's usage report post-hoc and
  reconciles it against the stage budget (documented as weaker enforcement in
  the gap ledger).
- No **response** caching in v1 (corpus flags cache-poisoning/ACL risks; at
  n=1 the win is small). Provider-side **prefix/KV caching** is actively
  exploited instead via prefix-stable prompt assembly — see ADR-0008. Routing
  table leaves room for provider fallback, but fallback across a policy
  boundary is forbidden by construction.

## Alternatives considered

| Option | Verdict | Reason |
|---|---|---|
| Raw SDK calls per stage | Rejected | Scatters attribution/budget logic; makes cost-per-outcome reconstruction forensic instead of native. |
| LiteLLM / OpenRouter / Cloudflare AI Gateway | Deferred | Viable backends *behind* our routing boundary later; adopting one now outsources the exact competency the project should demonstrate, while still requiring the budget/attribution layer anyway. |

## Consequences

- Positive: stage-level cost telemetry and model tiering are first-class demo
  artifacts (the evidence envelope shows what every stage cost and why that
  model was chosen).
- Negative: thin clients for each provider are our maintenance burden;
  CLI-agent cost enforcement is reconciliation-grade, not preventive, for
  agents without base-URL override.
