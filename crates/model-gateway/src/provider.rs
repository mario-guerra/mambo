use std::{env, fmt, time::Duration};

use reqwest::{Client, StatusCode};

use crate::{json, prompt::PromptAssembly};

const BASE_URL_ENV: &str = "FAB_MODEL_GATEWAY_BASE_URL";
const API_KEY_ENV: &str = "FAB_MODEL_GATEWAY_API_KEY";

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

#[derive(Debug, Clone)]
pub struct OpenAiCompatibleClient {
    client: Client,
    endpoint: String,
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
        Ok(Self {
            client,
            endpoint: format!("{}/v1/chat/completions", base_url.trim_end_matches('/')),
            api_key: api_key.into(),
        })
    }

    pub(crate) async fn complete(
        &self,
        model: &str,
        prompt: &PromptAssembly,
        max_tokens: u64,
    ) -> Result<ProviderResponse, ProviderError> {
        let request = format!(
            "{{\"model\":{},\"messages\":{},\"max_tokens\":{max_tokens}}}",
            encode_json_string(model),
            prompt.messages_json(),
        );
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

fn classify_status(status: StatusCode, body: String) -> Result<ProviderResponse, ProviderError> {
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
    parse_response(&body)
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
    Ok(ProviderResponse {
        content,
        finish_reason,
        usage: ProviderUsage {
            input_tokens,
            cached_input_tokens,
            output_tokens,
        },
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

fn encode_json_string(value: &str) -> String {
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
    use super::*;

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
    fn parses_cached_usage() {
        let response = parse_response(
            r#"{"choices":[{"message":{"content":"ok"}}],"usage":{"prompt_tokens":10,"completion_tokens":3,"prompt_tokens_details":{"cached_tokens":7}}}"#,
        )
        .expect("valid response");
        assert_eq!(response.usage.cached_input_tokens, Some(7));
    }
}
