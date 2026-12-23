use std::{env, fmt, time::Duration};

use reqwest::{Client, StatusCode};

use crate::{json, prompt::PromptAssembly};

const BASE_URL_ENV: &str = "MAMBO_MODEL_GATEWAY_BASE_URL";
const API_KEY_ENV: &str = "MAMBO_MODEL_GATEWAY_API_KEY";

/// SALSA-3-31 Phase B: the Anthropic-native Messages deployment is a
/// DIFFERENT upstream resource/credential pair from the OpenAI-compatible
/// one, configured environment-only like it.
pub const ANTHROPIC_BASE_URL_ENV: &str = "MAMBO_ANTHROPIC_BASE_URL";
pub const ANTHROPIC_API_KEY_ENV: &str = "MAMBO_ANTHROPIC_API_KEY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderUsage {
    pub input_tokens: u64,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderResponse {
    pub content: String,
    pub finish_reason: Option<String>,
    pub usage: ProviderUsage,
    pub reported_cost_usd: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    Transport(String),
    Client { status: u16, body: String },
    Server { status: u16, body: String },
    Timeout,
    InvalidResponse(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(reason) => write!(f, "provider transport error: {reason}"),
            Self::Client { status, .. } => write!(f, "provider client error: HTTP {status}"),
            Self::Server { status, .. } => write!(f, "provider server error: HTTP {status}"),
            Self::Timeout => write!(f, "provider timeout"),
            Self::InvalidResponse(reason) => write!(f, "invalid provider response: {reason}"),
        }
    }
}

impl std::error::Error for ProviderError {}

/// A buffered verbatim relay of an upstream responses-API SSE stream
/// (SALSA-2-20): the exact bytes to forward to the agent, plus the actual
/// usage extracted from the terminal `response.completed` event.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResponsesRelay {
    pub sse_body: String,
    pub usage: ProviderUsage,
    pub reported_cost_usd: Option<f64>,
}

/// A buffered verbatim relay of an upstream Anthropic Messages SSE stream
/// (SALSA-3-31 Phase B): the exact bytes to forward to the agent, plus the
/// actual usage extracted from the `message_start`/`message_delta` events.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MessagesRelay {
    pub sse_body: String,
    pub usage: ProviderUsage,
    pub reported_cost_usd: Option<f64>,
}

/// Provider client for the Anthropic-native Messages API (SALSA-3-31 Phase
/// B): a buffered verbatim SSE relay mirroring
/// [`OpenAiCompatibleClient::relay_responses`]. Its upstream is a separate
/// resource/credential pair (`MAMBO_ANTHROPIC_*`) from the
/// OpenAI-compatible client's; the bearer token travels only via the
/// standard `Authorization` header (the same convention the captured
/// runtime used), never in a URL or body.
#[derive(Debug, Clone)]
pub struct AnthropicMessagesClient {
    client: Client,
    messages_endpoint: String,
    api_key: String,
}

impl AnthropicMessagesClient {
    pub fn from_env(timeout: Duration) -> Result<Self, ProviderError> {
        let base_url = required_nonempty_env(ANTHROPIC_BASE_URL_ENV)?;
        let api_key = required_nonempty_env(ANTHROPIC_API_KEY_ENV)?;
        Self::new(base_url, api_key, timeout)
    }

    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, ProviderError> {
        let client = Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(map_reqwest_error)?;
        let base_url = base_url.into();
        let base = base_url.trim_end_matches('/');
        Ok(Self {
            client,
            // The frozen endpoint enumeration (wire_profile): the pinned
            // runtime POSTs `/v1/messages?beta=true` and the relay preserves
            // that exact captured form upstream.
            messages_endpoint: format!(
                "{base}{}?{}",
                crate::wire_profile::CLAUDE_MESSAGES_PATH,
                crate::wire_profile::CLAUDE_MESSAGES_QUERY
            ),
            api_key: api_key.into(),
        })
    }

    /// SALSA-3-31 pass-through: POST the exact provider-bound bytes to the
    /// upstream `/v1/messages?beta=true` endpoint, forwarding the agent's
    /// `anthropic-version` and (when present) `anthropic-beta` headers,
    /// buffer the streamed SSE response fully (so transport-class retries
    /// always happen before the first byte is relayed to the agent), and
    /// extract actual usage from the `message_start`/`message_delta` events.
    pub(crate) async fn relay_messages(
        &self,
        provider_bound_body: &str,
        anthropic_version: &str,
        anthropic_beta: Option<&str>,
    ) -> Result<MessagesRelay, ProviderError> {
        relay_messages_request(
            &self.client,
            &self.messages_endpoint,
            &self.api_key,
            provider_bound_body,
            anthropic_version,
            anthropic_beta,
        )
        .await
    }
}

async fn relay_messages_request(
    client: &Client,
    messages_endpoint: &str,
    api_key: &str,
    provider_bound_body: &str,
    anthropic_version: &str,
    anthropic_beta: Option<&str>,
) -> Result<MessagesRelay, ProviderError> {
    let mut request = client
        .post(messages_endpoint)
        .bearer_auth(api_key)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream")
        .header("anthropic-version", anthropic_version);
    if let Some(beta) = anthropic_beta {
        request = request.header("anthropic-beta", beta);
    }
    let response = request
        .body(provider_bound_body.to_owned())
        .send()
        .await
        .map_err(map_reqwest_error)?;
    let status = response.status();
    let body = response.text().await.map_err(map_reqwest_error)?;
    let sse_body = success_body(status, body)?;
    let (usage, reported_cost_usd) = parse_messages_stream(&sse_body)?;
    Ok(MessagesRelay {
        sse_body,
        usage,
        reported_cost_usd,
    })
}

fn required_nonempty_env(name: &str) -> Result<String, ProviderError> {
    let value =
        env::var(name).map_err(|_| ProviderError::Transport(format!("{name} is not set")))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::Transport(format!("{name} is empty")));
    }
    Ok(trimmed.to_owned())
}

#[derive(Debug, Clone)]
pub struct OpenAiCompatibleClient {
    client: Client,
    endpoint: String,
    responses_endpoint: String,
    messages_endpoint: String,
    api_key: String,
}

impl OpenAiCompatibleClient {
    pub fn openrouter_from_env(timeout: Duration) -> Result<Self, ProviderError> {
        let api_key = required_nonempty_env("OPENROUTER_API_KEY")?;
        Self::new("https://openrouter.ai/api", api_key, timeout)
    }

    pub fn from_env(timeout: Duration) -> Result<Self, ProviderError> {
        let base_url = required_nonempty_env(BASE_URL_ENV)?;
        let api_key = required_nonempty_env(API_KEY_ENV)?;
        Self::new(base_url, api_key, timeout)
    }

    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, ProviderError> {
        let client = Client::builder()
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(map_reqwest_error)?;
        let base_url = base_url.into();
        let base = base_url.trim_end_matches('/');
        Ok(Self {
            client,
            endpoint: format!("{base}/v1/chat/completions"),
            responses_endpoint: format!("{base}/v1/responses"),
            messages_endpoint: format!(
                "{base}{}?{}",
                crate::wire_profile::CLAUDE_MESSAGES_PATH,
                crate::wire_profile::CLAUDE_MESSAGES_QUERY
            ),
            api_key: api_key.into(),
        })
    }

    /// Pass-through for providers (such as OpenRouter's Anthropic-compatible
    /// skin) that expose `/v1/messages?beta=true` under the same bearer key.
    pub(crate) async fn relay_messages(
        &self,
        provider_bound_body: &str,
        anthropic_version: &str,
        anthropic_beta: Option<&str>,
    ) -> Result<MessagesRelay, ProviderError> {
        relay_messages_request(
            &self.client,
            &self.messages_endpoint,
            &self.api_key,
            provider_bound_body,
            anthropic_version,
            anthropic_beta,
        )
        .await
    }

    /// SALSA-2-20 pass-through: POST the exact provider-bound bytes to the
    /// provider's `/v1/responses` endpoint, buffer the streamed SSE response
    /// fully (so transport-class retries always happen before the first byte
    /// is relayed to the agent), and extract actual usage from the terminal
    /// `response.completed` event.
    pub(crate) async fn relay_responses(
        &self,
        provider_bound_body: &str,
    ) -> Result<ResponsesRelay, ProviderError> {
        let response = self
            .client
            .post(&self.responses_endpoint)
            .bearer_auth(&self.api_key)
            .header("content-type", "application/json")
            .header("accept", "text/event-stream")
            .body(provider_bound_body.to_owned())
            .send()
            .await
            .map_err(map_reqwest_error)?;
        let status = response.status();
        let body = response.text().await.map_err(map_reqwest_error)?;
        let sse_body = success_body(status, body)?;
        let (usage, reported_cost_usd) = parse_responses_stream(&sse_body)?;
        Ok(ResponsesRelay {
            sse_body,
            usage,
            reported_cost_usd,
        })
    }

    pub(crate) async fn complete(
        &self,
        model: &str,
        prompt: &PromptAssembly,
        max_tokens: u64,
        reasoning_effort: &str,
    ) -> Result<ProviderResponse, ProviderError> {
        let request = build_request_body(model, prompt, max_tokens, reasoning_effort);
        let response = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .header("content-type", "application/json")
            .body(request)
            .send()
            .await
            .map_err(map_reqwest_error)?;
        let status = response.status();
        let body = response.text().await.map_err(map_reqwest_error)?;
        classify_status(status, body)
    }
}

pub(crate) fn build_request_body(
    model: &str,
    prompt: &PromptAssembly,
    max_tokens: u64,
    reasoning_effort: &str,
) -> String {
    format!(
        "{{\"model\":{},\"messages\":{},\"max_completion_tokens\":{max_tokens},\"reasoning_effort\":{},\"stream\":true,\"stream_options\":{{\"include_usage\":true}}}}",
        encode_json_string(model),
        prompt.messages_json(),
        encode_json_string(reasoning_effort),
    )
}

/// Shared HTTP status classification: returns the body on success, the
/// typed provider error otherwise.
fn success_body(status: StatusCode, body: String) -> Result<String, ProviderError> {
    if status.is_client_error() {
        return Err(ProviderError::Client {
            status: status.as_u16(),
            body,
        });
    }
    if status.is_server_error() {
        return Err(ProviderError::Server {
            status: status.as_u16(),
            body,
        });
    }
    if !status.is_success() {
        // Non-2xx/4xx/5xx (e.g. 301/302 with redirects disabled) is a
        // deterministic protocol/config error, not a retryable transport blip.
        return Err(ProviderError::InvalidResponse(format!(
            "unexpected HTTP status {}",
            status.as_u16()
        )));
    }
    Ok(body)
}

fn classify_status(status: StatusCode, body: String) -> Result<ProviderResponse, ProviderError> {
    let body = success_body(status, body)?;
    if body.lines().any(|line| line.starts_with("data:")) {
        parse_stream_response(&body)
    } else {
        parse_response(&body)
    }
}

fn parse_stream_response(body: &str) -> Result<ProviderResponse, ProviderError> {
    let mut content = String::new();
    let mut finish_reason = None;
    let mut usage = None;
    let mut reported_cost_usd = None;
    for payload in body
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .filter(|payload| !payload.is_empty() && *payload != "[DONE]")
    {
        let event = json::parse(payload).map_err(ProviderError::InvalidResponse)?;
        reject_stream_error(&event)?;
        if let Some(choice) = event
            .get("choices")
            .and_then(json::Value::as_array)
            .and_then(|choices| choices.first())
        {
            if let Some(fragment) = choice
                .get("delta")
                .and_then(|delta| delta.get("content"))
                .and_then(json::Value::as_str)
            {
                content.push_str(fragment);
            }
            if let Some(reason) = choice.get("finish_reason").and_then(json::Value::as_str) {
                finish_reason = Some(reason.to_owned());
            }
        }
        if let Some(event_usage) = event.get("usage")
            && event_usage.get("prompt_tokens").is_some()
        {
            usage = Some(parse_usage(event_usage)?);
            if let Some(reported) = reported_cost(event_usage)? {
                reported_cost_usd = Some(reported);
            }
        }
    }
    let usage = usage
        .ok_or_else(|| ProviderError::InvalidResponse("stream usage is required".to_owned()))?;
    Ok(ProviderResponse {
        content,
        finish_reason,
        usage,
        reported_cost_usd,
    })
}

fn reported_cost(usage: &json::Value) -> Result<Option<f64>, ProviderError> {
    match usage.get("cost") {
        None | Some(json::Value::Null) => Ok(None),
        Some(json::Value::Number(cost)) if cost.is_finite() && *cost >= 0.0 => Ok(Some(*cost)),
        Some(_) => Err(ProviderError::InvalidResponse(
            "usage cost must be finite and non-negative".to_owned(),
        )),
    }
}

/// Extract actual usage and optional reported cost from a responses-API SSE
/// stream in a single pass: the terminal `response.completed` event carries
/// `response.usage` with `input_tokens`, `output_tokens`, optional
/// `input_tokens_details.cached_tokens`, and optional `cost`. Non-usage events
/// are relayed verbatim without interpretation, so payloads that are not
/// single-line JSON are skipped rather than rejected; a stream without a
/// usage-bearing `response.completed` event fails closed.
fn parse_responses_stream(body: &str) -> Result<(ProviderUsage, Option<f64>), ProviderError> {
    let mut completed_usage = None;
    let mut reported_cost_usd = None;
    for payload in body
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .filter(|payload| !payload.is_empty() && *payload != "[DONE]")
    {
        let Ok(event) = json::parse(payload) else {
            continue;
        };
        reject_stream_error(&event)?;
        if event.get("type").and_then(json::Value::as_str) != Some("response.completed") {
            continue;
        }
        let usage = event
            .get("response")
            .and_then(|response| response.get("usage"))
            .ok_or_else(|| {
                ProviderError::InvalidResponse("response.completed must carry usage".to_owned())
            })?;
        let input_tokens = required_u64(usage, "input_tokens")?;
        let output_tokens = required_u64(usage, "output_tokens")?;
        let cached_input_tokens = usage
            .get("input_tokens_details")
            .and_then(|details| details.get("cached_tokens"))
            .map(|value| {
                value.as_u64().ok_or_else(|| {
                    ProviderError::InvalidResponse("cached_tokens must be a u64".to_owned())
                })
            })
            .transpose()?;
        if cached_input_tokens.is_some_and(|cached| cached > input_tokens) {
            return Err(ProviderError::InvalidResponse(
                "cached_tokens exceeds input_tokens".to_owned(),
            ));
        }
        completed_usage = Some(ProviderUsage {
            input_tokens,
            cached_input_tokens,
            output_tokens,
        });
        if let Some(reported) = reported_cost(usage)? {
            reported_cost_usd = Some(reported);
        }
    }
    let usage = completed_usage.ok_or_else(|| {
        ProviderError::InvalidResponse("responses stream usage is required".to_owned())
    })?;
    Ok((usage, reported_cost_usd))
}

fn reject_stream_error(event: &json::Value) -> Result<(), ProviderError> {
    let has_error = |value: &json::Value| {
        value
            .get("error")
            .is_some_and(|error| !matches!(error, json::Value::Null))
    };
    let failed_type = matches!(
        event.get("type").and_then(json::Value::as_str),
        Some("error" | "response.failed")
    );
    let failed_choice = event
        .get("choices")
        .and_then(json::Value::as_array)
        .is_some_and(|choices| choices.iter().any(has_error));
    if failed_type || has_error(event) || failed_choice {
        return Err(ProviderError::InvalidResponse(
            "provider reported an error in the response stream".to_owned(),
        ));
    }
    Ok(())
}

/// Extract actual usage from an Anthropic Messages SSE stream (SALSA-3-31
/// Phase B): `message_start` carries `message.usage` with the authoritative
/// `input_tokens` plus optional `cache_creation_input_tokens` and
/// `cache_read_input_tokens`; the final `message_delta` carries the
/// authoritative cumulative `usage.output_tokens`. Mapped into the
/// gateway-wide [`ProviderUsage`] semantics (`cached_input_tokens ⊆
/// input_tokens`): total input is `input + cache_creation + cache_read`,
/// and the cached portion is `cache_read` (cache-creation tokens are billed
/// at the full input rate — a conservative mapping). Non-usage events are
/// relayed verbatim without interpretation, so payloads that are not
/// single-line JSON are skipped rather than rejected; a stream missing
/// either usage event fails closed.
fn parse_messages_stream(body: &str) -> Result<(ProviderUsage, Option<f64>), ProviderError> {
    let mut start_usage: Option<(u64, u64, Option<u64>)> = None;
    let mut final_output_tokens: Option<u64> = None;
    let mut reported_cost_usd: Option<f64> = None;
    for payload in body
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .filter(|payload| !payload.is_empty())
    {
        let Ok(event) = json::parse(payload) else {
            continue;
        };
        reject_stream_error(&event)?;
        match event.get("type").and_then(json::Value::as_str) {
            Some("message_start") => {
                let usage = event
                    .get("message")
                    .and_then(|message| message.get("usage"))
                    .ok_or_else(|| {
                        ProviderError::InvalidResponse("message_start must carry usage".to_owned())
                    })?;
                let input_tokens = required_u64(usage, "input_tokens")?;
                let cache_creation = optional_u64(usage, "cache_creation_input_tokens")?;
                let cache_read = optional_u64(usage, "cache_read_input_tokens")?;
                start_usage = Some((input_tokens, cache_creation.unwrap_or(0), cache_read));
                if let Some(reported) = reported_cost(usage)? {
                    reported_cost_usd = Some(reported);
                }
            }
            Some("message_delta") => {
                if let Some(usage) = event.get("usage") {
                    final_output_tokens = Some(required_u64(usage, "output_tokens")?);
                    if let Some((input, cache_creation, cache_read)) = &mut start_usage {
                        if let Some(delta_input) = optional_u64(usage, "input_tokens")? {
                            *input = delta_input;
                        }
                        if let Some(delta_creation) =
                            optional_u64(usage, "cache_creation_input_tokens")?
                        {
                            *cache_creation = delta_creation;
                        }
                        if let Some(delta_read) = optional_u64(usage, "cache_read_input_tokens")? {
                            *cache_read = Some(delta_read);
                        }
                    }
                    if let Some(reported) = reported_cost(usage)? {
                        reported_cost_usd = Some(reported);
                    }
                }
            }
            _ => {}
        }
    }
    let (input_tokens, cache_creation, cache_read) = start_usage.ok_or_else(|| {
        ProviderError::InvalidResponse("message_start usage is required".to_owned())
    })?;
    let output_tokens = final_output_tokens.ok_or_else(|| {
        ProviderError::InvalidResponse("message_delta usage is required".to_owned())
    })?;
    Ok((
        ProviderUsage {
            input_tokens: input_tokens
                .saturating_add(cache_creation)
                .saturating_add(cache_read.unwrap_or(0)),
            cached_input_tokens: cache_read,
            output_tokens,
        },
        reported_cost_usd,
    ))
}

fn optional_u64(value: &json::Value, key: &str) -> Result<Option<u64>, ProviderError> {
    match value.get(key) {
        None | Some(json::Value::Null) => Ok(None),
        Some(field) => field
            .as_u64()
            .map(Some)
            .ok_or_else(|| ProviderError::InvalidResponse(format!("{key} must be a u64"))),
    }
}

fn parse_response(body: &str) -> Result<ProviderResponse, ProviderError> {
    let root = json::parse(body).map_err(ProviderError::InvalidResponse)?;
    let choices = root
        .get("choices")
        .and_then(json::Value::as_array)
        .ok_or_else(|| ProviderError::InvalidResponse("choices array is required".to_owned()))?;
    let choice = choices
        .first()
        .ok_or_else(|| ProviderError::InvalidResponse("first choice is required".to_owned()))?;
    let content = choice
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(json::Value::as_str)
        .ok_or_else(|| {
            ProviderError::InvalidResponse("first choice message content is required".to_owned())
        })?
        .to_owned();
    let finish_reason = choice
        .get("finish_reason")
        .map(|value| {
            value.as_str().ok_or_else(|| {
                ProviderError::InvalidResponse(
                    "finish_reason must be a string or absent".to_owned(),
                )
            })
        })
        .transpose()?
        .map(str::to_owned);
    let usage = root
        .get("usage")
        .ok_or_else(|| ProviderError::InvalidResponse("usage is required".to_owned()))?;
    Ok(ProviderResponse {
        content,
        finish_reason,
        usage: parse_usage(usage)?,
        reported_cost_usd: reported_cost(usage)?,
    })
}

fn parse_usage(usage: &json::Value) -> Result<ProviderUsage, ProviderError> {
    let input_tokens = required_u64(usage, "prompt_tokens")?;
    let output_tokens = required_u64(usage, "completion_tokens")?;
    let cached_input_tokens = usage
        .get("prompt_tokens_details")
        .and_then(|details| details.get("cached_tokens"))
        .map(|value| {
            value.as_u64().ok_or_else(|| {
                ProviderError::InvalidResponse("cached_tokens must be a u64".to_owned())
            })
        })
        .transpose()?;
    if cached_input_tokens.is_some_and(|cached| cached > input_tokens) {
        return Err(ProviderError::InvalidResponse(
            "cached_tokens exceeds prompt_tokens".to_owned(),
        ));
    }
    Ok(ProviderUsage {
        input_tokens,
        cached_input_tokens,
        output_tokens,
    })
}

fn required_u64(value: &json::Value, key: &str) -> Result<u64, ProviderError> {
    value
        .get(key)
        .and_then(json::Value::as_u64)
        .ok_or_else(|| ProviderError::InvalidResponse(format!("{key} must be a u64")))
}

fn map_reqwest_error(error: reqwest::Error) -> ProviderError {
    if error.is_timeout() {
        ProviderError::Timeout
    } else {
        // `reqwest::Error`'s Display hides the underlying cause ("error
        // sending request for url (...)"), so walk the source chain to keep
        // the actual transport fault (connection reset, dns, tls) in the
        // recorded evidence.
        let mut detail = error.to_string();
        let mut source = std::error::Error::source(&error);
        while let Some(cause) = source {
            detail.push_str(": ");
            detail.push_str(&cause.to_string());
            source = cause.source();
        }
        ProviderError::Transport(detail)
    }
}

pub(crate) fn encode_json_string(value: &str) -> String {
    let mut result = String::with_capacity(value.len() + 2);
    result.push('"');
    for character in value.chars() {
        match character {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            character if character.is_control() => {
                result.push_str(&format!("\\u{:04x}", u32::from(character)));
            }
            character => result.push(character),
        }
    }
    result.push('"');
    result
}

#[cfg(test)]
mod tests {
    use crate::prompt::{ContextSegment, DynamicSegment, SchemaSegment, StaticSegment};

    use super::*;

    #[test]
    fn request_body_carries_the_route_reasoning_effort() {
        let prompt = PromptAssembly::new(
            StaticSegment::new("skill"),
            SchemaSegment::new("schema"),
            ContextSegment::new("context"),
            DynamicSegment::new("request"),
        );
        for effort in ["low", "medium", "high"] {
            let body = build_request_body("test-model", &prompt, 42, effort);
            assert!(
                body.contains(&format!("\"reasoning_effort\":\"{effort}\"")),
                "body must carry the route's effort: {body}"
            );
            assert!(body.contains("\"max_completion_tokens\":42"));
            assert!(body.contains("\"model\":\"test-model\""));
        }
    }

    #[test]
    fn provider_stream_errors_are_not_accepted_as_success() {
        let error = r#"data: {"error":{"message":"private upstream details"}}"#;
        let choice_error = r#"data: {"choices":[{"error":{"code":502}}]}"#;
        let chat_usage =
            r#"data: {"choices":[],"usage":{"prompt_tokens":2,"completion_tokens":1}}"#;
        for failure in [error, choice_error] {
            let body = format!("{chat_usage}\n{failure}\n");
            let result = parse_stream_response(&body).expect_err("stream error");
            assert!(result.to_string().contains("provider reported an error"));
            assert!(!result.to_string().contains("private upstream details"));
        }

        let responses_usage = r#"data: {"type":"response.completed","response":{"usage":{"input_tokens":2,"output_tokens":1}}}"#;
        let responses = format!("{responses_usage}\n{error}\n");
        assert!(parse_responses_stream(&responses).is_err());

        let messages = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":2}}}\n",
            "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":1}}\n",
            "data: {\"type\":\"error\"}\n",
        );
        assert!(parse_messages_stream(messages).is_err());
    }

    #[test]
    fn reported_cost_requires_a_nonnegative_number_when_present() {
        let valid = json::parse(r#"{"cost":0.00042}"#).expect("json");
        let zero = json::parse(r#"{"cost":0}"#).expect("json");
        let absent = json::parse(r#"{}"#).expect("json");
        let negative = json::parse(r#"{"cost":-1}"#).expect("json");
        let invalid = json::parse(r#"{"cost":"unknown"}"#).expect("json");
        assert_eq!(reported_cost(&valid).expect("valid cost"), Some(0.00042));
        assert_eq!(reported_cost(&zero).expect("zero cost"), Some(0.0));
        assert_eq!(reported_cost(&absent).expect("absent cost"), None);
        assert!(reported_cost(&negative).is_err());
        assert!(reported_cost(&invalid).is_err());
    }

    #[test]
    fn status_mapping_is_table_driven() {
        let cases = [
            (400, "client"),
            (429, "client"),
            (500, "server"),
            (503, "server"),
            (301, "invalid_response"),
        ];
        for (status, expected) in cases {
            let error = classify_status(
                StatusCode::from_u16(status).expect("valid test status"),
                "body".to_owned(),
            )
            .expect_err("test status must fail");
            let actual = match error {
                ProviderError::Client { .. } => "client",
                ProviderError::Server { .. } => "server",
                ProviderError::InvalidResponse(_) => "invalid_response",
                _ => "other",
            };
            assert_eq!(actual, expected, "HTTP {status}");
        }
    }

    #[test]
    fn parses_streamed_content_finish_reason_and_usage() {
        let response = parse_stream_response(
            "data: {\"choices\":[{\"delta\":{\"content\":\"hello \"},\"finish_reason\":null}],\"usage\":null}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"world\"},\"finish_reason\":\"stop\"}],\"usage\":null}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":3,\"prompt_tokens_details\":{\"cached_tokens\":7}}}\n\ndata: [DONE]\n",
        )
        .expect("valid stream");
        assert_eq!(response.content, "hello world");
        assert_eq!(response.finish_reason.as_deref(), Some("stop"));
        assert_eq!(response.usage.input_tokens, 10);
        assert_eq!(response.usage.cached_input_tokens, Some(7));
        assert_eq!(response.usage.output_tokens, 3);
    }

    #[test]
    fn responses_usage_comes_from_the_completed_event() {
        let stream = "event: response.created\n\
             data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\"}}\n\n\
             event: response.output_text.delta\n\
             data: {\"type\":\"response.output_text.delta\",\"delta\":\"hi\"}\n\n\
             event: response.completed\n\
             data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\",\"usage\":{\"input_tokens\":200,\"input_tokens_details\":{\"cached_tokens\":50},\"output_tokens\":40,\"output_tokens_details\":{\"reasoning_tokens\":0},\"total_tokens\":240}}}\n\n";
        let (usage, cost) = parse_responses_stream(stream).expect("usage extracted");
        assert_eq!(usage.input_tokens, 200);
        assert_eq!(usage.cached_input_tokens, Some(50));
        assert_eq!(usage.output_tokens, 40);
        assert_eq!(cost, None);
    }

    #[test]
    fn trailing_usage_without_cost_preserves_earlier_reported_cost() {
        let chat = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},\"finish_reason\":\"stop\"}],",
            "\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"cost\":0.005}}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":2,\"cost\":null}}\n\n",
            "data: [DONE]\n\n"
        );
        let response = parse_stream_response(chat).expect("chat stream");
        assert_eq!(response.reported_cost_usd, Some(0.005));

        let responses = concat!(
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":2,\"cost\":0.004}}}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":10,\"output_tokens\":2}}}\n\n",
        );
        let (_, cost) = parse_responses_stream(responses).expect("responses stream");
        assert_eq!(cost, Some(0.004));

        let messages = concat!(
            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":10,\"cost\":0.003}}}\n\n",
            "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":2,\"cost\":null}}\n\n",
        );
        let (_, cost) = parse_messages_stream(messages).expect("messages stream");
        assert_eq!(cost, Some(0.003));
    }

    #[test]
    fn responses_streams_without_completed_usage_fail_closed() {
        let no_completed =
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\"}}\n\n";
        assert!(matches!(
            parse_responses_stream(no_completed),
            Err(ProviderError::InvalidResponse(_))
        ));
        let completed_without_usage =
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\"}}\n\n";
        assert!(matches!(
            parse_responses_stream(completed_without_usage),
            Err(ProviderError::InvalidResponse(_))
        ));
        let cached_exceeds_input = "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":1,\"input_tokens_details\":{\"cached_tokens\":2},\"output_tokens\":0}}}\n\n";
        assert!(matches!(
            parse_responses_stream(cached_exceeds_input),
            Err(ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn messages_usage_comes_from_message_start_and_the_final_message_delta() {
        // The hand-authored conformant reply shape (claude-capture).
        let stream = "event: message_start\n\
             data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"role\":\"assistant\",\"usage\":{\"input_tokens\":64,\"cache_creation_input_tokens\":0,\"cache_read_input_tokens\":0,\"output_tokens\":1}}}\n\n\
             event: ping\n\
             data: {\"type\":\"ping\"}\n\n\
             event: content_block_delta\n\
             data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"CAPTURE OK\"}}\n\n\
             event: message_delta\n\
             data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":5}}\n\n\
             event: message_stop\n\
             data: {\"type\":\"message_stop\"}\n\n";
        let (usage, cost) = parse_messages_stream(stream).expect("usage extracted");
        assert_eq!(usage.input_tokens, 64);
        assert_eq!(usage.cached_input_tokens, Some(0));
        assert_eq!(usage.output_tokens, 5);
        assert_eq!(cost, None);

        // Cache fields fold into the gateway-wide total/cached semantics.
        let cached = "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":100,\"cache_creation_input_tokens\":10,\"cache_read_input_tokens\":30,\"output_tokens\":1}}}\n\n\
             data: {\"type\":\"message_delta\",\"delta\":{},\"usage\":{\"output_tokens\":40}}\n\n";
        let (usage, _) = parse_messages_stream(cached).expect("usage extracted");
        assert_eq!(usage.input_tokens, 140);
        assert_eq!(usage.cached_input_tokens, Some(30));
        assert_eq!(usage.output_tokens, 40);

        // OpenRouter Anthropic skin emits zero/null counts in message_start
        // and final input, cache_read, output, and cost in message_delta.
        let openrouter = "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":0,\"output_tokens\":0,\"cache_creation_input_tokens\":null,\"cache_read_input_tokens\":null}}}\n\n\
             data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"input_tokens\":178,\"output_tokens\":71,\"cache_creation_input_tokens\":null,\"cache_read_input_tokens\":1024,\"cost\":0.00002291}}\n\n";
        let (usage, cost) = parse_messages_stream(openrouter).expect("openrouter usage");
        assert_eq!(usage.input_tokens, 1202);
        assert_eq!(usage.cached_input_tokens, Some(1024));
        assert_eq!(usage.output_tokens, 71);
        assert_eq!(cost, Some(0.00002291));
    }

    #[test]
    fn messages_streams_without_authoritative_usage_fail_closed() {
        let no_start = "data: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":5}}\n\n";
        assert!(matches!(
            parse_messages_stream(no_start),
            Err(ProviderError::InvalidResponse(_))
        ));
        let start_without_usage =
            "data: {\"type\":\"message_start\",\"message\":{\"id\":\"m\"}}\n\n";
        assert!(matches!(
            parse_messages_stream(start_without_usage),
            Err(ProviderError::InvalidResponse(_))
        ));
        let no_delta_usage = "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":64,\"output_tokens\":1}}}\n\n\
             data: {\"type\":\"message_stop\"}\n\n";
        assert!(matches!(
            parse_messages_stream(no_delta_usage),
            Err(ProviderError::InvalidResponse(_))
        ));
    }

    #[test]
    fn parses_cached_usage() {
        let response = parse_response(
            r#"{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":7}}}"#,
        )
        .expect("valid response");
        assert_eq!(response.usage.cached_input_tokens, Some(7));
    }
}
