//! Tool dispatch seam and the default unavailable-tool stub.
//!
//! T1 ships no coding tools; [`UnavailableToolDispatcher`] answers every tool
//! call with a structured recoverable tool error so the protocol loop can
//! continue without crashing.

use crate::gateway::ToolCall;

/// Typed result of dispatching one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResultPayload {
    /// Provider-assigned call identifier being answered.
    pub call_id: String,
    /// Whether the tool succeeded.
    pub ok: bool,
    /// Result text returned to the model.
    pub content: String,
    /// Number of bytes in `content`.
    pub bytes: u64,
    /// Whether `content` was truncated to the configured byte cap.
    pub truncated: bool,
}

impl ToolResultPayload {
    /// Build a payload and record its byte length.
    #[must_use]
    pub fn new(
        call_id: impl Into<String>,
        ok: bool,
        content: impl Into<String>,
        truncated: bool,
    ) -> Self {
        let content = content.into();
        let bytes = content.len() as u64;
        Self {
            call_id: call_id.into(),
            ok,
            content,
            bytes,
            truncated,
        }
    }
}

/// Dispatches an assistant tool call into a structured result.
pub trait ToolDispatcher {
    /// Execute `call` and return its structured result; tool failures are
    /// reported through `ok = false` rather than panicking.
    fn dispatch(&mut self, call: &ToolCall) -> ToolResultPayload;
}

/// Default T1 dispatcher: every tool call returns a structured unavailable
/// tool error.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnavailableToolDispatcher;

impl ToolDispatcher for UnavailableToolDispatcher {
    fn dispatch(&mut self, call: &ToolCall) -> ToolResultPayload {
        let content = format!(
            "tool_error: tool '{}' is not available in this T1 build",
            call.function.name
        );
        ToolResultPayload::new(call.id.clone(), false, content, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::FunctionCall;

    fn call(id: &str, name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: id.to_owned(),
            kind: "function".to_owned(),
            function: FunctionCall {
                name: name.to_owned(),
                arguments: arguments.to_owned(),
            },
        }
    }

    #[test]
    fn unavailable_dispatcher_returns_false_with_the_structured_tool_error() {
        let mut dispatcher = UnavailableToolDispatcher;
        let payload = dispatcher.dispatch(&call("call_1", "read_file", r#"{"path":"a"}"#));
        assert_eq!(payload.call_id, "call_1");
        assert!(!payload.ok);
        assert_eq!(
            payload.content,
            "tool_error: tool 'read_file' is not available in this T1 build"
        );
        assert!(!payload.truncated);
        assert_eq!(payload.bytes, payload.content.len() as u64);

        let other = dispatcher.dispatch(&call("call_2", "run_command", "{}"));
        assert_eq!(other.call_id, "call_2");
        assert!(!other.ok);
        assert_eq!(
            other.content,
            "tool_error: tool 'run_command' is not available in this T1 build"
        );
    }

    #[test]
    fn unavailable_dispatcher_is_usable_through_the_trait_object() {
        let mut dispatcher: Box<dyn ToolDispatcher> = Box::new(UnavailableToolDispatcher);
        let payload = dispatcher.dispatch(&call("call_9", "list_files", "{}"));
        assert!(!payload.ok);
        assert!(payload.content.contains("tool 'list_files'"));
    }

    #[test]
    fn payload_byte_length_counts_utf8_bytes() {
        let payload = ToolResultPayload::new("call_1", true, "héllo", false);
        assert_eq!(payload.bytes, "héllo".len() as u64);
        assert_eq!(payload.bytes, 6);
        assert!(payload.ok);
        assert_eq!(payload.content, "héllo");
    }
}
