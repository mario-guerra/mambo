# ADR-0006: Thin in-process model gateway (routing, budgets, attribution)

**Status:** Accepted · **Date:** 2026-11-16 (Phase 0 freeze; drafted 2026-11-15, revised through two independent critique rounds — see [README.md](README.md)) · **Owner:** Mario Guerra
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
  tier; codegen → Luna/Terra). Each routing-table entry carries the model
  properties the budget math needs: `context_window_tokens`,
  `max_output_tokens`, `input_usd_per_mtok`, `cached_input_usd_per_mtok`, and
  `output_usd_per_mtok`. The table is the single source for these numbers;
  policy version is recorded in evidence.
- **Budget enforcement:** per-request and per-stage ceilings (USD, tokens,
  calls) from the request envelope; the gateway refuses calls that would exceed
  ceilings and signals the orchestrator to checkpoint + escalate rather than
  die mid-mutation (reserve budget for validation/recovery per §3.6).
- **Attribution:** every invocation records request id, stage id, principal,
  provider, model, token counts, and cost into the evidence/attribution store.
  Cost-per-accepted-outcome is computed from this, not estimated.
- **CLI-agent enforcement — preventive, not just forensic.** CLI-agent codegen
  is the *dominant* spend, so post-hoc reconciliation alone would mean the
  budget system preventively controls only the cheap calls. Three mechanisms
  apply, in order of strength:
  1. **Pre-flight worst-case admission check:** before launching an agent, the
     adapter computes the stage's worst case from fields that exist in the
     contracts and the routing table —

     `worst_case_usd = budgets.max_agent_turns × (context_window_tokens × input_usd_per_mtok + max_output_tokens × output_usd_per_mtok) ÷ 1e6`

     where `max_agent_turns` comes from the stage contract and the per-model
     properties from the routing-table entry the route resolves to. Output
     tokens are priced, not ignored — at codegen ratios they are not a
     rounding error. The stage launches only if `worst_case_usd` fits the
     request's remaining budget (and the stage's `budgets.tokens` ceiling —
     total input+output across the stage's invocations — is consistent with
     it). Overdraft is bounded *before* the first token is spent. The bound is
     deliberately pessimistic: a full context window on every turn.
  2. **In-flight supervision caps:** `max_agent_turns` and
     `budgets.wall_time_seconds` are enforced by the supervisor (turn counting
     + timeout/kill), bounding runaway loops regardless of billing visibility.
  3. **Accounting:** agents supporting a base-URL override route through the
     gateway (metered); otherwise the adapter ingests the agent's usage report
     post-hoc and reconciles it against the stage budget.
- **Cost honesty labels:** every recorded invocation carries an `accounting`
  class — `gateway-metered` (exact, preventive), `agent-reconciled` (exact,
  post-hoc), or `subscription-imputed` (flat-rate tooling such as a Copilot
  subscription, with the imputation method recorded). Imputed cost is reported
  separately and never blended into metered spend; "100% attribution" means
  every invocation has token counts and an honest accounting class, not that
  every invocation has a provider invoice line.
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
- Negative: thin clients for each provider are our maintenance burden; for
  agents without base-URL override, *fine-grained* cost enforcement is
  reconciliation-grade — the preventive guarantees come from the coarser
  pre-flight admission check and supervision caps, and the worst-case bound is
  deliberately pessimistic (it will refuse some affordable runs).
