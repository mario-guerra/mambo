# MAMBO-3-53: Gateway model-pin enforcement and mismatch evidence

- Status: IN-PROGRESS (operator lane)
- Size: M
- Risk tier: T2
- Closes: enterprise gap #103
- Execution mode: direct operator lane (pipeline frozen per 2026-12-08 operator
  ruling; see gap ledger)
- Permitted new dependencies: none

## Context

On 2026-12-08, a fix-stage agent for MAMBO-3-46 (take 1) crashed mid-stage
with `API Error: 400 unsupported message role "system"`, and the gateway's
spend rows attributed the stage's usage to `claude-opus-5-5` even though
`routes.fix` in `config/routing.v2.toml` pins a different model via the
anthropic-messages relay (read the config for the identifier; routing model
names must not appear in workspace source or docs outside `config/` per the
model-leak guard). The harness performed an uncommanded model switch
(its own fallback/compaction logic) that bypassed the gateway's routing
authority. This is gap #103. The crash burned a $15.51 take.

The gateway already binds the route's model into the provider-bound body
(`provider_bound_body(&body, &route.model)` in
`crates/model-gateway/src/facade.rs`), so the switch reached a different
model by some other path — plausibly by addressing a different route key or
API surface. Root cause is part of this ticket.

## Scope

1. Root-cause how a stage pinned to `routes.fix` produced provider usage
   attributed to `claude-opus-5-5`. Evidence available to you:
   gateway code; `config/routing.v2.toml` routes; the harness transcript in
   `.tmp/host-endpoint12.log` (grep for `"is_error":true` and model names);
   `model_gateway_daily_spend` and per-stage spend rows in Postgres. Write
   the root cause into the verified-facts section of your report.
2. Enforce: a stage session/token must only be able to invoke the route its
   stage is pinned to. Requests that address any other route (or any relay
   surface bound to a different model) are rejected with a structured error
   naming the pinned route, the requested target, and the stage id.
3. If a client-supplied request body names a model that differs from
   `route.model`, the gateway must (as today) bind `route.model` — and must
   additionally emit a structured mismatch event (log line at minimum, plus
   counter if a metrics surface exists) so silent harness switches become
   visible.
4. Attribution integrity: spend rows must attribute usage to the model the
   gateway actually enforced, never to a client-claimed model string.

## Non-goals

- No changes to harness internals (we do not control the vendor harness; the
  gateway is the enforcement point).
- No changes to `config/routing.v2.toml` semantics or route definitions.
- No retry/fallback logic added to the gateway.

## Acceptance criteria

1. Documented root cause for the 2026-12-08 opus attribution, grounded in
   code/log/DB evidence.
2. Unit test: request addressed to a route other than the session's pinned
   route is rejected with the structured error.
3. Unit test: client body naming a different model still goes out bound to
   `route.model`, and the mismatch event is emitted.
4. Unit test: spend attribution uses the enforced model, not the client
   string.
5. All existing gateway tests pass unchanged (no weakening).

## Validation

From `crates/`: `cargo fmt --check`, `cargo clippy --workspace --all-targets
-- -D warnings`, `cargo test --workspace` all green.

Never print, log, or commit credentials from `infra/compose/.env`; use the
operator env recipe for DB reads and redact values in your report.

## Commit

Exactly one commit: `MAMBO-3-53: enforce route model pins at gateway;
mismatch evidence and attribution integrity`. No trailers.
