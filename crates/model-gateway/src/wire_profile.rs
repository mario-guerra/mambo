//! Frozen Codex wire profile (SALSA-2-10-01).
//!
//! Exactly ONE provider-wire profile is supported for the pinned agent
//! runtime (Codex CLI `rust-v0.171.0`, installed in the Plane A sandbox
//! image by SALSA-2-09). The facade accepts requests that conform to this
//! profile and rejects every other shape before any provider or session
//! invocation — fail closed, never degrade or guess.
//!
//! The profile freezes:
//! - **Wire API:** OpenAI-compatible `chat` completions at
//!   `POST {base_url}/chat/completions`, always streaming (`stream: true`
//!   required; SSE response framing with a terminal usage event and
//!   `data: [DONE]`). A non-streaming request is an unsupported shape.
//! - **Authentication transport:** Codex `model_providers.<id>.env_key`
//!   reads the per-launch bearer token from the `SALSA_STAGE_TOKEN`
//!   environment variable (injected only via the sandbox
//!   `explicit_environment`) and emits `Authorization: Bearer <token>`.
//! - **Identity transport:** Codex `model_providers.<id>.env_http_headers`
//!   emits `X-Salsa-Request-Id`, `X-Salsa-Stage-Id`, and
//!   `X-Salsa-Stage-Name` from the `SALSA_REQUEST_ID`, `SALSA_STAGE_ID`,
//!   and `SALSA_STAGE_NAME` environment variables on every request.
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

/// The only supported Codex wire API.
pub const WIRE_API: &str = "chat";

/// Stable identifier for the frozen profile, carried on observability
/// events (`codex_wire_profile_selected`).
pub const PROFILE_ID: &str = "codex-rust-v0.171.0-chat-sse-v1";

/// Codex provider id used in `-c model_providers.<id>.…` overrides.
pub const PROVIDER_ID: &str = "salsa";

/// Environment variable Codex reads the bearer token from (`env_key`).
pub const TOKEN_ENV: &str = "SALSA_STAGE_TOKEN";

/// Environment variables Codex forwards as identity headers
/// (`env_http_headers`), and the exact header names the facade enforces.
pub const REQUEST_ID_ENV: &str = "SALSA_REQUEST_ID";
pub const STAGE_ID_ENV: &str = "SALSA_STAGE_ID";
pub const STAGE_NAME_ENV: &str = "SALSA_STAGE_NAME";
pub const REQUEST_ID_HEADER: &str = "x-salsa-request-id";
pub const STAGE_ID_HEADER: &str = "x-salsa-stage-id";
pub const STAGE_NAME_HEADER: &str = "x-salsa-stage-name";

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
    "SALSA execution-stage facade; frozen Codex chat profile codex-rust-v0.171.0-chat-sse-v1.";
const SCHEMA_SEGMENT: &str = "openai.chat-completions.sse.v1";

/// Codex `-c` configuration overrides selecting this profile for a facade
/// reachable at `base_url` (e.g. `http://host.docker.internal:<port>/v1`).
/// Token and identity values travel ONLY through the environment
/// (`explicit_environment`); they never appear in configuration or argv.
pub fn codex_config_overrides(base_url: &str) -> Vec<String> {
    vec![
        format!("model_providers.{PROVIDER_ID}.name={PROVIDER_ID}"),
        format!("model_providers.{PROVIDER_ID}.base_url={base_url}"),
        format!("model_providers.{PROVIDER_ID}.wire_api={WIRE_API}"),
        format!("model_providers.{PROVIDER_ID}.env_key={TOKEN_ENV}"),
        format!(
            "model_providers.{PROVIDER_ID}.env_http_headers={{\"X-Salsa-Request-Id\"=\"{REQUEST_ID_ENV}\",\"X-Salsa-Stage-Id\"=\"{STAGE_ID_ENV}\",\"X-Salsa-Stage-Name\"=\"{STAGE_NAME_ENV}\"}}"
        ),
        format!("model_provider={PROVIDER_ID}"),
    ]
}

/// A facade request accepted by the frozen profile.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedChatRequest {
    pub prompt: PromptAssembly,
    pub max_output_tokens: u64,
}

/// Parse and validate a chat-completions request body against the frozen
/// profile. Every violation is rejected before any provider or session
/// invocation; the returned reason never contains message content.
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
    if let Some(model) = object.get("model")
        && model.as_str().is_none()
    {
        return Err("model must be a string when present".into());
    }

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
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let overrides = codex_config_overrides("http://host.docker.internal:43117/v1");
        let joined = overrides.join(" ");
        assert!(joined.contains("wire_api=chat"));
        assert!(joined.contains("env_key=SALSA_STAGE_TOKEN"));
        assert!(joined.contains("base_url=http://host.docker.internal:43117/v1"));
        assert!(joined.contains("X-Salsa-Request-Id"));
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
}
