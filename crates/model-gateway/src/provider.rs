use std::{env, fmt, time::Duration};

use reqwest::{Client, StatusCode};

use crate::{json, prompt::PromptAssembly};

const BASE_URL_ENV: &str = "SALSA_MODEL_GATEWAY_BASE_URL";
const API_KEY_ENV: &str = "SALSA_MODEL_GATEWAY_API_KEY";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderUsage {
    pub input_tokens: u64,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderResponse {
    pub content: String,
    pub finish_reason: Option<String>,
    pub usage: ProviderUsage,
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResponsesRelay {
    pub sse_body: String,
    pub usage: ProviderUsage,
}

#[derive(Debug, Clone)]
pub struct OpenAiCompatibleClient {
    client: Client,
    endpoint: String,
    responses_endpoint: String,
    api_key: String,
}

impl OpenAiCompatibleClient {
    pub fn from_env(timeout: Duration) -> Result<Self, ProviderError> {
        let base_url = env::var(BASE_URL_ENV)
            .map_err(|_| ProviderError::Transport(format!("{BASE_URL_ENV} is not set")))?;
        let api_key = env::var(API_KEY_ENV)
            .map_err(|_| ProviderError::Transport(format!("{API_KEY_ENV} is not set")))?;
        Self::new(base_url, api_key, timeout)
    }

    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, ProviderError> {
        let client = Client::builder()
            .timeout(timeout)
            .build()
            .map_err(map_reqwest_error)?;
        let base_url = base_url.into();
        let base = base_url.trim_end_matches('/');
        Ok(Self {
            client,
            endpoint: format!("{base}/v1/chat/completions"),
            responses_endpoint: format!("{base}/v1/responses"),
            api_key: api_key.into(),
        })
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
        let usage = parse_responses_stream_usage(&sse_body)?;
        Ok(ResponsesRelay { sse_body, usage })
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
        return Err(ProviderError::Transport(format!(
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
    for payload in body
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .filter(|payload| !payload.is_empty() && *payload != "[DONE]")
    {
        let event = json::parse(payload).map_err(ProviderError::InvalidResponse)?;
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
        }
    }
    let usage = usage
        .ok_or_else(|| ProviderError::InvalidResponse("stream usage is required".to_owned()))?;
    Ok(ProviderResponse {
        content,
        finish_reason,
        usage,
    })
}

/// Extract actual usage from a responses-API SSE stream: the terminal
/// `response.completed` event carries `response.usage` with `input_tokens`,
/// `output_tokens`, and optional `input_tokens_details.cached_tokens`.
/// Non-usage events are relayed verbatim without interpretation, so payloads
/// that are not single-line JSON are skipped rather than rejected; a stream
/// without a usage-bearing `response.completed` event fails closed.
fn parse_responses_stream_usage(body: &str) -> Result<ProviderUsage, ProviderError> {
    for payload in body
        .lines()
        .filter_map(|line| line.strip_prefix("data:").map(str::trim))
        .filter(|payload| !payload.is_empty() && *payload != "[DONE]")
    {
        let Ok(event) = json::parse(payload) else {
            continue;
        };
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
        return Ok(ProviderUsage {
            input_tokens,
            cached_input_tokens,
            output_tokens,
        });
    }
    Err(ProviderError::InvalidResponse(
        "responses stream usage is required".to_owned(),
    ))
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
        ProviderError::Transport(error.to_string())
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
    fn status_mapping_is_table_driven() {
        let cases = [
            (400, "client"),
            (429, "client"),
            (500, "server"),
            (503, "server"),
            (301, "transport"),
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
                ProviderError::Transport(_) => "transport",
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
        let usage = parse_responses_stream_usage(stream).expect("usage extracted");
        assert_eq!(usage.input_tokens, 200);
        assert_eq!(usage.cached_input_tokens, Some(50));
        assert_eq!(usage.output_tokens, 40);
    }

    #[test]
    fn responses_streams_without_completed_usage_fail_closed() {
        let no_completed =
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\"}}\n\n";
        assert!(matches!(
            parse_responses_stream_usage(no_completed),
            Err(ProviderError::InvalidResponse(_))
        ));
        let completed_without_usage =
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_1\"}}\n\n";
        assert!(matches!(
            parse_responses_stream_usage(completed_without_usage),
            Err(ProviderError::InvalidResponse(_))
        ));
        let cached_exceeds_input = "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":1,\"input_tokens_details\":{\"cached_tokens\":2},\"output_tokens\":0}}}\n\n";
        assert!(matches!(
            parse_responses_stream_usage(cached_exceeds_input),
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
