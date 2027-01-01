//! OpenAI-compatible `/v1/chat/completions` gateway client.
//!
//! One `reqwest::Client` is built per `GatewayClient` (one per process):
//! redirects disabled, proxies disabled, and a total timeout equal to
//! `--request-timeout-seconds`. Each [`GatewayClient::post_chat`] call makes
//! exactly one HTTP attempt with no internal retry loop.

use std::time::Duration;

use reqwest::header::{self, HeaderName, HeaderValue};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{AgentConfig, Secret};
use crate::error::{AgentError, AgentErrorCode};

/// Path appended to `MAMBO_GATEWAY_BASE_URL`.
const CHAT_COMPLETIONS_PATH: &str = "/v1/chat/completions";

/// Wire header name for the stage request id (HTTP header names are
/// case-insensitive; the canonical spelling is `X-Mambo-Request-Id`).
pub const REQUEST_ID_HEADER: &str = "x-mambo-request-id";
/// Wire header name for the stage id (`X-Mambo-Stage-Id`).
pub const STAGE_ID_HEADER: &str = "x-mambo-stage-id";
/// Wire header name for the stage name (`X-Mambo-Stage-Name`).
pub const STAGE_NAME_HEADER: &str = "x-mambo-stage-name";

/// Async client for the local model-gateway facade.
pub struct GatewayClient {
    client: Client,
    endpoint: String,
    authorization: HeaderValue,
    request_id: HeaderValue,
    stage_id: HeaderValue,
    stage_name: HeaderValue,
    lease_token: Secret,
}

impl GatewayClient {
    /// Build the single process-wide HTTP client and prevalidated headers.
    pub fn new(config: &AgentConfig) -> Result<Self, AgentError> {
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(config.request_timeout_seconds))
            .build()
            .map_err(|error| {
                AgentError::redacted(
                    AgentErrorCode::Transport,
                    format!("failed to construct gateway HTTP client: {error}"),
                    &config.lease_token,
                )
            })?;

        let mut authorization =
            HeaderValue::from_str(&format!("Bearer {}", config.lease_token.expose())).map_err(
                |_| {
                    AgentError::redacted(
                        AgentErrorCode::Config,
                        "lease token is not a valid HTTP header value",
                        &config.lease_token,
                    )
                },
            )?;
        // Keep the credential out of any `HeaderValue` debug rendering.
        authorization.set_sensitive(true);

        let endpoint = format!(
            "{}{CHAT_COMPLETIONS_PATH}",
            config.gateway_base_url.trim_end_matches('/')
        );

        Ok(Self {
            client,
            endpoint,
            authorization,
            request_id: config.stage_headers.request_id.clone(),
            stage_id: config.stage_headers.stage_id.clone(),
            stage_name: config.stage_headers.stage_name.clone(),
            lease_token: config.lease_token.clone(),
        })
    }

    /// Issue exactly one `POST {base}/v1/chat/completions` request.
    pub async fn post_chat(&self, request: &ChatRequest) -> Result<ChatResponse, AgentError> {
        let wire = WireChatRequest {
            model: &request.model,
            messages: &request.messages,
            tools: request.tools.as_deref(),
            tool_choice: request.tool_choice.as_ref(),
            stream: false,
        };

        let response = self
            .client
            .post(&self.endpoint)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::AUTHORIZATION, self.authorization.clone())
            .header(
                HeaderName::from_static(REQUEST_ID_HEADER),
                self.request_id.clone(),
            )
            .header(
                HeaderName::from_static(STAGE_ID_HEADER),
                self.stage_id.clone(),
            )
            .header(
                HeaderName::from_static(STAGE_NAME_HEADER),
                self.stage_name.clone(),
            )
            .json(&wire)
            .send()
            .await
            .map_err(|error| {
                AgentError::redacted(
                    AgentErrorCode::Transport,
                    format!("gateway request failed: {error}"),
                    &self.lease_token,
                )
            })?;

        let status = response.status();
        let body = response.text().await.map_err(|error| {
            AgentError::redacted(
                AgentErrorCode::Transport,
                format!("failed to read gateway response: {error}"),
                &self.lease_token,
            )
        })?;

        if !status.is_success() {
            let code = if status == StatusCode::PAYMENT_REQUIRED || body_marks_budget_stop(&body) {
                AgentErrorCode::BudgetStop
            } else {
                AgentErrorCode::Protocol
            };
            return Err(AgentError::redacted(
                code,
                format!("gateway returned HTTP {status}: {body}"),
                &self.lease_token,
            ));
        }

        let parsed: ChatResponse = serde_json::from_str(&body).map_err(|error| {
            AgentError::redacted(
                AgentErrorCode::Protocol,
                format!("invalid gateway chat response: {error}"),
                &self.lease_token,
            )
        })?;
        if parsed.choices.is_empty() {
            return Err(AgentError::redacted(
                AgentErrorCode::Protocol,
                "gateway chat response contained no choices",
                &self.lease_token,
            ));
        }
        Ok(parsed)
    }
}

/// Typed outbound `/v1/chat/completions` request body.
///
/// `stream` is always serialized as `false` by [`GatewayClient::post_chat`]
/// and is therefore intentionally not caller-controlled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    /// Model identifier.
    pub model: String,
    /// Conversation messages in serialization order.
    pub messages: Vec<ChatMessage>,
    /// Optional OpenAI-style function tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ChatTool>>,
    /// Optional tool-selection directive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<Value>,
}

impl ChatRequest {
    /// Build a text-only request with no tools.
    #[must_use]
    pub fn new(model: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self {
            model: model.into(),
            messages,
            tools: None,
            tool_choice: None,
        }
    }
}

#[derive(Serialize)]
struct WireChatRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<&'a [ChatTool]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_choice: Option<&'a Value>,
    stream: bool,
}

/// One OpenAI chat-completions message.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatMessage {
    /// `system`, `user`, `assistant`, or `tool`.
    pub role: String,
    /// Text content (absent or null when a message carries tool calls).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Assistant tool calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// Links a `tool` message back to the assistant call that requested it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Optional participant name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// OpenAI-style function tool declaration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatTool {
    /// Tool kind (`function`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Function definition.
    pub function: FunctionDefinition,
}

/// Function schema advertised to the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionDefinition {
    /// Tool name.
    pub name: String,
    /// Optional human description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// JSON Schema for the arguments object.
    pub parameters: Value,
}

/// Assistant tool call on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolCall {
    /// Provider-assigned call identifier.
    pub id: String,
    /// Tool kind (`function`).
    #[serde(rename = "type")]
    pub kind: String,
    /// Function invocation payload.
    pub function: FunctionCall,
}

/// Function name and JSON-encoded arguments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FunctionCall {
    /// Tool name.
    pub name: String,
    /// JSON arguments as emitted by the model.
    pub arguments: String,
}

/// Typed inbound `/v1/chat/completions` response body.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatResponse {
    /// Provider response identifier.
    #[serde(default)]
    pub id: Option<String>,
    /// Routed model identifier.
    #[serde(default)]
    pub model: Option<String>,
    /// Non-streaming choices; a response with no choices is a protocol error.
    pub choices: Vec<ChatChoice>,
    /// Optional usage accounting.
    #[serde(default)]
    pub usage: Option<ChatUsage>,
}

/// One non-streaming choice in [`ChatResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatChoice {
    /// Choice index.
    #[serde(default)]
    pub index: Option<u32>,
    /// Assistant message.
    pub message: ChatMessage,
    /// Terminal finish reason.
    #[serde(default)]
    pub finish_reason: Option<String>,
}

/// Token usage reported by the gateway.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct ChatUsage {
    /// Prompt tokens.
    #[serde(default)]
    pub prompt_tokens: u64,
    /// Completion tokens.
    #[serde(default)]
    pub completion_tokens: u64,
    /// Total tokens.
    #[serde(default)]
    pub total_tokens: u64,
    /// Optional metered cost in USD.
    #[serde(default)]
    pub cost: Option<f64>,
}

// T3 amendment owner: the budget-stop heuristic below (HTTP 402, budget-marked
// JSON `error.code`/`code`, top-level `budget_stop: true`) is a placeholder
// pending T3's audit of the verified model-gateway facade response shape. T3
// amends this mapping and commits the matching fixture before T4.
fn body_marks_budget_stop(body: &str) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return false;
    };
    if value.get("budget_stop") == Some(&Value::Bool(true)) {
        return true;
    }
    let codes = [
        value.get("code").and_then(Value::as_str),
        value
            .get("error")
            .and_then(|error| error.get("code"))
            .and_then(Value::as_str),
    ];
    codes.into_iter().flatten().any(is_budget_code)
}

fn is_budget_code(code: &str) -> bool {
    matches!(code, "budget_stop" | "budget_exhausted" | "budget_exceeded")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinHandle;

    use super::*;
    use crate::config::StageHeaders;

    const TEST_TOKEN: &str = "test-token-placeholder";

    struct OneShotServer {
        base_url: String,
        handle: JoinHandle<String>,
    }

    async fn spawn_server(status: &str, headers: &str, body: &str) -> OneShotServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}",
            body.len()
        );
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let request = read_http_request(&mut socket).await;
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.flush().await;
            request
        });
        OneShotServer {
            base_url: format!("http://{addr}"),
            handle,
        }
    }

    async fn read_http_request(socket: &mut TcpStream) -> String {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            let read = socket.read(&mut chunk).await.expect("read");
            if read == 0 {
                break;
            }
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(header_end) = find_headers_end(&buffer) {
                let header_text = String::from_utf8_lossy(&buffer[..header_end]).to_string();
                let content_length = header_text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        if name.eq_ignore_ascii_case("content-length") {
                            value.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                let total = header_end + 4 + content_length;
                while buffer.len() < total {
                    let read = socket.read(&mut chunk).await.expect("read body");
                    if read == 0 {
                        break;
                    }
                    buffer.extend_from_slice(&chunk[..read]);
                }
                break;
            }
        }
        String::from_utf8_lossy(&buffer).into_owned()
    }

    fn find_headers_end(buffer: &[u8]) -> Option<usize> {
        buffer.windows(4).position(|window| window == b"\r\n\r\n")
    }

    fn header_value(request: &str, name: &str) -> Option<String> {
        let head = request.split("\r\n\r\n").next()?;
        head.lines().skip(1).find_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.eq_ignore_ascii_case(name) {
                Some(value.trim().to_owned())
            } else {
                None
            }
        })
    }

    fn request_body(request: &str) -> Value {
        let body = request
            .split_once("\r\n\r\n")
            .map(|(_, body)| body)
            .expect("request body separator");
        serde_json::from_str(body).expect("JSON request body")
    }

    fn test_config(base_url: &str, request_timeout_seconds: u64) -> AgentConfig {
        AgentConfig {
            gateway_base_url: base_url.trim_end_matches('/').to_owned(),
            model: "test-model".to_owned(),
            lease_token: Secret::new(TEST_TOKEN).expect("valid secret"),
            stage_headers: StageHeaders {
                request_id: HeaderValue::from_static("req-1"),
                stage_id: HeaderValue::from_static("stage-1"),
                stage_name: HeaderValue::from_static("code"),
            },
            max_turns: 120,
            max_context_tokens: 100_000,
            max_tool_output_bytes: 16_384,
            compaction_threshold_pct: 75,
            command_timeout_seconds: 300,
            request_timeout_seconds,
            workspace: PathBuf::from("/workspace"),
            instructions: "do the work".to_owned(),
        }
    }

    fn simple_request() -> ChatRequest {
        ChatRequest::new(
            "test-model",
            vec![ChatMessage {
                role: "user".to_owned(),
                content: Some("hello".to_owned()),
                tool_calls: None,
                tool_call_id: None,
                name: None,
            }],
        )
    }

    #[tokio::test]
    async fn post_chat_sends_contract_request_and_parses_response() {
        let response_body = r#"{"id":"chatcmpl-1","model":"test-model","choices":[{"index":0,"message":{"role":"assistant","content":"hello back"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}"#;
        let server = spawn_server("200 OK", "", response_body).await;
        let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");

        let response = client
            .post_chat(&simple_request())
            .await
            .expect("successful chat response");
        let raw_request = server.handle.await.expect("server task");

        assert!(
            raw_request.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"),
            "unexpected request line: {raw_request:?}"
        );
        assert_eq!(
            header_value(&raw_request, "authorization").as_deref(),
            Some("Bearer test-token-placeholder")
        );
        assert_eq!(
            header_value(&raw_request, "content-type").as_deref(),
            Some("application/json")
        );
        assert_eq!(
            header_value(&raw_request, "x-mambo-request-id").as_deref(),
            Some("req-1")
        );
        assert_eq!(
            header_value(&raw_request, "x-mambo-stage-id").as_deref(),
            Some("stage-1")
        );
        assert_eq!(
            header_value(&raw_request, "x-mambo-stage-name").as_deref(),
            Some("code")
        );

        let body = request_body(&raw_request);
        assert_eq!(body["stream"], Value::Bool(false));
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["messages"][0]["role"], "user");
        assert_eq!(body["messages"][0]["content"], "hello");
        assert!(!body.as_object().expect("object").contains_key("tools"));

        assert_eq!(response.choices.len(), 1);
        assert_eq!(
            response.choices[0].message.content.as_deref(),
            Some("hello back")
        );
        assert_eq!(
            response.usage.as_ref().map(|usage| usage.total_tokens),
            Some(5)
        );
    }

    #[tokio::test]
    async fn post_chat_serializes_tools_and_tool_choice() {
        let response_body = r#"{"choices":[{"message":{"role":"assistant","content":null}}]}"#;
        let server = spawn_server("200 OK", "", response_body).await;
        let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");

        let mut request = simple_request();
        request.tools = Some(vec![ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "read_file".to_owned(),
                description: Some("read a file".to_owned()),
                parameters: serde_json::json!({"type": "object"}),
            },
        }]);
        request.tool_choice = Some(Value::String("auto".to_owned()));

        client.post_chat(&request).await.expect("success");
        let raw_request = server.handle.await.expect("server task");
        let body = request_body(&raw_request);
        assert_eq!(body["stream"], Value::Bool(false));
        assert_eq!(body["tools"][0]["type"], "function");
        assert_eq!(body["tools"][0]["function"]["name"], "read_file");
        assert_eq!(body["tool_choice"], "auto");
    }

    #[tokio::test]
    async fn non_2xx_budget_signals_map_to_budget_stop() {
        let cases = [
            ("402 Payment Required", "{}"),
            (
                "429 Too Many Requests",
                r#"{"error":{"code":"budget_stop"}}"#,
            ),
            (
                "429 Too Many Requests",
                r#"{"error":{"code":"budget_exhausted"}}"#,
            ),
            (
                "429 Too Many Requests",
                r#"{"error":{"code":"budget_exceeded"}}"#,
            ),
            ("429 Too Many Requests", r#"{"code":"budget_stop"}"#),
            ("429 Too Many Requests", r#"{"code":"budget_exhausted"}"#),
            ("429 Too Many Requests", r#"{"code":"budget_exceeded"}"#),
            ("429 Too Many Requests", r#"{"budget_stop":true}"#),
        ];
        for (status, body) in cases {
            let server = spawn_server(status, "", body).await;
            let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");
            let error = client
                .post_chat(&simple_request())
                .await
                .expect_err("non-2xx must fail");
            let _ = server.handle.await.expect("server task");
            assert_eq!(
                error.code(),
                AgentErrorCode::BudgetStop,
                "case {status} {body}"
            );
        }
    }

    #[tokio::test]
    async fn other_non_2xx_responses_map_to_protocol() {
        let cases = [
            (
                "500 Internal Server Error",
                r#"{"error":{"code":"internal"}}"#,
            ),
            ("429 Too Many Requests", r#"{"code":"rate_limited"}"#),
            ("429 Too Many Requests", r#"{"budget_stop":false}"#),
            ("404 Not Found", "not json at all"),
        ];
        for (status, body) in cases {
            let server = spawn_server(status, "", body).await;
            let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");
            let error = client
                .post_chat(&simple_request())
                .await
                .expect_err("non-2xx must fail");
            let _ = server.handle.await.expect("server task");
            assert_eq!(
                error.code(),
                AgentErrorCode::Protocol,
                "case {status} {body}"
            );
        }
    }

    #[tokio::test]
    async fn malformed_json_maps_to_protocol() {
        let server = spawn_server("200 OK", "", "{not valid json").await;
        let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("malformed JSON must fail");
        let _ = server.handle.await.expect("server task");
        assert_eq!(error.code(), AgentErrorCode::Protocol);
    }

    #[tokio::test]
    async fn missing_choices_maps_to_protocol() {
        let server = spawn_server("200 OK", "", r#"{"id":"chatcmpl-1"}"#).await;
        let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("missing choices must fail");
        let _ = server.handle.await.expect("server task");
        assert_eq!(error.code(), AgentErrorCode::Protocol);
    }

    #[tokio::test]
    async fn empty_choices_maps_to_protocol() {
        let server = spawn_server("200 OK", "", r#"{"choices":[]}"#).await;
        let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("empty choices must fail");
        let _ = server.handle.await.expect("server task");
        assert_eq!(error.code(), AgentErrorCode::Protocol);
    }

    #[tokio::test]
    async fn timeout_maps_to_transport() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let _request = read_http_request(&mut socket).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        });

        let client =
            GatewayClient::new(&test_config(&format!("http://{addr}"), 1)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("timeout must fail");
        assert_eq!(error.code(), AgentErrorCode::Transport);
        handle.abort();
    }

    #[tokio::test]
    async fn connect_failure_maps_to_transport() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        drop(listener);

        let client =
            GatewayClient::new(&test_config(&format!("http://{addr}"), 5)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("connect failure must fail");
        assert_eq!(error.code(), AgentErrorCode::Transport);
    }

    #[tokio::test]
    async fn post_chat_makes_exactly_one_attempt() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let handle = tokio::spawn(async move {
            let mut attempts = 0usize;
            while let Ok(Ok((mut socket, _))) =
                tokio::time::timeout(Duration::from_millis(200), listener.accept()).await
            {
                attempts += 1;
                let _ = read_http_request(&mut socket).await;
                let body = "{}";
                let response = format!(
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
            attempts
        });

        let client =
            GatewayClient::new(&test_config(&format!("http://{addr}"), 5)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("server error must fail");
        assert_eq!(error.code(), AgentErrorCode::Protocol);
        let attempts = handle.await.expect("server task");
        assert_eq!(attempts, 1, "post_chat must not retry internally");
    }

    #[tokio::test]
    async fn redirects_are_not_followed() {
        let target = TcpListener::bind("127.0.0.1:0").await.expect("bind target");
        let target_addr = target.local_addr().expect("target addr");
        let target_handle = tokio::spawn(async move {
            let mut hits = 0usize;
            while let Ok(Ok((mut socket, _))) =
                tokio::time::timeout(Duration::from_millis(200), target.accept()).await
            {
                hits += 1;
                let _ = read_http_request(&mut socket).await;
                let body =
                    r#"{"choices":[{"message":{"role":"assistant","content":"redirected"}}]}"#;
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            }
            hits
        });

        let location = format!("Location: http://{target_addr}/v1/chat/completions\r\n");
        let server = spawn_server("302 Found", &location, "").await;
        let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("redirect must not be followed to a 200");
        let _ = server.handle.await.expect("server task");
        assert_eq!(error.code(), AgentErrorCode::Protocol);
        let hits = target_handle.await.expect("target task");
        assert_eq!(hits, 0, "redirect target must never be contacted");
    }

    #[tokio::test]
    async fn error_messages_redact_the_lease_token() {
        let body = format!(r#"{{"error":"echoed {TEST_TOKEN}"}}"#);
        let server = spawn_server("500 Internal Server Error", "", &body).await;
        let client = GatewayClient::new(&test_config(&server.base_url, 5)).expect("client");
        let error = client
            .post_chat(&simple_request())
            .await
            .expect_err("server error must fail");
        let _ = server.handle.await.expect("server task");
        assert_eq!(error.code(), AgentErrorCode::Protocol);
        assert!(!error.message().contains(TEST_TOKEN));
        assert!(error.message().contains("[REDACTED]"));
    }
}
