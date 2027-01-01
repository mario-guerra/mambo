//! Turn-driving protocol loop over the gateway, tools, doom-loop guard, and
//! typed JSONL event stream.
//!
//! One [`ProtocolLoop::run`] call owns one agent session: it emits
//! `session_start`, drives model turns against the gateway until the model
//! completes cleanly or a bounded terminal condition fires, and emits exactly
//! one terminal event (`session_end` or `error`) before returning a
//! [`Terminal`]. An event-sink I/O failure aborts immediately with an
//! [`AgentError`], so no write is attempted after a failed stdout write.

use serde_json::Value;

use crate::compaction::{CompactionController, CompactionTrigger};
use crate::config::AgentConfig;
use crate::doom_loop::{ABORT_THRESHOLD, DoomDecision, DoomLoopGuard};
use crate::error::{AgentError, AgentErrorCode};
use crate::events::{Event, EventSink};
use crate::gateway::{FunctionCall, GatewayClient, ToolCall};
use crate::ledger::{ToolLedger, ToolLedgerEntry};
use crate::prompt::{Message, PromptPrefix};
use crate::redaction::Redactor;
use crate::tools::ToolDispatcher;

/// Maximum bytes retained in a bounded event preview field.
pub const EVENT_PREVIEW_BYTES: usize = 256;

/// Marker embedded in the single corrective warning appended to the
/// conversation when the doom-loop guard crosses its nudge threshold.
pub const DOOM_LOOP_WARNING_MARKER: &str = "[doom-loop-warning]";

/// How a protocol session ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Terminal {
    /// Clean model completion: exactly one `session_end` event with
    /// `reason: "completed"` was emitted.
    Completed {
        /// Final turn number.
        turn: u32,
        /// Most recent gateway usage accounting, when the gateway provided it.
        usage: Option<Value>,
    },
    /// Error termination: exactly one `error` event carrying the error's code
    /// and redacted message was emitted.
    Error(AgentError),
}

/// Turn-driving protocol loop for one headless agent session.
pub struct ProtocolLoop<T: ToolDispatcher, S: EventSink> {
    config: AgentConfig,
    gateway: GatewayClient,
    prefix: PromptPrefix,
    dispatcher: T,
    guard: DoomLoopGuard,
    sink: S,
    redactor: Redactor,
    last_usage: Option<Value>,
    ledger: ToolLedger,
    compactor: CompactionController,
}

impl<T: ToolDispatcher, S: EventSink> ProtocolLoop<T, S> {
    /// Build a loop from a resolved configuration, gateway client, canonical
    /// prompt prefix, tool dispatcher, and event sink.
    #[must_use]
    pub fn new(
        config: AgentConfig,
        gateway: GatewayClient,
        prefix: PromptPrefix,
        dispatcher: T,
        sink: S,
    ) -> Self {
        let redactor = Redactor::new(&config.lease_token);
        let compactor = CompactionController::new(CompactionTrigger::from_config(&config));
        Self {
            config,
            gateway,
            prefix,
            dispatcher,
            guard: DoomLoopGuard::new(),
            sink,
            redactor,
            last_usage: None,
            ledger: ToolLedger::new(),
            compactor,
        }
    }

    /// The live prompt prefix and its current cache epoch.
    #[must_use]
    pub fn prefix(&self) -> &PromptPrefix {
        &self.prefix
    }

    /// The per-session tool ledger recorded so far.
    #[must_use]
    pub fn ledger(&self) -> &ToolLedger {
        &self.ledger
    }

    /// Drive the turn cycle until clean completion or a terminal error.
    ///
    /// Every returned `Ok` carries the `Terminal` whose terminal JSONL event
    /// was emitted through the sink. An `Err` means the sink itself failed
    /// before the terminal event could be emitted.
    pub async fn run(&mut self) -> Result<Terminal, AgentError> {
        self.emit(Event::SessionStart {
            model: self.config.model.clone(),
            max_turns: self.config.max_turns,
            max_context_tokens: self.config.max_context_tokens,
        })?;

        let mut turn = 0u32;
        loop {
            turn = turn.saturating_add(1);
            let last_statement = last_assistant_statement(&self.prefix);
            if let Some(outcome) = self.compactor.maybe_compact(
                &mut self.prefix,
                &self.ledger,
                last_statement.as_deref(),
            ) {
                let event = outcome.event(turn);
                self.emit(event)?;
            }
            let request = self.prefix.to_request(self.config.model.clone());
            let response = match self.gateway.post_chat(&request).await {
                Ok(response) => response,
                Err(error) => return self.fail(error.code(), error.message().to_owned()),
            };
            if let Some(usage) = &response.usage {
                self.last_usage = Some(
                    serde_json::to_value(usage)
                        .expect("serializing chat usage to JSON cannot fail"),
                );
            }

            let Some(choice) = response.choices.into_iter().next() else {
                return self.fail(
                    AgentErrorCode::Protocol,
                    "gateway chat response contained no choices",
                );
            };
            let content = self
                .redactor
                .redact(choice.message.content.as_deref().unwrap_or(""));
            let tool_calls = choice.message.tool_calls.unwrap_or_default();
            let redacted_calls: Vec<ToolCall> = tool_calls
                .iter()
                .map(|call| self.redact_tool_call(call))
                .collect();
            let tool_call_ids: Vec<String> =
                redacted_calls.iter().map(|call| call.id.clone()).collect();

            self.prefix.append_message(Message::Assistant {
                content: content.clone(),
                tool_calls: if redacted_calls.is_empty() {
                    None
                } else {
                    Some(redacted_calls)
                },
            });
            self.emit(Event::Assistant {
                turn,
                text: content,
                tool_call_ids,
            })?;

            if tool_calls.is_empty() {
                let usage = self.last_usage.clone();
                self.emit(Event::SessionEnd {
                    turn,
                    reason: "completed".to_owned(),
                    usage: usage.clone(),
                })?;
                return Ok(Terminal::Completed { turn, usage });
            }

            if turn >= self.config.max_turns {
                return self.fail(
                    AgentErrorCode::TurnCap,
                    format!(
                        "turn cap of {} reached before the model completed the task",
                        self.config.max_turns
                    ),
                );
            }

            let mut warnings: Vec<String> = Vec::new();
            for call in &tool_calls {
                self.emit(Event::ToolCall {
                    turn,
                    call_id: self.redactor.redact(&call.id),
                    tool: self.redactor.redact(&call.function.name),
                    arguments_preview: bounded_preview(
                        &self.redactor.redact(&call.function.arguments),
                        EVENT_PREVIEW_BYTES,
                    ),
                })?;

                let key = self.guard.normalize_tool_call(call);
                match self.guard.record(&key) {
                    DoomDecision::Abort => {
                        return self.fail(
                            AgentErrorCode::DoomLoop,
                            format!(
                                "doom loop aborted: tool call '{key}' repeated {ABORT_THRESHOLD} times"
                            ),
                        );
                    }
                    DoomDecision::Warn => warnings.push(key),
                    DoomDecision::Continue => {}
                }

                let payload = self.dispatcher.dispatch(call);
                let result_content = self.redactor.redact(&payload.content);
                self.emit(Event::ToolResult {
                    call_id: self.redactor.redact(&payload.call_id),
                    ok: payload.ok,
                    bytes: payload.bytes,
                    truncated: payload.truncated,
                    preview: bounded_preview(&result_content, EVENT_PREVIEW_BYTES),
                })?;
                let redacted_call = self.redact_tool_call(call);
                let ledger_entry = ToolLedgerEntry::from_payload(
                    &redacted_call.function.name,
                    &redacted_call.function.arguments,
                    &payload,
                )
                .redacted(&self.redactor);
                self.ledger.append(ledger_entry);
                self.prefix.append_message(Message::Tool {
                    content: result_content,
                    tool_call_id: self.redactor.redact(&call.id),
                });
            }

            for key in warnings {
                let warning = self.redactor.redact(&format!(
                    "{DOOM_LOOP_WARNING_MARKER} the tool call '{key}' is repeating a failing pattern; stop repeating the same call and change approach"
                ));
                self.prefix
                    .append_message(Message::System { content: warning });
            }
        }
    }

    fn emit(&mut self, event: Event) -> Result<(), AgentError> {
        self.sink.emit(&event).map_err(|error| {
            AgentError::new(
                AgentErrorCode::Transport,
                format!("failed to write event to stdout: {error}"),
            )
        })
    }

    fn fail(
        &mut self,
        code: AgentErrorCode,
        message: impl Into<String>,
    ) -> Result<Terminal, AgentError> {
        let error = AgentError::redacted(code, message, &self.config.lease_token);
        self.emit(Event::Error {
            code: error.code(),
            message: error.message().to_owned(),
        })?;
        Ok(Terminal::Error(error))
    }

    fn redact_tool_call(&self, call: &ToolCall) -> ToolCall {
        ToolCall {
            id: self.redactor.redact(&call.id),
            kind: call.kind.clone(),
            function: FunctionCall {
                name: self.redactor.redact(&call.function.name),
                arguments: self.redactor.redact(&call.function.arguments),
            },
        }
    }
}

/// Most recent non-empty assistant statement in the current history.
fn last_assistant_statement(prefix: &PromptPrefix) -> Option<String> {
    prefix
        .history()
        .iter()
        .rev()
        .find_map(|message| match message {
            Message::Assistant { content, .. } if !content.is_empty() => Some(content.clone()),
            _ => None,
        })
}

/// Bound `text` to at most `max_bytes` bytes without splitting a UTF-8 code
/// point or appending a marker.
fn bounded_preview(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use reqwest::header::HeaderValue;

    use super::*;
    use crate::config::{Secret, StageHeaders};
    use crate::tools::UnavailableToolDispatcher;

    const TEST_TOKEN: &str = "test-placeholder";

    fn test_config(base_url: &str, max_turns: u32) -> AgentConfig {
        AgentConfig {
            gateway_base_url: base_url.to_owned(),
            model: "test-model".to_owned(),
            lease_token: Secret::new(TEST_TOKEN).expect("valid secret"),
            stage_headers: StageHeaders {
                request_id: HeaderValue::from_static("req-1"),
                stage_id: HeaderValue::from_static("stage-1"),
                stage_name: HeaderValue::from_static("code"),
            },
            max_turns,
            max_context_tokens: 100_000,
            max_tool_output_bytes: 16_384,
            compaction_threshold_pct: 75,
            command_timeout_seconds: 300,
            request_timeout_seconds: 5,
            workspace: PathBuf::from("/workspace"),
            instructions: "complete the task".to_owned(),
        }
    }

    #[derive(Default)]
    struct RecordingSink {
        events: Vec<Event>,
        fail_on_attempt: Option<usize>,
        attempts: usize,
    }

    impl EventSink for RecordingSink {
        fn emit(&mut self, event: &Event) -> io::Result<()> {
            self.attempts += 1;
            if Some(self.attempts) == self.fail_on_attempt {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "stdout closed"));
            }
            self.events.push(event.clone());
            Ok(())
        }
    }

    fn closed_port_base_url() -> String {
        // A just-dropped ephemeral port can be re-bound by another local
        // process before the client connects; probe with a real connect and
        // retry on fresh ports so tests always target a refused port.
        for _ in 0..32 {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
            let addr = listener.local_addr().expect("addr");
            drop(listener);
            if std::net::TcpStream::connect_timeout(&addr, std::time::Duration::from_millis(200))
                .is_err()
            {
                return format!("http://{addr}");
            }
        }
        panic!("could not observe a closed loopback port for the gateway fixture");
    }

    #[tokio::test]
    async fn sink_failure_mid_session_returns_error_and_attempts_no_further_write() {
        let base_url = closed_port_base_url();
        let config = test_config(&base_url, 10);
        let gateway = GatewayClient::new(&config).expect("gateway client");
        let prefix = PromptPrefix::new("system", Vec::new(), "instructions");
        let sink = RecordingSink {
            fail_on_attempt: Some(2),
            ..RecordingSink::default()
        };

        let mut protocol =
            ProtocolLoop::new(config, gateway, prefix, UnavailableToolDispatcher, sink);
        let error = protocol
            .run()
            .await
            .expect_err("sink failure must abort the loop");

        assert_eq!(error.code(), AgentErrorCode::Transport);
        assert!(error.message().contains("failed to write event to stdout"));
        // session_start succeeded; the terminal error write failed and no
        // further stdout write was attempted afterwards.
        assert_eq!(protocol.sink.attempts, 2);
        assert_eq!(protocol.sink.events.len(), 1);
        assert_eq!(protocol.sink.events[0].type_name(), "session_start");
    }

    #[tokio::test]
    async fn unreachable_gateway_emits_one_error_event_and_returns_error_terminal() {
        let base_url = closed_port_base_url();
        let config = test_config(&base_url, 10);
        let gateway = GatewayClient::new(&config).expect("gateway client");
        let prefix = PromptPrefix::new("system", Vec::new(), "instructions");
        let sink = RecordingSink::default();

        let mut protocol =
            ProtocolLoop::new(config, gateway, prefix, UnavailableToolDispatcher, sink);
        let terminal = protocol
            .run()
            .await
            .expect("terminal error, not sink failure");

        match terminal {
            Terminal::Error(error) => {
                assert_eq!(error.code(), AgentErrorCode::Transport);
                assert!(!error.message().is_empty());
            }
            other => panic!("expected error terminal, got {other:?}"),
        }
        let types: Vec<&str> = protocol.sink.events.iter().map(Event::type_name).collect();
        assert_eq!(types, vec!["session_start", "error"]);
    }

    #[tokio::test]
    async fn unreachable_gateway_redacts_the_lease_token_from_terminal_errors() {
        let base_url = closed_port_base_url();
        let config = test_config(&base_url, 10);
        let gateway = GatewayClient::new(&config).expect("gateway client");
        let prefix = PromptPrefix::new("system", Vec::new(), "instructions");
        let mut protocol = ProtocolLoop::new(
            config,
            gateway,
            prefix,
            UnavailableToolDispatcher,
            RecordingSink::default(),
        );
        let terminal = protocol.run().await.expect("terminal error");
        let line = match terminal {
            Terminal::Error(error) => {
                assert!(!error.message().contains(TEST_TOKEN));
                error.event_line()
            }
            other => panic!("expected error terminal, got {other:?}"),
        };
        assert!(!line.contains(TEST_TOKEN));
    }

    #[test]
    fn bounded_preview_is_utf8_safe_and_bounded() {
        assert_eq!(bounded_preview("short", 10), "short");
        assert_eq!(bounded_preview("abcdef", 4), "abcd");
        let text = "aé世界";
        let preview = bounded_preview(text, 4);
        assert!(preview.len() <= 4);
        assert!(text.starts_with(&preview));
        assert!(!preview.is_empty());
    }
}
