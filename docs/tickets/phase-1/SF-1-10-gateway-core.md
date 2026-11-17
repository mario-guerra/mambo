# SF-1-10: Model gateway core — routing, attribution, prefix-stable assembly

**Sprint:** 3 · **Priority:** P0 · **Effort:** L · **Status:** DEFERRED UNTIL SF-1-03, SF-1-04

## 1. Overview

The `model-gateway` crate: the single metered path for direct model calls.
Versioned routing table, one OpenAI-compatible provider adapter (covers
Luna/Terra), attribution rows per invocation, and ADR-0008's prefix-stable
prompt assembly as a structural invariant. Budget enforcement logic is
SF-1-11 — this ticket is the pipe it bolts onto.

## 2. Technical

Spec: ADR-0006 (gateway as sole metered path; accounting classes), ADR-0008
§1 (prefix-stable assembly, `cached_tokens` recording) and §4 (attribution
by stage and input artifact); ref-arch §4.

- **Routing table:** a versioned TOML/JSON file (`config/routing.v1.toml`)
  mapping stage class → provider, model, `min_useful_output_tokens`,
  price card (input/cached-input/output USD per token). The file's version
  string is recorded in every attribution row. Loaded at startup; no hot
  reload.
- **Model-agnosticism is structural (ADR-0006, routing policy as data):**
  model identifiers exist in exactly two places — the routing table
  (config) and attribution/evidence records (history). No crate, stage
  contract, or prompt references a model by name; stage contracts pin
  *route classes* only. Swapping a model is a routing-table version bump
  (`routing.v1.toml` → `routing.v2.toml`), zero code change, and the bump
  is audit-visible in every subsequent attribution row. Add a conformance
  test that scans workspace source (not config, not test fixtures) for
  any model-name string from the routing table and fails on a hit.
- **Provider adapter:** one OpenAI-compatible chat-completions client
  (base URL + key from env). Capture provider-reported usage including
  `cached_tokens`. Map provider errors to typed gateway errors
  (transport / provider-4xx / provider-5xx / timeout) — SF-1-14's failure
  taxonomy consumes these.
- **Prefix-stable assembly (structural, not conventional):** the request
  builder is a typed four-segment structure — (a) static skill/persona,
  (b) semi-static schemas/tool definitions, (c) per-request context
  artifacts, (d) dynamic metadata — serialized in exactly that order. The
  type makes disorder unrepresentable (no public API appends a dynamic
  segment before a static one). Unit test: assembling the same call twice
  with different request ids yields byte-identical prefixes through
  segment (c).
- **Attribution rows** (Postgres, same database, own table + migration):
  request_id, stage_id, provider, model, input/cached/output tokens,
  cost_usd computed from the price card, accounting class
  (`gateway-metered` only in this ticket), routing-table version,
  timestamp. Written in the same code path that returns the response —
  an invocation without an attribution row must be unrepresentable in
  the public API.
- Spans per SF-1-08 helpers (GenAI semconv), references only.
- Cache-hit rate (`cached/input`) recorded as a span attribute per
  invocation — the standing-metric alert is out of scope (no metrics
  stack), the data must exist from day one.

## 3. Validation

- Unit: prefix stability test; price-card arithmetic against hand-computed
  fixtures; error mapping table-driven. Integration (behind a feature
  flag, hitting a recorded/mock server — committed fixtures, no live
  keys): one full call produces response + attribution row + span with
  consistent ids.

## 4. Acceptance criteria

- [ ] Routing table versioned; version lands in every attribution row.
- [ ] Model-name leak test green: no model identifier from the routing
      table appears in workspace source outside config and fixtures.
- [ ] Prefix order structurally enforced + byte-stability test.
- [ ] `cached_input_tokens` captured and stored when provider reports it.
- [ ] Typed error taxonomy exported for SF-1-14.
- [ ] No code path returns a model response without writing attribution.

## 5. Dependencies

- Blocked by: SF-1-03, SF-1-04. Blocks: SF-1-11, SF-1-14. Concurrent
  with: SF-1-08 (adopt helpers when both exist).

## 6. Cross-boundary impact

Attribution row shape is consumed by SF-1-18's three-way consistency test
and by the evidence envelope's `model_invocations` (same numbers, written
by the stage runner) — field names coordinated via the `contracts` crate
types, not duplicated structs.

## 7. Permitted new dependencies

`reqwest` (rustls), `tokio`, `axum` **only if** exposed as a service now
(prefer in-process library API for P1 — state the choice in crate docs;
the loopback-TLS service surface is a plane-B registration prerequisite,
not a P1 need), `toml`, plus SF-1-05's Postgres driver.

## 8. Out of scope

Budget enforcement (SF-1-11); subscription/agent-reconciled accounting
classes (no CLI-agent adapters in P1 planning stages that bypass the
gateway — if SF-1-14 needs one, that escalation happens there); response
caching (rejected by ADR-0006); retries beyond one transport retry
(taxonomy-driven retries live in the stage runner); TLS termination.
