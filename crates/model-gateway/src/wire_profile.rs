//! Frozen Codex wire profiles (SALSA-2-10-01, SALSA-2-20).
//!
//! The SERVING profile for the pinned agent runtime (Codex CLI
//! `rust-v0.171.0`, installed in the Plane A sandbox image by SALSA-2-09)
//! is the responses profile `codex-rust-v0.171.0-responses-sse-v1`
//! ([`RESPONSES_PROFILE_ID`]): a validating, budgeting pass-through of the
//! OpenAI responses API (`POST {base_url}/responses`, always streaming,
//! `store: false`). The facade accepts requests that conform to this
//! profile and rejects every other shape before any provider or session
//! invocation — fail closed, never degrade or guess. See
//! [`parse_responses_request`] for the frozen request shape.
//!
//! **SUPERSEDED (E2-19, operator ruling 2026-11-25):** the original chat
//! profile `codex-rust-v0.171.0-chat-sse-v1` ([`PROFILE_ID`], [`WIRE_API`],
//! [`parse_chat_request`]) is unservable by the pinned runtime — Codex CLI
//! rust-v0.171.0 hard-rejects `wire_api = "chat"` at config load — and its
//! tool-stripping, text-only semantics could never drive a headless agent.
//! It remains in the tree per the SALSA-2-20 ticket (removal is a later
//! cleanup decision); `codex_config_overrides` now selects the responses
//! profile.
//!
//! The superseded chat profile froze:
//! - **Wire API:** OpenAI-compatible `chat` completions at
//!   `POST {base_url}/chat/completions`, always streaming (`stream: true`
//!   required; SSE response framing with a terminal usage event and
//!   `data: [DONE]`). A non-streaming request is an unsupported shape.
//! - **Authentication transport:** Codex `model_providers.<id>.env_key`
//!   reads the per-launch bearer token from the `MAMBO_STAGE_TOKEN`
//!   environment variable (injected only via the sandbox
//!   `explicit_environment`) and emits `Authorization: Bearer <token>`.
//! - **Identity transport:** Codex `model_providers.<id>.env_http_headers`
//!   emits `X-Mambo-Request-Id`, `X-Mambo-Stage-Id`, and
//!   `X-Mambo-Stage-Name` from the `MAMBO_REQUEST_ID`, `MAMBO_STAGE_ID`,
//!   and `MAMBO_STAGE_NAME` environment variables on every request.
//! - **Request shape:** `messages` is a non-empty array of
//!   `{role, content}` objects with `role ∈ {system, user, assistant}` and
//!   string-only `content`. Multipart content, tool roles, and non-empty
//!   tool declarations are unsupported shapes.
//! - **Token accounting (E2-15 architect override):** `actual_input_tokens`
//!   is computed by the facade from the EXACT provider-bound serialized
//!   request bytes with the factory's deterministic estimation rule,
//!   `len().div_ceil(4)` — the same rule the existing in-process callers
//!   use. Pre-call admission is an estimate-based gate by design;
//!   authoritative spend remains post-call gateway-metered accounting.
//!
//! The live conformance test (SALSA-2-10-07) is the capture-based proof
//! that the pinned runtime emits this exact profile; any deviation fails
//! loudly there instead of being silently accommodated here.

use crate::json::{self, Value};
use crate::prompt::{ContextSegment, DynamicSegment, PromptAssembly, SchemaSegment, StaticSegment};

/// The pinned agent runtime this profile was frozen against.
pub const CODEX_RUNTIME_PIN: &str = "rust-v0.171.0";

/// The pinned Claude Code runtime SALSA-3-31 freezes against (operator
/// authorization `docs/reports/phase-3/SALSA-3-31-runtime-authorization.md`
/// §1: Claude Code 2.1.331, stable channel, the only authorized release).
/// Phase A records its wire traffic with the dev-only capture listener
/// (`src/bin/claude-capture.rs`); the operator capture procedure
/// (`docs/reports/phase-3/SALSA-3-31-capture-procedure.md`) must name
/// exactly this release, asserted by
/// `claude_runtime_pin_agrees_with_the_capture_procedure_doc`.
pub const CLAUDE_RUNTIME_PIN: &str = "2.1.331";

/// SUPERSEDED (E2-19): the chat wire API, hard-rejected by the pinned
/// runtime at config load. The serving wire API is [`RESPONSES_WIRE_API`].
pub const WIRE_API: &str = "chat";

/// SUPERSEDED (E2-19): stable identifier for the frozen chat profile. The
/// serving profile is [`RESPONSES_PROFILE_ID`].
pub const PROFILE_ID: &str = "codex-rust-v0.171.0-chat-sse-v1";

/// The serving Claude wire API (SALSA-3-31 Phase B): the Anthropic
/// Messages API, the only API the pinned Claude Code runtime speaks.
pub const CLAUDE_MESSAGES_WIRE_API: &str = "messages";

/// Stable identifier for the frozen Claude Messages profile, carried on
/// observability events (`WireProfileSelected`). Frozen from the committed
/// operator capture (`tests/fixtures/claude-2.1.331-req-001.*`).
pub const CLAUDE_MESSAGES_PROFILE_ID: &str = "claude-2.1.331-messages-sse-v1";

/// Endpoint enumeration of the frozen Claude Messages profile: the pinned
/// runtime POSTs exactly `{base_url}/v1/messages?beta=true` (captured meta
/// fixture). The facade serves [`CLAUDE_MESSAGES_PATH`] and accepts only an
/// absent query or exactly [`CLAUDE_MESSAGES_QUERY`]; any other query — and
/// any other path (`/v1/messages/count_tokens`, `/api/hello`, …) — is
/// outside the enumeration and an unsupported shape.
pub const CLAUDE_MESSAGES_PATH: &str = "/v1/messages";
pub const CLAUDE_MESSAGES_QUERY: &str = "beta=true";

/// The `anthropic-version` value the pinned runtime emitted in the capture;
/// the facade forwards the agent's value upstream and falls back to this
/// captured one when the header is absent.
pub const CLAUDE_ANTHROPIC_VERSION: &str = "2023-06-01";

/// The serving Codex wire API (SALSA-2-20): the OpenAI responses API, the
/// only `wire_api` value the pinned runtime accepts.
pub const RESPONSES_WIRE_API: &str = "responses";

/// Stable identifier for the frozen responses profile, carried on
/// observability events (`codex_wire_profile_selected`).
pub const RESPONSES_PROFILE_ID: &str = "codex-rust-v0.171.0-responses-sse-v1";

/// Codex provider id used in `-c model_providers.<id>.…` overrides.
pub const PROVIDER_ID: &str = "mambo";

/// Environment variable Codex reads the bearer token from (`env_key`).
pub const TOKEN_ENV: &str = "MAMBO_STAGE_TOKEN";

/// Environment variables Codex forwards as identity headers
/// (`env_http_headers`), and the exact header names the facade enforces.
pub const REQUEST_ID_ENV: &str = "MAMBO_REQUEST_ID";
pub const STAGE_ID_ENV: &str = "MAMBO_STAGE_ID";
pub const STAGE_NAME_ENV: &str = "MAMBO_STAGE_NAME";
pub const REQUEST_ID_HEADER: &str = "x-mambo-request-id";
pub const STAGE_ID_HEADER: &str = "x-mambo-stage-id";
pub const STAGE_NAME_HEADER: &str = "x-mambo-stage-name";

/// Environment variables the pinned Claude Code runtime reads its facade
/// transport from (SALSA-3-31 capture procedure / operator authorization
/// §2: configuration travels EXCLUSIVELY via these variables — never argv,
/// never a configuration file). `CLAUDE_BASE_URL_ENV` carries the facade
/// origin WITHOUT a `/v1` suffix: the runtime derives
/// `{base}/v1/messages?beta=true` itself ([`CLAUDE_MESSAGES_PATH`]).
pub const CLAUDE_BASE_URL_ENV: &str = "ANTHROPIC_BASE_URL";
/// Bearer credential variable for the pinned Claude runtime (the Claude
/// counterpart of [`TOKEN_ENV`]); the facade sees it as `Bearer <token>`.
pub const CLAUDE_TOKEN_ENV: &str = "ANTHROPIC_AUTH_TOKEN";
/// Newline-separated `name: value` identity headers the runtime forwards
/// verbatim ([`REQUEST_ID_HEADER`], [`STAGE_ID_HEADER`],
/// [`STAGE_NAME_HEADER`]).
pub const CLAUDE_CUSTOM_HEADERS_ENV: &str = "ANTHROPIC_CUSTOM_HEADERS";
/// Model identity variable the pinned Claude runtime honors on the
/// Messages surface (MAMBO-3-56, gap #103): without it the harness assumes
/// its built-in default model, budgets context for the wrong window, emits
/// that model's compaction dialect (rejected by the frozen wire profile),
/// and self-accounts usage at the wrong list prices. The VALUE is always
/// the pinned route model resolved from configuration at registration —
/// never a literal in source.
pub const CLAUDE_MODEL_ENV: &str = "ANTHROPIC_MODEL";
/// Kill-switch variables (each set to `"1"`) suppressing every runtime
/// call that would bypass the facade base URL: nonessential traffic,
/// telemetry, error reporting, and auto-updates (capture procedure,
/// binding).
pub const CLAUDE_KILL_SWITCH_ENVS: &[&str] = &[
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
    "DISABLE_TELEMETRY",
    "DISABLE_ERROR_REPORTING",
    "DISABLE_UPDATES",
];

/// The three identity headers in the exact newline-separated `name: value`
/// shape the pinned Claude runtime forwards from
/// [`CLAUDE_CUSTOM_HEADERS_ENV`], matching the committed capture.
#[must_use]
pub fn claude_custom_headers(request_id: &str, stage_id: &str, stage_name: &str) -> String {
    format!(
        "{REQUEST_ID_HEADER}: {request_id}\n{STAGE_ID_HEADER}: {stage_id}\n{STAGE_NAME_HEADER}: {stage_name}"
    )
}

/// Default output-token cap when the request does not carry one; matches
/// the in-process caller precedent (`orchestration`).
pub const DEFAULT_MAX_OUTPUT_TOKENS: u64 = 16_384;

/// Top-level request keys the frozen profile accepts. Anything else is an
/// unsupported shape and fails closed. `tools` is accepted only when empty.
const ALLOWED_TOP_LEVEL_KEYS: &[&str] = &[
    "model",
    "messages",
    "stream",
    "stream_options",
    "max_completion_tokens",
    "max_tokens",
    "temperature",
    "top_p",
    "user",
    "reasoning_effort",
    "tools",
];

const ALLOWED_MESSAGE_KEYS: &[&str] = &["role", "content"];
const ALLOWED_ROLES: &[&str] = &["system", "user", "assistant"];

/// Fixed prefix-stable segments: the facade owns the static and schema
/// segments so the gateway's prompt volatility ordering holds for agent
/// traffic exactly as it does for in-process callers.
const STATIC_SEGMENT: &str =
    "MAMBO execution-stage facade; frozen Codex chat profile codex-rust-v0.171.0-chat-sse-v1.";
const SCHEMA_SEGMENT: &str = "openai.chat-completions.sse.v1";

/// Codex `-c` configuration overrides selecting the frozen responses
/// profile ([`RESPONSES_PROFILE_ID`]) for a facade reachable at `base_url`
/// (e.g. `http://host.docker.internal:<port>/v1`); the pinned runtime
/// derives `POST {base_url}/responses` from it. Token and identity values
/// travel ONLY through the environment (`explicit_environment`); they never
/// appear in configuration or argv. `model` is the pinned route model
/// (MAMBO-3-56, gap #103): the gateway splices it into every provider-bound
/// request regardless, but the runtime's own belief drives client-side
/// context budgeting and self-accounting, so the launch tells it the truth.
pub fn codex_config_overrides(base_url: &str, model: &str) -> Vec<String> {
    vec![
        format!("model={model}"),
        format!("model_providers.{PROVIDER_ID}.name={PROVIDER_ID}"),
        format!("model_providers.{PROVIDER_ID}.base_url={base_url}"),
        format!("model_providers.{PROVIDER_ID}.wire_api={RESPONSES_WIRE_API}"),
        format!("model_providers.{PROVIDER_ID}.env_key={TOKEN_ENV}"),
        format!(
            "model_providers.{PROVIDER_ID}.env_http_headers={{\"X-Mambo-Request-Id\"=\"{REQUEST_ID_ENV}\",\"X-Mambo-Stage-Id\"=\"{STAGE_ID_ENV}\",\"X-Mambo-Stage-Name\"=\"{STAGE_NAME_ENV}\"}}"
        ),
        // Upstream providers rate-limit in bursts (429 with Retry-After);
        // the runtime's default retry budget gave up mid-stage during the
        // Phase-2 dogfood. Raised so transient upstream throttling does not
        // kill an otherwise healthy stage; facade budget refusals are
        // terminal regardless of retries.
        format!("model_providers.{PROVIDER_ID}.request_max_retries=10"),
        format!("model_providers.{PROVIDER_ID}.stream_max_retries=10"),
        format!("model_provider={PROVIDER_ID}"),
    ]
}

/// A facade request accepted by the frozen profile.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedChatRequest {
    pub prompt: PromptAssembly,
    pub max_output_tokens: u64,
    /// The client-asserted `model` value when present (MAMBO-3-53): never
    /// forwarded — the routed model is authoritative — but surfaced so the
    /// facade can emit mismatch evidence when a harness silently asserts a
    /// model other than the pinned route's.
    pub client_model: Option<String>,
}

/// SUPERSEDED (E2-19): parse and validate a chat-completions request body
/// against the frozen chat profile. The serving parser is
/// [`parse_responses_request`]. Every violation is rejected before any
/// provider or session invocation; the returned reason never contains
/// message content.
pub(crate) fn parse_chat_request(body: &str) -> Result<ParsedChatRequest, String> {
    let value = json::parse(body).map_err(|error| format!("malformed JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "request must be a JSON object".to_owned())?;

    for key in object.keys() {
        if !ALLOWED_TOP_LEVEL_KEYS.contains(&key.as_str()) {
            return Err(format!("unsupported request field {key:?}"));
        }
    }

    // The frozen profile always streams; a non-streaming request is an
    // unsupported wire mode, never silently downgraded.
    match object.get("stream").and_then(Value::as_bool) {
        Some(true) => {}
        _ => return Err("unsupported wire mode: the frozen profile requires stream=true".into()),
    }

    if let Some(tools) = object.get("tools") {
        match tools.as_array() {
            Some([]) => {}
            _ => return Err("unsupported request shape: tool declarations".into()),
        }
    }
    let client_model = match object.get("model") {
        None => None,
        Some(model) => Some(
            model
                .as_str()
                .ok_or_else(|| "model must be a string when present".to_owned())?
                .to_owned(),
        ),
    };

    let messages = object
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "messages must be an array".to_owned())?;
    if messages.is_empty() {
        return Err("messages must not be empty".into());
    }

    let mut context = Vec::new();
    let mut dynamic = Vec::new();
    for message in messages {
        let fields = message
            .as_object()
            .ok_or_else(|| "each message must be an object".to_owned())?;
        for key in fields.keys() {
            if !ALLOWED_MESSAGE_KEYS.contains(&key.as_str()) {
                return Err(format!("unsupported message field {key:?}"));
            }
        }
        let role = fields
            .get("role")
            .and_then(Value::as_str)
            .ok_or_else(|| "message role must be a string".to_owned())?;
        if !ALLOWED_ROLES.contains(&role) {
            return Err(format!("unsupported message role {role:?}"));
        }
        let content = fields
            .get("content")
            .ok_or_else(|| "message content is required".to_owned())?;
        let content = content.as_str().ok_or_else(|| {
            "unsupported message shape: content must be a plain string".to_owned()
        })?;
        if role == "system" {
            context.push(format!("[system]\n{content}"));
        } else {
            dynamic.push(format!("[{role}]\n{content}"));
        }
    }

    let max_output_tokens = match (
        object.get("max_completion_tokens"),
        object.get("max_tokens"),
    ) {
        (Some(value), _) | (None, Some(value)) => value
            .as_u64()
            .filter(|tokens| *tokens > 0)
            .ok_or_else(|| "output token limit must be a positive integer".to_owned())?,
        (None, None) => DEFAULT_MAX_OUTPUT_TOKENS,
    };

    Ok(ParsedChatRequest {
        prompt: PromptAssembly::new(
            StaticSegment::new(STATIC_SEGMENT),
            SchemaSegment::new(SCHEMA_SEGMENT),
            ContextSegment::new(context.join("\n\n")),
            DynamicSegment::new(dynamic.join("\n\n")),
        ),
        max_output_tokens,
        client_model,
    })
}

/// Top-level request keys the frozen responses profile accepts — exactly
/// the set the pinned runtime emits (captured live, E2-19 post-ruling
/// probe). Anything else is an unsupported shape and fails closed. Tool
/// declarations ride INSIDE `input` as an `additional_tools` item and are
/// forwarded verbatim — a headless agent acts through them.
const RESPONSES_ALLOWED_TOP_LEVEL_KEYS: &[&str] = &[
    "model",
    "stream",
    "input",
    "tool_choice",
    "parallel_tool_calls",
    "reasoning",
    "store",
    "include",
    "prompt_cache_key",
    "text",
    "client_metadata",
];

/// A facade request accepted by the frozen responses profile. Holds the
/// byte span of the top-level `model` value so the provider-bound body can
/// be produced by splicing ONLY the routed model into the otherwise
/// verbatim agent request — the agent never chooses the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedResponsesRequest {
    model_span: (usize, usize),
    /// The client-asserted `model` value (MAMBO-3-53): never forwarded —
    /// the routed model is spliced over its span — but surfaced so the
    /// facade can emit mismatch evidence when the agent asserts a model
    /// other than the pinned route's.
    pub(crate) client_model: String,
}

impl ParsedResponsesRequest {
    /// The exact provider-bound serialized bytes: the validated agent body
    /// with the client-asserted `model` value replaced by the routed model
    /// and every other byte unchanged.
    pub(crate) fn provider_bound_body(&self, body: &str, routed_model: &str) -> String {
        let (start, end) = self.model_span;
        format!(
            "{}{}{}",
            &body[..start],
            crate::provider::encode_json_string(routed_model),
            &body[end..]
        )
    }
}

/// Parse and validate a responses-API request body against the frozen
/// responses profile (SALSA-2-20), fail closed: the exact captured key set
/// is the allowlist; `stream` must be `true` (never silently downgraded);
/// `store` must be `false` (the protocol is stateless per request); `input`
/// must be a non-empty array of objects; the client-asserted `model` must
/// be a string and is ignored and replaced by the routed model. Every
/// violation is rejected before any provider or session invocation; the
/// returned reason never contains message content.
pub(crate) fn parse_responses_request(body: &str) -> Result<ParsedResponsesRequest, String> {
    let value = json::parse(body).map_err(|error| format!("malformed JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "request must be a JSON object".to_owned())?;

    for key in object.keys() {
        if !RESPONSES_ALLOWED_TOP_LEVEL_KEYS.contains(&key.as_str()) {
            return Err(format!("unsupported request field {key:?}"));
        }
    }

    // The frozen profile always streams; a non-streaming request is an
    // unsupported wire mode, never silently downgraded.
    match object.get("stream").and_then(Value::as_bool) {
        Some(true) => {}
        _ => return Err("unsupported wire mode: the frozen profile requires stream=true".into()),
    }

    // The frozen profile is stateless per request: the pinned runtime
    // replays full history in `input` and asserts `store: false`. A
    // storing request is an unsupported persistence mode.
    match object.get("store").and_then(Value::as_bool) {
        Some(false) => {}
        _ => {
            return Err(
                "unsupported persistence mode: the frozen profile requires store=false".into(),
            );
        }
    }

    let input = object
        .get("input")
        .and_then(Value::as_array)
        .ok_or_else(|| "input must be an array".to_owned())?;
    if input.is_empty() {
        return Err("input must not be empty".into());
    }
    if input.iter().any(|item| item.as_object().is_none()) {
        return Err("each input item must be an object".into());
    }

    let client_model = object
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| "model must be a string".to_owned())?
        .to_owned();

    // Byte spans over the raw body for the model splice; duplicated
    // top-level keys fail closed here (an ambiguous splice target).
    let spans = json::top_level_value_spans(body)?;
    let model_span = spans
        .get("model")
        .copied()
        .ok_or_else(|| "model must be a string".to_owned())?;
    Ok(ParsedResponsesRequest {
        model_span,
        client_model,
    })
}

/// Top-level request keys the frozen Claude Messages profile accepts —
/// exactly the set the pinned runtime emitted in the committed capture
/// fixture (`claude-2.1.331-req-001.body.json`), never derived from
/// documentation. Anything else is an unsupported shape and fails closed.
/// `system`, `tools`, `metadata`, `thinking`, `context_management`, and
/// `output_config` are forwarded verbatim — a headless agent acts through
/// its tool declarations.
const CLAUDE_MESSAGES_ALLOWED_TOP_LEVEL_KEYS: &[&str] = &[
    "model",
    "messages",
    "system",
    "tools",
    "metadata",
    "max_tokens",
    "thinking",
    "context_management",
    "output_config",
    "stream",
];

/// Per-message keys and roles of the frozen Claude Messages profile. The
/// captured request carries `user` messages; `assistant` is the role the
/// conformant reply stream assigns (`message_start`), which the stateless
/// runtime replays in multi-turn history. Anthropic system text rides in
/// top-level `system`, never as a message role.
const CLAUDE_ALLOWED_MESSAGE_KEYS: &[&str] = &["role", "content"];
const CLAUDE_ALLOWED_ROLES: &[&str] = &["user", "assistant"];

/// A facade request accepted by the frozen Claude Messages profile. Like
/// [`ParsedResponsesRequest`], it holds the byte span of the top-level
/// `model` value so the provider-bound body is produced by splicing ONLY
/// the routed model into the otherwise verbatim agent request — the agent
/// never chooses the model. `max_output_tokens` is the captured required
/// `max_tokens` value, used for budget admission (the clamp itself is not
/// enforceable on a verbatim pass-through; the refusal before the call is).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedMessagesRequest {
    model_span: (usize, usize),
    pub max_output_tokens: u64,
    /// The client-asserted `model` value (MAMBO-3-53): never forwarded —
    /// the routed model is spliced over its span — but surfaced so the
    /// facade can emit mismatch evidence when the agent asserts a model
    /// other than the pinned route's.
    pub client_model: String,
}

impl ParsedMessagesRequest {
    /// The exact provider-bound serialized bytes: the validated agent body
    /// with the client-asserted `model` value replaced by the routed model
    /// and every other byte unchanged.
    pub(crate) fn provider_bound_body(&self, body: &str, routed_model: &str) -> String {
        let (start, end) = self.model_span;
        format!(
            "{}{}{}",
            &body[..start],
            crate::provider::encode_json_string(routed_model),
            &body[end..]
        )
    }
}

/// Parse and validate an Anthropic Messages request body against the frozen
/// Claude Messages profile (SALSA-3-31 Phase B), fail closed: the exact
/// captured key set is the allowlist; `stream` must be `true` (never
/// silently downgraded); `messages` must be a non-empty array of
/// `{role, content}` objects with `role ∈ {user, assistant}`; `max_tokens`
/// must be a positive integer (the captured runtime always sends one); the
/// client-asserted `model` must be a string and is ignored and replaced by
/// the routed model. Every violation is rejected before any provider or
/// session invocation; the returned reason never contains message content.
pub(crate) fn parse_messages_request(body: &str) -> Result<ParsedMessagesRequest, String> {
    let value = json::parse(body).map_err(|error| format!("malformed JSON: {error}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "request must be a JSON object".to_owned())?;

    for key in object.keys() {
        if !CLAUDE_MESSAGES_ALLOWED_TOP_LEVEL_KEYS.contains(&key.as_str()) {
            return Err(format!("unsupported request field {key:?}"));
        }
    }

    // The frozen profile always streams; a non-streaming request is an
    // unsupported wire mode, never silently downgraded.
    match object.get("stream").and_then(Value::as_bool) {
        Some(true) => {}
        _ => return Err("unsupported wire mode: the frozen profile requires stream=true".into()),
    }

    let messages = object
        .get("messages")
        .and_then(Value::as_array)
        .ok_or_else(|| "messages must be an array".to_owned())?;
    if messages.is_empty() {
        return Err("messages must not be empty".into());
    }
    for message in messages {
        let fields = message
            .as_object()
            .ok_or_else(|| "each message must be an object".to_owned())?;
        for key in fields.keys() {
            if !CLAUDE_ALLOWED_MESSAGE_KEYS.contains(&key.as_str()) {
                return Err(format!("unsupported message field {key:?}"));
            }
        }
        let role = fields
            .get("role")
            .and_then(Value::as_str)
            .ok_or_else(|| "message role must be a string".to_owned())?;
        if !CLAUDE_ALLOWED_ROLES.contains(&role) {
            return Err(format!("unsupported message role {role:?}"));
        }
        if fields.get("content").is_none() {
            return Err("message content is required".into());
        }
    }

    if let Some(tools) = object.get("tools")
        && tools.as_array().is_none()
    {
        return Err("tools must be an array when present".into());
    }

    let max_output_tokens = object
        .get("max_tokens")
        .and_then(Value::as_u64)
        .filter(|tokens| *tokens > 0)
        .ok_or_else(|| "max_tokens must be a positive integer".to_owned())?;

    let client_model = object
        .get("model")
        .and_then(Value::as_str)
        .ok_or_else(|| "model must be a string".to_owned())?
        .to_owned();

    // Byte spans over the raw body for the model splice; duplicated
    // top-level keys fail closed here (an ambiguous splice target).
    let spans = json::top_level_value_spans(body)?;
    let model_span = spans
        .get("model")
        .copied()
        .ok_or_else(|| "model must be a string".to_owned())?;
    Ok(ParsedMessagesRequest {
        model_span,
        max_output_tokens,
        client_model,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact request body the pinned runtime POSTed to
    /// `{base_url}/responses` (captured live, E2-19 post-ruling probe).
    const CAPTURED_RESPONSES_REQUEST: &str =
        include_str!("../tests/fixtures/codex-0.171.0-responses-request.json");

    /// The exact request body and redacted metadata the pinned Claude Code
    /// runtime POSTed to `{base_url}/v1/messages?beta=true` (operator
    /// capture, SALSA-3-31 Phase A).
    const CAPTURED_MESSAGES_REQUEST: &str =
        include_str!("../tests/fixtures/claude-2.1.331-req-001.body.json");
    const CAPTURED_MESSAGES_META: &str =
        include_str!("../tests/fixtures/claude-2.1.331-req-001.meta.txt");

    fn request(extra: &str) -> String {
        format!(
            "{{\"model\":\"m\",\"stream\":true,\"messages\":[{{\"role\":\"system\",\"content\":\"sys\"}},{{\"role\":\"user\",\"content\":\"hi\"}}]{extra}}}"
        )
    }

    #[test]
    fn accepts_the_frozen_streaming_chat_shape() {
        let parsed = parse_chat_request(&request("")).expect("conforming request");
        assert_eq!(parsed.max_output_tokens, DEFAULT_MAX_OUTPUT_TOKENS);
        let messages = parsed.prompt.messages_json();
        assert!(messages.contains("[system]\\nsys"));
        assert!(messages.contains("[user]\\nhi"));
    }

    #[test]
    fn honors_explicit_output_token_limits() {
        let parsed = parse_chat_request(&request(",\"max_completion_tokens\":512"))
            .expect("conforming request");
        assert_eq!(parsed.max_output_tokens, 512);
        let parsed =
            parse_chat_request(&request(",\"max_tokens\":64")).expect("conforming request");
        assert_eq!(parsed.max_output_tokens, 64);
    }

    #[test]
    fn rejects_non_streaming_requests_instead_of_downgrading() {
        let body = request("").replace("\"stream\":true", "\"stream\":false");
        assert!(parse_chat_request(&body).unwrap_err().contains("wire mode"));
        let body = "{\"messages\":[{\"role\":\"user\",\"content\":\"hi\"}]}";
        assert!(parse_chat_request(body).unwrap_err().contains("wire mode"));
    }

    #[test]
    fn rejects_multipart_content_tool_shapes_and_unknown_fields() {
        let multipart = "{\"stream\":true,\"messages\":[{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}]}";
        assert!(
            parse_chat_request(multipart)
                .unwrap_err()
                .contains("plain string")
        );
        let tools = request(",\"tools\":[{\"type\":\"function\"}]");
        assert!(
            parse_chat_request(&tools)
                .unwrap_err()
                .contains("tool declarations")
        );
        let empty_tools = request(",\"tools\":[]");
        assert!(parse_chat_request(&empty_tools).is_ok());
        let unknown = request(",\"logit_bias\":{}");
        assert!(
            parse_chat_request(&unknown)
                .unwrap_err()
                .contains("unsupported request field")
        );
        let tool_role = "{\"stream\":true,\"messages\":[{\"role\":\"tool\",\"content\":\"x\"}]}";
        assert!(
            parse_chat_request(tool_role)
                .unwrap_err()
                .contains("unsupported message role")
        );
        let extra_message_key = "{\"stream\":true,\"messages\":[{\"role\":\"user\",\"content\":\"x\",\"tool_calls\":[]}]}";
        assert!(
            parse_chat_request(extra_message_key)
                .unwrap_err()
                .contains("unsupported message field")
        );
    }

    #[test]
    fn rejects_malformed_and_empty_requests() {
        assert!(parse_chat_request("not json").is_err());
        assert!(parse_chat_request("[]").is_err());
        assert!(
            parse_chat_request("{\"stream\":true,\"messages\":[]}")
                .unwrap_err()
                .contains("empty")
        );
        assert!(
            parse_chat_request(&request(",\"max_tokens\":0"))
                .unwrap_err()
                .contains("positive integer")
        );
    }

    #[test]
    fn config_overrides_select_the_profile_without_secret_values() {
        let overrides =
            codex_config_overrides("http://host.docker.internal:43117/v1", "routed-model");
        let joined = overrides.join(" ");
        // E2-19: the pinned runtime hard-rejects wire_api=chat; the
        // overrides select the frozen responses profile.
        assert!(joined.contains("wire_api=responses"));
        assert!(!joined.contains("wire_api=chat"));
        // MAMBO-3-56: the pinned route model reaches the runtime as a
        // top-level `model` override (placeholder here; real identifiers
        // exist only under config/ and are threaded at registration).
        assert!(overrides.contains(&"model=routed-model".to_owned()));
        assert!(joined.contains("env_key=MAMBO_STAGE_TOKEN"));
        assert!(joined.contains("base_url=http://host.docker.internal:43117/v1"));
        assert!(joined.contains("X-Mambo-Request-Id"));
        assert!(joined.contains("request_max_retries=10"));
        assert!(joined.contains("stream_max_retries=10"));
        // Configuration names environment variables, never their values.
        assert!(!joined.contains("Bearer"));
    }

    #[test]
    fn identical_prefixes_for_identical_system_context() {
        let first = parse_chat_request(&request("")).expect("first");
        let second_body = request("").replace("\"content\":\"hi\"", "\"content\":\"different\"");
        let second = parse_chat_request(&second_body).expect("second");
        assert_eq!(first.prompt.stable_prefix(), second.prompt.stable_prefix());
    }

    /// A minimal conforming responses-profile body (placeholder model name;
    /// real model names exist only under `config/`).
    fn responses_request(extra: &str) -> String {
        format!(
            "{{\"model\":\"agent-asserted-model\",\"stream\":true,\"store\":false,\"input\":[{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"hi\"}}]}}]{extra}}}"
        )
    }

    #[test]
    fn accepts_the_captured_pinned_runtime_request_unchanged() {
        let parsed = parse_responses_request(CAPTURED_RESPONSES_REQUEST)
            .expect("the captured 0.171.0 fixture conforms to the frozen profile");
        // The model splice replaces ONLY the client-asserted model value:
        // every other byte of the 61369-byte capture is forwarded verbatim.
        let bound = parsed.provider_bound_body(CAPTURED_RESPONSES_REQUEST, "routed-model");
        assert!(bound.starts_with("{\"model\":\"routed-model\",\"stream\":true,"));
        let original_tail = CAPTURED_RESPONSES_REQUEST
            .split_once(",\"stream\":true,")
            .expect("fixture carries stream")
            .1;
        assert!(bound.ends_with(original_tail));
    }

    #[test]
    fn claude_runtime_pin_agrees_with_the_capture_procedure_doc() {
        const PROCEDURE_DOC: &str =
            include_str!("../../../docs/reports/phase-3/SALSA-3-31-capture-procedure.md");
        let declared = PROCEDURE_DOC
            .lines()
            .find_map(|line| line.strip_prefix("Pinned runtime: Claude Code "))
            .expect("the capture procedure doc declares its pinned runtime");
        assert_eq!(declared.trim(), CLAUDE_RUNTIME_PIN);
        // The procedure's artifact path and fixture names carry the same pin.
        assert!(PROCEDURE_DOC.contains(&format!("claude-code-{CLAUDE_RUNTIME_PIN}")));
        assert!(PROCEDURE_DOC.contains(&format!("claude-{CLAUDE_RUNTIME_PIN}-req-")));
    }

    #[test]
    fn accepts_the_minimal_conforming_responses_shape_with_all_captured_keys() {
        parse_responses_request(&responses_request("")).expect("minimal conforming request");
        let full = responses_request(
            ",\"tool_choice\":\"auto\",\"parallel_tool_calls\":false,\"reasoning\":{\"effort\":\"low\"},\"include\":[],\"prompt_cache_key\":\"k\",\"text\":{\"verbosity\":\"low\"},\"client_metadata\":{}",
        );
        parse_responses_request(&full).expect("every captured top-level key is accepted");
    }

    #[test]
    fn rejects_unknown_top_level_keys_with_a_distinct_reason() {
        let body = responses_request(",\"max_output_tokens\":64");
        assert!(
            parse_responses_request(&body)
                .unwrap_err()
                .contains("unsupported request field")
        );
    }

    #[test]
    fn rejects_non_streaming_responses_requests_instead_of_downgrading() {
        let body = responses_request("").replace("\"stream\":true", "\"stream\":false");
        assert!(
            parse_responses_request(&body)
                .unwrap_err()
                .contains("stream=true")
        );
        let absent = "{\"model\":\"m\",\"store\":false,\"input\":[{\"type\":\"message\"}]}";
        assert!(
            parse_responses_request(absent)
                .unwrap_err()
                .contains("stream=true")
        );
    }

    #[test]
    fn rejects_storing_requests_with_a_distinct_reason() {
        let body = responses_request("").replace("\"store\":false", "\"store\":true");
        assert!(
            parse_responses_request(&body)
                .unwrap_err()
                .contains("store=false")
        );
        let absent = "{\"model\":\"m\",\"stream\":true,\"input\":[{\"type\":\"message\"}]}";
        assert!(
            parse_responses_request(absent)
                .unwrap_err()
                .contains("store=false")
        );
    }

    #[test]
    fn rejects_empty_input_with_a_distinct_reason() {
        let body = "{\"model\":\"m\",\"stream\":true,\"store\":false,\"input\":[]}";
        assert_eq!(
            parse_responses_request(body).unwrap_err(),
            "input must not be empty"
        );
        let not_array = "{\"model\":\"m\",\"stream\":true,\"store\":false,\"input\":\"x\"}";
        assert_eq!(
            parse_responses_request(not_array).unwrap_err(),
            "input must be an array"
        );
        let scalar_item = "{\"model\":\"m\",\"stream\":true,\"store\":false,\"input\":[1]}";
        assert_eq!(
            parse_responses_request(scalar_item).unwrap_err(),
            "each input item must be an object"
        );
    }

    #[test]
    fn rejects_malformed_bodies_and_ambiguous_model_shapes() {
        assert!(
            parse_responses_request("not json")
                .unwrap_err()
                .contains("malformed JSON")
        );
        assert!(
            parse_responses_request("[]")
                .unwrap_err()
                .contains("JSON object")
        );
        let missing_model = "{\"stream\":true,\"store\":false,\"input\":[{\"type\":\"message\"}]}";
        assert_eq!(
            parse_responses_request(missing_model).unwrap_err(),
            "model must be a string"
        );
        let non_string_model =
            "{\"model\":7,\"stream\":true,\"store\":false,\"input\":[{\"type\":\"message\"}]}";
        assert_eq!(
            parse_responses_request(non_string_model).unwrap_err(),
            "model must be a string"
        );
        // A duplicated model key is an ambiguous splice target: fail closed.
        let duplicated = "{\"model\":\"a\",\"model\":\"b\",\"stream\":true,\"store\":false,\"input\":[{\"type\":\"message\"}]}";
        assert!(
            parse_responses_request(duplicated)
                .unwrap_err()
                .contains("duplicate request field")
        );
    }

    #[test]
    fn validation_reasons_never_echo_message_content() {
        let marker = "SECRET-CONTENT-MARKER";
        for body in [
            format!(
                "{{\"model\":\"m\",\"stream\":false,\"store\":false,\"input\":[{{\"type\":\"message\",\"content\":\"{marker}\"}}]}}"
            ),
            format!("{{\"model\":\"m\",\"stream\":true,\"store\":false,\"input\":\"{marker}\"}}"),
            format!("{{\"model\":\"m\",\"stream\":true,\"store\":false,\"input\":[\"{marker}\"]}}"),
        ] {
            let reason = parse_responses_request(&body).unwrap_err();
            assert!(!reason.contains(marker), "reason echoed content: {reason}");
        }
    }

    /// A minimal conforming Claude Messages body (placeholder model name;
    /// real model names exist only under `config/`).
    fn messages_request(extra: &str) -> String {
        format!(
            "{{\"model\":\"agent-asserted-model\",\"messages\":[{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"hi\"}}]}}],\"max_tokens\":1024,\"stream\":true{extra}}}"
        )
    }

    #[test]
    fn accepts_the_captured_claude_messages_request_unchanged() {
        let parsed = parse_messages_request(CAPTURED_MESSAGES_REQUEST)
            .expect("the captured 2.1.331 fixture conforms to the frozen profile");
        assert_eq!(parsed.max_output_tokens, 32_000);
        // The model splice replaces ONLY the client-asserted model value:
        // every other byte of the capture is forwarded verbatim.
        let bound = parsed.provider_bound_body(CAPTURED_MESSAGES_REQUEST, "routed-model");
        assert!(bound.starts_with("{\"model\":\"routed-model\",\"messages\":"));
        let original_tail = CAPTURED_MESSAGES_REQUEST
            .split_once(",\"messages\":")
            .expect("fixture carries messages")
            .1;
        assert!(bound.ends_with(original_tail));
    }

    /// The captured meta fixture proves the frozen endpoint enumeration and
    /// the environment-only credential/identity transport (AC6): the
    /// runtime emitted exactly one credential header (`authorization`,
    /// i.e. `ANTHROPIC_AUTH_TOKEN` → `Bearer`, redacted in the fixture),
    /// no `x-api-key`, and all three identity headers.
    #[test]
    fn claude_fixture_meta_proves_the_enumeration_and_env_only_transport() {
        assert_eq!(
            CLAUDE_MESSAGES_PROFILE_ID,
            format!("claude-{CLAUDE_RUNTIME_PIN}-messages-sse-v1")
        );
        assert!(CAPTURED_MESSAGES_META.starts_with(&format!(
            "method: POST\npath: {CLAUDE_MESSAGES_PATH}\nquery: {CLAUDE_MESSAGES_QUERY}\n"
        )));
        assert!(CAPTURED_MESSAGES_META.contains("authorization: [REDACTED]\n"));
        assert!(!CAPTURED_MESSAGES_META.contains("x-api-key"));
        assert!(!CAPTURED_MESSAGES_META.contains("Bearer "));
        assert!(CAPTURED_MESSAGES_META.contains(CLAUDE_ANTHROPIC_VERSION));
        // The capture is recorded history (SALSA-3-31 Phase A) and predates
        // the MAMBO rebrand: the fixture carries the identity headers under
        // their historical `x-salsa-*` names. The runtime forwards whatever
        // header names `ANTHROPIC_CUSTOM_HEADERS` carries verbatim, so the
        // capture still proves the env-only identity transport for the
        // renamed `x-mambo-*` headers the facade enforces today.
        for header in [
            "x-salsa-request-id",
            "x-salsa-stage-id",
            "x-salsa-stage-name",
        ] {
            assert!(
                CAPTURED_MESSAGES_META.contains(&format!("{header}: ")),
                "identity header {header} must be present in the capture"
            );
        }
    }

    /// AC5: deliberately perturbed variants of the committed fixture are
    /// refused — extra top-level key, wrong role, non-streaming.
    #[test]
    fn perturbed_claude_fixtures_are_refused() {
        let extra_key =
            CAPTURED_MESSAGES_REQUEST.replacen("{\"model\":", "{\"logit_bias\":{},\"model\":", 1);
        assert!(
            parse_messages_request(&extra_key)
                .unwrap_err()
                .contains("unsupported request field")
        );
        let wrong_role = CAPTURED_MESSAGES_REQUEST.replacen(
            "\"messages\":[{\"role\":\"user\"",
            "\"messages\":[{\"role\":\"tool\"",
            1,
        );
        assert!(
            parse_messages_request(&wrong_role)
                .unwrap_err()
                .contains("unsupported message role")
        );
        let non_streaming =
            CAPTURED_MESSAGES_REQUEST.replacen("\"stream\":true", "\"stream\":false", 1);
        assert!(
            parse_messages_request(&non_streaming)
                .unwrap_err()
                .contains("stream=true")
        );
    }

    #[test]
    fn accepts_the_minimal_conforming_messages_shape_with_all_captured_keys() {
        parse_messages_request(&messages_request("")).expect("minimal conforming request");
        let full = messages_request(
            ",\"system\":[{\"type\":\"text\",\"text\":\"sys\"}],\"tools\":[{\"name\":\"Bash\"}],\"metadata\":{\"user_id\":\"u\"},\"thinking\":{\"type\":\"adaptive\"},\"context_management\":{\"edits\":[]},\"output_config\":{\"effort\":\"high\"}",
        );
        parse_messages_request(&full).expect("every captured top-level key is accepted");
        // Assistant turns come back in multi-turn history.
        let multi_turn = messages_request("").replacen(
            "\"messages\":[",
            "\"messages\":[{\"role\":\"assistant\",\"content\":[{\"type\":\"text\",\"text\":\"prior\"}]},",
            1,
        );
        parse_messages_request(&multi_turn).expect("assistant history is accepted");
    }

    #[test]
    fn rejects_non_streaming_and_malformed_messages_requests() {
        let absent_stream = messages_request("").replacen(",\"stream\":true", "", 1);
        assert!(
            parse_messages_request(&absent_stream)
                .unwrap_err()
                .contains("stream=true")
        );
        assert!(
            parse_messages_request("not json")
                .unwrap_err()
                .contains("malformed JSON")
        );
        assert!(
            parse_messages_request("[]")
                .unwrap_err()
                .contains("JSON object")
        );
        let empty = messages_request("").replacen(
            "\"messages\":[{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}]",
            "\"messages\":[]",
            1,
        );
        assert_eq!(
            parse_messages_request(&empty).unwrap_err(),
            "messages must not be empty"
        );
        let scalar_message = messages_request("").replacen(
            "{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}",
            "1",
            1,
        );
        assert_eq!(
            parse_messages_request(&scalar_message).unwrap_err(),
            "each message must be an object"
        );
        let extra_message_key = messages_request("").replacen(
            "{\"role\":\"user\",",
            "{\"role\":\"user\",\"tool_calls\":[],",
            1,
        );
        assert!(
            parse_messages_request(&extra_message_key)
                .unwrap_err()
                .contains("unsupported message field")
        );
        let non_array_tools = messages_request(",\"tools\":\"x\"");
        assert!(
            parse_messages_request(&non_array_tools)
                .unwrap_err()
                .contains("tools must be an array")
        );
    }

    #[test]
    fn rejects_bad_max_tokens_and_ambiguous_model_shapes() {
        let zero = messages_request("").replacen("\"max_tokens\":1024", "\"max_tokens\":0", 1);
        assert!(
            parse_messages_request(&zero)
                .unwrap_err()
                .contains("max_tokens")
        );
        let absent = messages_request("").replacen(",\"max_tokens\":1024", "", 1);
        assert!(
            parse_messages_request(&absent)
                .unwrap_err()
                .contains("max_tokens")
        );
        let non_string_model =
            messages_request("").replacen("\"model\":\"agent-asserted-model\"", "\"model\":7", 1);
        assert_eq!(
            parse_messages_request(&non_string_model).unwrap_err(),
            "model must be a string"
        );
        // A duplicated model key is an ambiguous splice target: fail closed.
        let duplicated = messages_request("").replacen(
            "{\"model\":\"agent-asserted-model\",",
            "{\"model\":\"a\",\"model\":\"agent-asserted-model\",",
            1,
        );
        assert!(
            parse_messages_request(&duplicated)
                .unwrap_err()
                .contains("duplicate request field")
        );
    }

    #[test]
    fn messages_validation_reasons_never_echo_message_content() {
        let marker = "SECRET-CONTENT-MARKER";
        for body in [
            format!(
                "{{\"model\":\"m\",\"messages\":[{{\"role\":\"user\",\"content\":\"{marker}\"}}],\"max_tokens\":8,\"stream\":false}}"
            ),
            format!(
                "{{\"model\":\"m\",\"messages\":\"{marker}\",\"max_tokens\":8,\"stream\":true}}"
            ),
            format!(
                "{{\"model\":\"m\",\"messages\":[\"{marker}\"],\"max_tokens\":8,\"stream\":true}}"
            ),
        ] {
            let reason = parse_messages_request(&body).unwrap_err();
            assert!(!reason.contains(marker), "reason echoed content: {reason}");
        }
    }
}
