# model-gateway

This crate exposes the Phase 1 gateway as an **in-process library API**. The
loopback-TLS service surface is deferred because it is not required by the P1
planning loop. Routing is loaded once when `Gateway` is constructed; create a
new gateway to adopt a new routing-table version.

Use `Gateway::start_session` for a stage's admitted budget session. Each call
requires its actual input-token count, is clamped to the remaining configured
budget, and reports typed `BudgetStop` variants for admission, per-call,
truncation, turn, and wall-time stops. `Gateway::invoke` is the one-call
convenience path.

## OpenRouter connectivity tests

Two opt-in tests send one billable request each through the in-process gateway
against `https://openrouter.ai/api`, using an isolated test route and in-memory
accounting. They do not change production routing. Their test prices are
placeholders, not actual costs.

Put `OPENROUTER_API_KEY` in `infra/compose/.env` (the single secret file loaded
by `scripts/engine-host.sh` and Docker Compose), then run:

```sh
set -a
. ./infra/compose/.env
set +a
cd crates
# Chat completions surface (planning stages):
cargo test -p model-gateway --test live_openrouter openrouter_model_is_accessible_through_gateway -- --ignored --nocapture
# Claude Messages facade surface with tool calling (Claude Code execution stages):
cargo test -p model-gateway --test live_openrouter openrouter_messages_facade_is_accessible_through_gateway -- --ignored --nocapture
```

The default model is `deepseek/deepseek-v4.1-flash-1214`; set `OPENROUTER_MODEL`
in the environment or `.env` to test another OpenRouter model ID (for example
`z-ai/glm-5.3-flashx`). Both tests require valid usage and a reported
`usage.cost`, and verify gateway attribution. Failures are reported without
printing the API key or provider response body. The regular offline tests use
local mocks and make no OpenRouter request. Provider-reported errors in
streamed responses fail closed even when usage was already received. HTTP
redirects are disabled (`Policy::none()`).

## Full-pipeline OpenRouter profile

OpenRouter is opt-in and does not change the shipped `config/routing.v2.toml`
or `config/harness.v1.toml` defaults. To run the full pipeline through
OpenRouter using the checked-in profile (strict author/evaluator disjointness
between `deepseek/deepseek-v4.1-flash-1214` and `z-ai/glm-5.3-flashx`, with
all execution stages on the pinned Claude Code `/v1/messages` harness), add to
`infra/compose/.env`:

```sh
OPENROUTER_API_KEY=<credit-capped-key>
MAMBO_ROUTING_TABLE_PATH=config/routing.openrouter.toml
MAMBO_HARNESS_PATH=config/harness.openrouter.toml
```

When every route in the active routing table uses `openrouter`, neither
`MAMBO_MODEL_GATEWAY_API_KEY` nor `MAMBO_ANTHROPIC_API_KEY` is required.
`mambo plan`, `alerter`, `mcp-operator`, and `orchestration` all honor
`MAMBO_ROUTING_TABLE_PATH` (resolving relative paths against the repository
root), and `dashboard` honors `MAMBO_HARNESS_PATH`.

OpenRouter routes support the chat-completions surface (planning stages) and
OpenRouter's Anthropic-compatible `/v1/messages?beta=true` surface (Claude Code
`2.1.331` execution stages, including verbatim tool declarations and prompt
cache accounting). The pinned Codex CLI (`rust-v0.171.0`) emits an
`additional_tools` item inside `/v1/responses` `input` that OpenRouter's
`/api/v1/responses` schema rejects with HTTP 400, so `harness.openrouter.toml`
routes all execution stages to `claude`. The facade relays requests unchanged
except for splicing the pinned route model, so it does not add
OpenRouter-specific provider or price preferences; configure provider
selection and data-handling restrictions on the OpenRouter account.

The route's price card is used for admission and token limits; set it
conservatively for all permitted providers and keep it current. Successful
OpenRouter calls require a numeric, nonnegative `usage.cost`, which is
recorded as the actual cost rather than estimated from the price card.
Missing or invalid cost fails the call. OpenRouter requests are not retried
by the gateway on transport errors, but the upstream or calling runtime may
retry. Charges for failed or ambiguous calls cannot be reconciled by this
integration. Pair this profile with an OpenRouter key credit limit.
