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

## OpenRouter connectivity test

The opt-in test sends one billable request through the in-process gateway's
chat-completions path, using an isolated test route and in-memory accounting.
It does not change production routing or verify a complete pipeline run,
the Responses API, or harness compatibility. Its test prices are placeholders,
not actual costs.

Put `OPENROUTER_API_KEY` in a trusted, shell-compatible `.env` at the repository
root, then run:

```sh
set -a
. ./.env
set +a
cd crates
cargo test -p model-gateway --test live_openrouter openrouter_model_is_accessible_through_gateway -- --ignored --nocapture
```

The default model is `deepseek/deepseek-v4-flash`; set `OPENROUTER_MODEL` in
the environment or `.env` to test another OpenRouter model ID. The test
requires a nonempty response and usage, and verifies gateway attribution.
Failures are reported without printing the API key or provider response body.
The regular, offline test uses a local mock and makes no OpenRouter request.
Provider-reported errors in streamed responses fail closed even when usage was
already received. This does not account for charges on failed requests.
