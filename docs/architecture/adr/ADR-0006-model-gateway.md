# ADR-0006: Thin in-process model gateway (routing, budgets, attribution)

**Status:** Accepted · **Date:** 2026-11-16 (drafted 2026-11-15; the first 2026-11-16 freeze was rescinded as premature; accepted at critique round 10 — zero material findings, see [README.md](README.md) and docs/critiques/critique_10.md) · **Owner:** Mario Guerra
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
  `output_usd_per_mtok`; plus two per-stage-class properties:
  `expected_case_usd` (admission estimate) and `min_useful_output_tokens`
  (the smallest completion worth paying for — below it, refuse before
  spending). The table is the single source for these numbers; policy
  version is recorded in evidence.
- **Recalibration has a trigger, not a vibe:** `expected_case_usd` is
  operator-seeded, then recomputed per stage class once 20 completed stages
  of that class exist (trailing-20 median of actual `model_cost_usd`), and
  immediately whenever the trailing-10 median diverges from the current
  estimate by more than 1.5× in either direction. Every recalibration is a
  routing-policy **version bump recorded in evidence** — estimates change by
  audit-visible policy updates, never by silent drift.
- **Budget enforcement:** per-request and per-stage ceilings (USD, tokens,
  calls) from the request envelope; the gateway refuses calls that would exceed
  ceilings and signals the orchestrator to checkpoint + escalate rather than
  die mid-mutation (reserve budget for validation/recovery per §3.6).
- **Attribution:** every invocation records request id, stage id, principal,
  provider, model, token counts, and cost into the evidence/attribution store.
  Cost-per-accepted-outcome is computed from this, not estimated.
- **CLI-agent enforcement — preventive, not just forensic.** CLI-agent codegen
  is the *dominant* spend, so post-hoc reconciliation alone would mean the
  budget system preventively controls only the cheap calls. Four mechanisms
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
     the routing policy. Admission also checks **budget↔route coherence**:
     `budgets.cost_usd ≥ expected_case_usd` for the resolved route — a
     stage whose ceiling cannot cover its own expected cost is
     misconfigured and is rejected *at admission, with that reason*, never
     launched into a ceiling it must hit. A stage's `budgets.cost_usd` is
     therefore set to what the operator genuinely intends to spend, and
     the ceiling is made *real* by mechanism 2, not by admission-time
     pessimism.
  2. **Per-call preventive enforcement — exact where exactness is free.**
     The gateway is an in-line proxy: at call time it **holds the actual
     request** and knows the real input token count, so there is no reason
     to price a hypothetical full context window. (An earlier draft
     reserved a full worst-case turn — `context_window_tokens` of input
     plus `max_output_tokens` — which strands
     `(context_window_tokens × input_usd_per_mtok + max_output_tokens × output_usd_per_mtok) ÷ 1e6`
     of every honest budget and, for large-context premium routes, exceeds
     a typical stage ceiling outright: admit-to-fail rebuilt one mechanism
     downstream.) Per call, the gateway computes from routing-table fields:

     `remaining_usd = budgets.cost_usd − spent_so_far_usd`
     `affordable_output_tokens = (remaining_usd − actual_input_tokens × input_usd_per_mtok ÷ 1e6) × 1e6 ÷ output_usd_per_mtok`

     and **clamps the call's `max_tokens` to
     `min(max_output_tokens, affordable_output_tokens)`** — a call the
     gateway forwards *cannot* overdraw the ceiling, because the provider
     cannot bill output beyond the clamp. (Input is priced at the full
     uncached rate — cached-prefix discounts only make true spend lower,
     so the check is a correct upper bound without needing cache
     visibility.) The gateway refuses (and signals
     checkpoint + escalate — never die mid-mutation; recovery reserve per
     §3.6) only when the input cost alone exceeds `remaining_usd`, or when
     `affordable_output_tokens < min_useful_output_tokens` (a
     routing-table property per stage class, versioned with the policy) —
     both refusals happen **before any spend on that call**. Enforcement
     is therefore exact on input (known), capped on output (clamped), and
     strands nothing: the only budget a stage cannot use is the tail
     below one minimally useful completion. If that reduced clamp causes
     `finish_reason: length`, the gateway emits
     `budget_clamp_truncation`; the adapter treats it as a budget event and
     routes to checkpoint + escalate, never ADR-0003's paid format-repair
     loop.
  2b. **Coherence of 1 and 2:** because admission requires
     `cost_usd ≥ expected_case_usd` and the per-call check reserves only
     actual input + one minimally useful output, an admitted stage can be
     refused at its first call only when the assembled context plus one
     minimally useful completion already costs more than the entire
     ceiling — a real fault (context assembly blew past the expectation
     the estimate was calibrated on), surfaced at zero marginal spend
     with a named reason, not a mechanism contradicting its own
     admission. The evidence envelope represents this outcome as the stage
     record's typed `pre_invocation_failure` field
     (`budget-admission-refused`; credential-mint failure and dispatch
     timeout share the shape) with a failing verdict and zero model
     invocations — the only form in which a probabilistic stage may record
     an empty invocation set, so the designed refusal stays representable
     without reopening the vacuous-independence hole (critique round 9).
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
     grade is stated, not hidden (gap ledger #7). Plane B admits only the
     first class: its agents use the loopback-TLS gateway endpoint and an
     ephemeral stage credential supplied by the worker (ADR-0005).
     Subscription-auth and other non-proxy adapters are unsupported on that
     plane: their OAuth state cannot survive the inter-stage janitor without
     being baked into the home template — which would plant a standing,
     gateway-bypassing credential in the agent sandbox (ADR-0005 forbids
     exactly that).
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
  admit a stage that the per-call enforcement later stops short of
  completion; that surfaces as a checkpoint + escalate, which is the
  designed behavior, not a failure mode to hide.
