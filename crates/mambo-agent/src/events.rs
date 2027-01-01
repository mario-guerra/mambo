//! Typed JSONL event stream.
//!
//! Every event serializes to one compact JSON object tagged by `type` with an
//! RFC 3339 UTC `ts`; [`JsonlEventSink`] writes one object per line and
//! flushes after each line.

use std::io::{self, Write};

use serde::{Serialize, Serializer};
use serde_json::Value;

use crate::error::AgentErrorCode;
use crate::time::utc_rfc3339_now;

/// One typed agent observability event.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Session initialization metadata.
    SessionStart {
        /// Routed model identifier.
        model: String,
        /// Configured turn ceiling.
        max_turns: u32,
        /// Configured context window ceiling.
        max_context_tokens: u64,
    },
    /// One assistant message.
    Assistant {
        /// Turn number.
        turn: u32,
        /// Assistant text (possibly empty when only tool calls are emitted).
        text: String,
        /// Tool-call identifiers requested by this assistant message.
        tool_call_ids: Vec<String>,
    },
    /// One assistant tool-call request.
    ToolCall {
        /// Turn number.
        turn: u32,
        /// Provider-assigned tool-call identifier.
        call_id: String,
        /// Tool name.
        tool: String,
        /// Bounded preview of the arguments JSON.
        arguments_preview: String,
    },
    /// One tool execution result.
    ToolResult {
        /// Provider-assigned tool-call identifier being answered.
        call_id: String,
        /// Whether the tool succeeded.
        ok: bool,
        /// Result size in bytes.
        bytes: u64,
        /// Whether the result was truncated.
        truncated: bool,
        /// Bounded preview of the result text.
        preview: String,
    },
    /// One context-compaction epoch rewrite.
    Compaction {
        /// Turn number.
        turn: u32,
        /// New cache epoch.
        epoch: u64,
        /// Estimated tokens before compaction.
        before_tokens: u64,
        /// Estimated tokens after compaction.
        after_tokens: u64,
        /// Number of recent turns kept verbatim.
        kept_turns: u32,
    },
    /// Clean session termination.
    SessionEnd {
        /// Final turn number.
        turn: u32,
        /// Termination reason (`completed` for a clean finish).
        reason: String,
        /// Optional gateway usage accounting.
        usage: Option<Value>,
    },
    /// Terminal error event.
    Error {
        /// Closed error code.
        code: AgentErrorCode,
        /// Redacted error message.
        message: String,
    },
}

impl Event {
    /// Serialize this event as one compact JSON object line (without the
    /// trailing newline).
    #[must_use]
    pub fn to_json_line(&self) -> String {
        serde_json::to_string(self).expect("serializing an event to JSON cannot fail")
    }

    /// The wire `type` tag for this event.
    #[must_use]
    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::SessionStart { .. } => "session_start",
            Self::Assistant { .. } => "assistant",
            Self::ToolCall { .. } => "tool_call",
            Self::ToolResult { .. } => "tool_result",
            Self::Compaction { .. } => "compaction",
            Self::SessionEnd { .. } => "session_end",
            Self::Error { .. } => "error",
        }
    }
}

#[derive(Serialize)]
struct SessionStartWire<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: &'a str,
    model: &'a str,
    max_turns: u32,
    max_context_tokens: u64,
    turn: u32,
}

#[derive(Serialize)]
struct AssistantWire<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: &'a str,
    turn: u32,
    text: &'a str,
    tool_call_ids: &'a [String],
}

#[derive(Serialize)]
struct ToolCallWire<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: &'a str,
    turn: u32,
    call_id: &'a str,
    tool: &'a str,
    arguments_preview: &'a str,
}

#[derive(Serialize)]
struct ToolResultWire<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: &'a str,
    call_id: &'a str,
    ok: bool,
    bytes: u64,
    truncated: bool,
    preview: &'a str,
}

#[derive(Serialize)]
struct CompactionWire<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: &'a str,
    turn: u32,
    epoch: u64,
    before_tokens: u64,
    after_tokens: u64,
    kept_turns: u32,
}

#[derive(Serialize)]
struct SessionEndWire<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: &'a str,
    turn: u32,
    reason: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage: Option<&'a Value>,
}

#[derive(Serialize)]
struct ErrorWire<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    ts: &'a str,
    code: &'a str,
    message: &'a str,
}

impl Serialize for Event {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let ts = utc_rfc3339_now();
        match self {
            Self::SessionStart {
                model,
                max_turns,
                max_context_tokens,
            } => SessionStartWire {
                kind: "session_start",
                ts: &ts,
                model,
                max_turns: *max_turns,
                max_context_tokens: *max_context_tokens,
                turn: 0,
            }
            .serialize(serializer),
            Self::Assistant {
                turn,
                text,
                tool_call_ids,
            } => AssistantWire {
                kind: "assistant",
                ts: &ts,
                turn: *turn,
                text,
                tool_call_ids,
            }
            .serialize(serializer),
            Self::ToolCall {
                turn,
                call_id,
                tool,
                arguments_preview,
            } => ToolCallWire {
                kind: "tool_call",
                ts: &ts,
                turn: *turn,
                call_id,
                tool,
                arguments_preview,
            }
            .serialize(serializer),
            Self::ToolResult {
                call_id,
                ok,
                bytes,
                truncated,
                preview,
            } => ToolResultWire {
                kind: "tool_result",
                ts: &ts,
                call_id,
                ok: *ok,
                bytes: *bytes,
                truncated: *truncated,
                preview,
            }
            .serialize(serializer),
            Self::Compaction {
                turn,
                epoch,
                before_tokens,
                after_tokens,
                kept_turns,
            } => CompactionWire {
                kind: "compaction",
                ts: &ts,
                turn: *turn,
                epoch: *epoch,
                before_tokens: *before_tokens,
                after_tokens: *after_tokens,
                kept_turns: *kept_turns,
            }
            .serialize(serializer),
            Self::SessionEnd {
                turn,
                reason,
                usage,
            } => SessionEndWire {
                kind: "session_end",
                ts: &ts,
                turn: *turn,
                reason,
                usage: usage.as_ref(),
            }
            .serialize(serializer),
            Self::Error { code, message } => ErrorWire {
                kind: "error",
                ts: &ts,
                code: code.as_str(),
                message,
            }
            .serialize(serializer),
        }
    }
}

/// Sink for typed agent events.
pub trait EventSink {
    /// Emit one event.
    fn emit(&mut self, event: &Event) -> io::Result<()>;
}

/// JSONL event sink writing one compact JSON object per line and flushing
/// after each line.
#[derive(Debug)]
pub struct JsonlEventSink<W: Write> {
    writer: W,
}

impl<W: Write> JsonlEventSink<W> {
    /// Build a sink over any writer.
    pub fn new(writer: W) -> Self {
        Self { writer }
    }

    /// Consume the sink and return the underlying writer.
    pub fn into_inner(self) -> W {
        self.writer
    }
}

impl<W: Write> EventSink for JsonlEventSink<W> {
    fn emit(&mut self, event: &Event) -> io::Result<()> {
        let mut line = event.to_json_line();
        line.push('\n');
        self.writer.write_all(line.as_bytes())?;
        self.writer.flush()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;

    #[derive(Default)]
    struct WriterState {
        bytes: Vec<u8>,
        flushes: usize,
    }

    #[derive(Clone)]
    struct RecordingWriter {
        state: Rc<RefCell<WriterState>>,
    }

    impl Write for RecordingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.state.borrow_mut().bytes.extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.state.borrow_mut().flushes += 1;
            Ok(())
        }
    }

    fn all_events() -> Vec<(Event, &'static str)> {
        vec![
            (
                Event::SessionStart {
                    model: "test-model".to_owned(),
                    max_turns: 120,
                    max_context_tokens: 100_000,
                },
                "session_start",
            ),
            (
                Event::Assistant {
                    turn: 1,
                    text: "hello".to_owned(),
                    tool_call_ids: vec!["call_1".to_owned()],
                },
                "assistant",
            ),
            (
                Event::ToolCall {
                    turn: 1,
                    call_id: "call_1".to_owned(),
                    tool: "read_file".to_owned(),
                    arguments_preview: "{\"path\":\"a\"}".to_owned(),
                },
                "tool_call",
            ),
            (
                Event::ToolResult {
                    call_id: "call_1".to_owned(),
                    ok: true,
                    bytes: 12,
                    truncated: false,
                    preview: "file content".to_owned(),
                },
                "tool_result",
            ),
            (
                Event::Compaction {
                    turn: 4,
                    epoch: 2,
                    before_tokens: 90_000,
                    after_tokens: 20_000,
                    kept_turns: 3,
                },
                "compaction",
            ),
            (
                Event::SessionEnd {
                    turn: 6,
                    reason: "completed".to_owned(),
                    usage: Some(json!({"prompt_tokens": 10, "total_tokens": 15})),
                },
                "session_end",
            ),
            (
                Event::Error {
                    code: AgentErrorCode::DoomLoop,
                    message: "repeated tool call".to_owned(),
                },
                "error",
            ),
        ]
    }

    fn assert_rfc3339_utc(ts: &str) {
        assert_eq!(ts.len(), 20, "unexpected ts {ts:?}");
        assert_eq!(&ts[4..5], "-");
        assert_eq!(&ts[7..8], "-");
        assert_eq!(&ts[10..11], "T");
        assert_eq!(&ts[13..14], ":");
        assert_eq!(&ts[16..17], ":");
        assert_eq!(&ts[19..20], "Z");
        for index in [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18] {
            assert!(ts.as_bytes()[index].is_ascii_digit(), "ts: {ts:?}");
        }
    }

    #[test]
    fn emits_one_compact_json_object_per_line_and_flushes_each_line() {
        let state = Rc::new(RefCell::new(WriterState::default()));
        let mut sink = JsonlEventSink::new(RecordingWriter {
            state: Rc::clone(&state),
        });

        let events = all_events();
        for (index, (event, _)) in events.iter().enumerate() {
            sink.emit(event).expect("emit");
            let snapshot = state.borrow();
            assert_eq!(snapshot.flushes, index + 1, "flush after event {index}");
            let text = String::from_utf8(snapshot.bytes.clone()).expect("utf-8 lines");
            assert_eq!(text.lines().count(), index + 1);
        }

        let snapshot = state.borrow();
        let text = String::from_utf8(snapshot.bytes.clone()).expect("utf-8 lines");
        assert!(text.ends_with('\n'));
        assert!(!text.contains("\n\n"));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), events.len());
        for (line, (_, expected_type)) in lines.iter().zip(events.iter()) {
            assert!(line.starts_with('{') && line.ends_with('}'), "line: {line}");
            assert!(!line.contains('\n'));
            let parsed: Value = serde_json::from_str(line).expect("JSON line");
            assert_eq!(parsed["type"], *expected_type);
            let ts = parsed["ts"].as_str().expect("ts string");
            assert_rfc3339_utc(ts);
        }
    }

    #[test]
    fn session_start_line_is_compact_and_carries_turn_zero() {
        let event = Event::SessionStart {
            model: "test-model".to_owned(),
            max_turns: 120,
            max_context_tokens: 100_000,
        };
        let line = event.to_json_line();
        let parsed: Value = serde_json::from_str(&line).expect("valid JSON");
        let ts = parsed["ts"].as_str().expect("ts");
        assert_eq!(
            line,
            format!(
                r#"{{"type":"session_start","ts":"{ts}","model":"test-model","max_turns":120,"max_context_tokens":100000,"turn":0}}"#
            ),
            "line must be compact with fixed field order"
        );
        assert_eq!(event.type_name(), "session_start");
    }

    #[test]
    fn every_variant_serializes_its_documented_payload_fields() {
        let mut lines = Vec::new();
        for (event, expected_type) in all_events() {
            let line = serde_json::to_string(&event).expect("serialize event");
            let parsed: Value = serde_json::from_str(&line).expect("valid JSON");
            assert_eq!(parsed["type"], expected_type);
            assert_rfc3339_utc(parsed["ts"].as_str().expect("ts"));
            lines.push(parsed);
        }

        assert_eq!(lines[0]["model"], "test-model");
        assert_eq!(lines[0]["max_turns"], 120);
        assert_eq!(lines[0]["max_context_tokens"], 100_000);
        assert_eq!(lines[0]["turn"], 0);

        assert_eq!(lines[1]["turn"], 1);
        assert_eq!(lines[1]["text"], "hello");
        assert_eq!(lines[1]["tool_call_ids"], json!(["call_1"]));

        assert_eq!(lines[2]["turn"], 1);
        assert_eq!(lines[2]["call_id"], "call_1");
        assert_eq!(lines[2]["tool"], "read_file");
        assert_eq!(lines[2]["arguments_preview"], "{\"path\":\"a\"}");

        assert_eq!(lines[3]["call_id"], "call_1");
        assert_eq!(lines[3]["ok"], true);
        assert_eq!(lines[3]["bytes"], 12);
        assert_eq!(lines[3]["truncated"], false);
        assert_eq!(lines[3]["preview"], "file content");

        assert_eq!(lines[5]["turn"], 6);
        assert_eq!(lines[5]["reason"], "completed");
        assert_eq!(lines[5]["usage"]["total_tokens"], 15);

        assert_eq!(lines[6]["code"], "doom_loop");
        assert_eq!(lines[6]["message"], "repeated tool call");
    }

    #[test]
    fn compaction_variant_is_serializable_and_unmutated_across_serialization() {
        let event = Event::Compaction {
            turn: 4,
            epoch: 2,
            before_tokens: 90_000,
            after_tokens: 20_000,
            kept_turns: 3,
        };
        let line = serde_json::to_string(&event).expect("serialize compaction");
        let parsed: Value = serde_json::from_str(&line).expect("valid JSON");
        assert_eq!(parsed["type"], "compaction");
        assert_eq!(parsed["turn"], 4);
        assert_eq!(parsed["epoch"], 2);
        assert_eq!(parsed["before_tokens"], 90_000);
        assert_eq!(parsed["after_tokens"], 20_000);
        assert_eq!(parsed["kept_turns"], 3);
        assert_eq!(event.type_name(), "compaction");
    }

    #[test]
    fn session_end_omits_usage_when_absent() {
        let event = Event::SessionEnd {
            turn: 2,
            reason: "completed".to_owned(),
            usage: None,
        };
        let parsed: Value = serde_json::from_str(&event.to_json_line()).expect("valid JSON");
        assert_eq!(parsed["type"], "session_end");
        assert_eq!(parsed["reason"], "completed");
        assert!(
            parsed.get("usage").is_none(),
            "usage must be omitted: {parsed}"
        );
    }

    #[test]
    fn esc_injection_never_emits_a_raw_ansi_escape_byte() {
        let text = "red \u{1b}[31mansi\u{1b}[0m and 世界 café";
        let events = vec![
            Event::Assistant {
                turn: 1,
                text: text.to_owned(),
                tool_call_ids: Vec::new(),
            },
            Event::ToolCall {
                turn: 1,
                call_id: "call_\u{1b}[2J".to_owned(),
                tool: "run_command".to_owned(),
                arguments_preview: format!("\u{1b}[1m{text}"),
            },
            Event::ToolResult {
                call_id: "call_1".to_owned(),
                ok: false,
                bytes: 5,
                truncated: false,
                preview: text.to_owned(),
            },
            Event::Error {
                code: AgentErrorCode::Protocol,
                message: text.to_owned(),
            },
        ];

        let state = Rc::new(RefCell::new(WriterState::default()));
        let mut sink = JsonlEventSink::new(RecordingWriter {
            state: Rc::clone(&state),
        });
        for event in &events {
            sink.emit(event).expect("emit");
        }

        let snapshot = state.borrow();
        assert!(
            !snapshot.bytes.contains(&0x1b),
            "raw ESC byte in emitted output: {:?}",
            String::from_utf8_lossy(&snapshot.bytes)
        );
        let output = String::from_utf8(snapshot.bytes.clone()).expect("utf-8 output");
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines.len(), events.len());
        for line in &lines {
            assert!(!line.contains('\u{1b}'));
            let parsed: Value = serde_json::from_str(line).expect("JSON line");
            assert_eq!(parsed["ts"].as_str().map(str::len), Some(20));
        }

        let assistant: Value = serde_json::from_str(lines[0]).expect("assistant JSON");
        assert_eq!(assistant["text"], text);
        let tool_call: Value = serde_json::from_str(lines[1]).expect("tool_call JSON");
        assert_eq!(tool_call["arguments_preview"], format!("\u{1b}[1m{text}"));
        let tool_result: Value = serde_json::from_str(lines[2]).expect("tool_result JSON");
        assert_eq!(tool_result["preview"], text);
        let error: Value = serde_json::from_str(lines[3]).expect("error JSON");
        assert_eq!(error["message"], text);
        assert!(output.contains("世界 café"));
    }
}
