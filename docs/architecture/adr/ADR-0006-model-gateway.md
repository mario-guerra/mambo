# ADR-0006: Thin in-process model gateway (routing, budgets, attribution)

**Status:** Draft · **Date:** 2026-11-17 (drafted 2026-11-15; the 2026-11-16 freeze was rescinded as premature — acceptance awaits a zero-material-findings critique round, see [README.md](README.md)) · **Owner:** Mario Guerra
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
  1. **Launch admission is expected-case, so budgets stay honest.** An
     earlier draft gated stage launch on the full worst case
     (`max_agent_turns × full context window`, ≈ 10–20× typical spend).
     That was budget theater: operators would have to set `cost_usd`
     ceilings 10–20× expected spend just to get work admitted, the field
     would stop encoding intent, and the *real* control would silently be
     reactive metering. **Decision:** stage launch checks
     `expected_case_usd × safety_factor ≤ remaining request budget`, where
     `expected_case_usd` is a per-stage-class estimate from the routing
     table (operator-seeded in v1; recalibrated from measured
     stage-economics history as it accumulates — the evidence store
     already records actuals) and `safety_factor` is 2.0, versioned with
     the routing policy. A stage's `budgets.cost_usd` is therefore set to
     what the operator genuinely intends to spend, and the ceiling is made
     *real* by mechanism 2, not by admission-time pessimism.
  2. **Per-turn preventive cutoff — the hard guarantee.** For
     gateway-metered agents, before each agent turn the gateway checks

     `spent_so_far_usd + (context_window_tokens × input_usd_per_mtok + max_output_tokens × output_usd_per_mtok) ÷ 1e6 ≤ budgets.cost_usd`

     — i.e., could the worst-case *next turn* overdraw the stage ceiling?
     If so, the gateway refuses the call and signals the orchestrator to
     checkpoint + escalate (never die mid-mutation; recovery reserve per
     §3.6). The worst-case formula survives only in this one-turn form,
     where its pessimism is bounded to a single turn's cost — a few
     percent of a stage budget, not 10–20× of it. Overdraft is therefore
     bounded by one worst-case turn, preventively, without inflating
     launch-time ceilings.
  3. **In-flight supervision caps:** `max_agent_turns` and
     `budgets.wall_time_seconds` are enforced by the supervisor (turn counting
     + timeout/kill), bounding runaway loops regardless of billing visibility.
  4. **Accounting and the non-metered residual:** agents supporting a
     base-URL override route through the gateway (metered — mechanisms 1–3
     all apply); otherwise the adapter ingests the agent's usage report
     post-hoc and reconciles it against the stage budget. For those
     agents mechanism 2 is unavailable — enforcement degrades to
     expected-case admission + turn/wall caps + reconciliation, any
     overshoot (`budget_utilization > 1.0`) requires a recorded
     `budget-overshoot` policy exception in evidence, and that weaker
     grade is stated, not hidden (gap ledger #7).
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
  reconciliation-grade — preventive guarantees degrade to expected-case
  admission plus turn/wall caps (gap ledger #7). Expected-case admission can
  admit a stage that the per-turn cutoff later stops short of completion;
  that surfaces as a checkpoint + escalate, which is the designed behavior,
  not a failure mode to hide.
