# SALSA-2-20 — Responses-API wire profile: an agent-serving facade protocol

**Sprint:** 2 (emergent) · **Priority:** P0 · **Effort:** M · **Status:** MERGED (fbabf87; DoD 405/0, live conformance probe green)

**Depends on:** nothing unmerged. Touches `crates/model-gateway` and
`crates/stage-runner` only.

**Spec basis:** E2-19 ruling (operator, 2026-11-25, option (b) — see
`docs/reports/phase-2/escalations.md`); ADR-0003 (headless CLI agent,
pinned runtime); SALSA-2-10 facade invariants (bearer-token gate,
identity-header gate, frozen wire profile, budget accounting per model
call, fail-closed on every violation).

## 1. Why (emergent defect, blocks the Phase-2 exit dogfood)

The first live execution dispatch (SALSA-2-15, evidence seq 66) proved
the frozen chat profile `codex-rust-v0.171.0-chat-sse-v1` unservable
**and** unserviceable:

1. The pinned agent runtime (Codex CLI rust-v0.171.0) hard-rejects
   `wire_api = "chat"` at config load — upstream removed
   chat-completions support; only `"responses"` is accepted.
2. Independent of the protocol name, the chat profile rejects all tool
   declarations and its upstream path is text-only. A headless agent
   acts by having the model emit structured tool calls; a facade that
   strips tool declarations cannot drive one. The profile could never
   have served the code stage.

The operator ruled (b): a new frozen wire profile speaking the OpenAI
responses API, keeping the pinned runtime unchanged.

## 2. Verified wire facts (operator probes, 2026-11-25 — build against these)

All captured live from the pinned sandbox image
(`config/plane-a.toml` digest `sha256:268b1094…`) and the configured
upstream provider endpoint. The full captured request body is provided
to the builder as a fixture (see §4 AC2).

**Agent → facade.** With `model_providers.<id>.wire_api = "responses"`
and `base_url = http://…/v1`, the agent POSTs `{base_url}/responses`
with `Accept: text/event-stream`, `Authorization: Bearer <env_key>`,
the configured `env_http_headers` identity headers, plus assorted
`x-codex-*` / `session-id` / `thread-id` / `originator` metadata
headers (to be ignored, not rejected). Body top-level keys are exactly:

```text
model, stream (true), input (array), tool_choice,
parallel_tool_calls, reasoning, store (false),
include, prompt_cache_key, text, client_metadata
```

Tool declarations ride **inside `input`** as an `additional_tools` item
(namespaced, includes `custom`-type tools); the remaining items are
`message` items. Follow-up turns replay full history as additional
`input` items (`function_call_output` and similar) — the protocol is
stateless per request (`store: false`), and one stage turn produces
**many** facade requests.

**Facade → upstream.** The upstream provider's native `/v1/responses`
endpoint accepted the captured body byte-identical (only `model`
swapped to the routed model) and returned HTTP 200 with the
responses-API SSE sequence:

```text
response.created → response.in_progress →
response.output_item.added → response.content_part.added →
response.output_text.delta (×N) → response.output_text.done →
response.content_part.done → response.output_item.done →
response.completed  (carries usage)
```

A validating, budgeting **pass-through** (agent body forwarded verbatim
except the `model` swap; upstream SSE relayed verbatim) is the
feasibility-proven design baseline. The planning stage may refine the
internals but must not regress the invariants in §3.

## 3. Required change

1. **New frozen profile** `codex-rust-v0.171.0-responses-sse-v1` in
   `crates/model-gateway/src/wire_profile.rs`: version-bumped profile
   id and `WIRE_API = "responses"`; `PROVIDER_ID`, `TOKEN_ENV`, and the
   identity `env_http_headers` mechanism unchanged;
   `codex_config_overrides` emits `wire_api=responses`.
2. **Facade route** for the responses path (the path the agent derives
   from the configured `base_url`), applying the same gate order as the
   chat route: bearer token (401) → identity headers (403) → frozen
   wire parse (400) → budget admission → upstream invocation.
3. **Frozen parse, fail-closed:** deny unknown top-level keys (the
   exact §2 set is the allowlist); require `stream: true`, a non-empty
   `input` array, and `store: false`; reject non-object bodies and
   oversized bodies per the existing facade limits. The client-asserted
   `model` is **ignored and replaced** by the routed model — the agent
   never chooses the model. Validation must not log or echo message
   content.
4. **Upstream invocation:** forward the validated body (model swapped)
   to the provider's `/v1/responses` endpoint with streaming; relay the
   SSE bytes to the agent; extract actual usage from the
   `response.completed` event for accounting. Upstream errors map to
   502; budget stops to 429 (unchanged semantics).
5. **Budget accounting per model call** (E2-15 semantics preserved):
   input estimation over the exact provider-bound serialized bytes;
   one admitted budget decision per facade request; transport-class
   retries only before the first relayed byte.
6. **Stage adapter** (`crates/stage-runner/src/adapters.rs`): the codex
   config overrides select the new profile; update the argv tests that
   assert `wire_api=chat`.
7. The chat profile and route remain in the tree untouched except doc
   comments marking them superseded by this profile (removal is a
   later cleanup decision, not this ticket).

## 4. Acceptance criteria

1. **Live-runtime conformance (the defect class this ticket exists
   for):** the pinned sandbox image's agent, configured by the new
   `codex_config_overrides` and pointed at a locally running facade,
   completes at least one full request/response turn (facade relays a
   stub-upstream or live-upstream SSE stream and the agent exits
   without a wire error). The exact invocation and output are pasted
   in the exit note.
2. **Captured-fixture conformance:** the parser accepts the recorded
   0.171.0 request fixture unchanged, and rejects (with distinct
   reasons) an unknown top-level key, `stream: false`, `store: true`,
   an empty `input`, and a malformed body.
3. **Accounting:** actual usage from `response.completed` is recorded;
   a budget stop returns 429 before any upstream call when the
   estimate exceeds the remaining budget (existing test pattern).
4. **Gates unchanged:** 401 (missing/unknown token) and 403
   (absent/duplicated/mismatched identity headers) behave identically
   on the new route (tests mirror the chat-route gate tests).
5. **Adapter:** `codex_exec_argv` emits the new profile's overrides;
   the `--` end-of-options separator (SALSA-2-15 glue) is preserved.
6. DoD green from `crates/`: `cargo fmt --check`,
   `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`.

## 5. Out of scope

Re-pinning or rebuilding the sandbox image; changing the agent runtime
version; modifying `contracts/*`; changing budget policy values;
removing the chat profile; any orchestration or evidence-envelope
change.

## 6. Permitted new dependencies

None. Feature additions to already-present workspace dependencies
(e.g. enabling a streaming feature on the existing HTTP client) are
permitted and must be called out in the exit note.
