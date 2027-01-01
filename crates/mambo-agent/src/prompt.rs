//! Canonical prompt-prefix serialization with append-only message history.
//!
//! The serialized prefix is `[system prompt] + [tool schemas] +
//! [task instructions]`; only [`PromptPrefix::append_message`] extends the
//! history tail. Every byte of the prefix and of each history entry is
//! deterministic: messages use a fixed field order and JSON values are backed
//! by `BTreeMap`, whose keys serialize in sorted order.

use serde::{Serialize, Serializer};

use crate::gateway::{ChatMessage, ChatRequest, ChatTool, ToolCall};

/// One canonical chat message in the append-only history.
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    /// System-role message.
    System {
        /// Message text.
        content: String,
    },
    /// User-role message.
    User {
        /// Message text.
        content: String,
    },
    /// Assistant-role message, optionally carrying tool calls.
    Assistant {
        /// Message text (empty when the assistant only called tools).
        content: String,
        /// Tool calls requested by the assistant.
        tool_calls: Option<Vec<ToolCall>>,
    },
    /// Tool-role message answering an assistant tool call.
    Tool {
        /// Tool result text.
        content: String,
        /// Identifier of the assistant tool call being answered.
        tool_call_id: String,
    },
}

#[derive(Serialize)]
struct WireMessage<'a> {
    role: &'static str,
    content: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_calls: Option<&'a [ToolCall]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<&'a str>,
}

impl Message {
    /// The OpenAI wire role for this message.
    #[must_use]
    pub fn role(&self) -> &'static str {
        match self {
            Self::System { .. } => "system",
            Self::User { .. } => "user",
            Self::Assistant { .. } => "assistant",
            Self::Tool { .. } => "tool",
        }
    }

    /// The message text.
    #[must_use]
    pub fn content(&self) -> &str {
        match self {
            Self::System { content }
            | Self::User { content }
            | Self::Assistant { content, .. }
            | Self::Tool { content, .. } => content,
        }
    }

    /// The assistant tool calls, when present.
    #[must_use]
    pub fn tool_calls(&self) -> Option<&[ToolCall]> {
        match self {
            Self::Assistant { tool_calls, .. } => tool_calls.as_deref(),
            Self::System { .. } | Self::User { .. } | Self::Tool { .. } => None,
        }
    }

    /// The answered tool call identifier, when present.
    #[must_use]
    pub fn tool_call_id(&self) -> Option<&str> {
        match self {
            Self::Tool { tool_call_id, .. } => Some(tool_call_id),
            Self::System { .. } | Self::User { .. } | Self::Assistant { .. } => None,
        }
    }

    /// Canonical compact JSON bytes for this message.
    ///
    /// Field order is fixed as `role`, `content`, `tool_calls`,
    /// `tool_call_id`; absent optional fields are omitted.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("serializing a message to JSON cannot fail")
    }

    fn to_chat_message(&self) -> ChatMessage {
        ChatMessage {
            role: self.role().to_owned(),
            content: Some(self.content().to_owned()),
            tool_calls: self.tool_calls().map(<[ToolCall]>::to_vec),
            tool_call_id: self.tool_call_id().map(str::to_owned),
            name: None,
        }
    }
}

impl Serialize for Message {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        WireMessage {
            role: self.role(),
            content: self.content(),
            tool_calls: self.tool_calls(),
            tool_call_id: self.tool_call_id(),
        }
        .serialize(serializer)
    }
}

#[derive(Serialize)]
struct PrefixWire<'a> {
    system_prompt: &'a str,
    tool_schemas: &'a [ChatTool],
    task_instructions: &'a str,
}

/// Canonical serializer for the cacheable prompt prefix plus appended history.
#[derive(Debug, Clone)]
pub struct PromptPrefix {
    system: String,
    tools: Vec<ChatTool>,
    task_instructions: String,
    history: Vec<Message>,
    epoch: u64,
}

impl PromptPrefix {
    /// Build a prefix from its three constant sections.
    #[must_use]
    pub fn new(
        system: impl Into<String>,
        tools: Vec<ChatTool>,
        task_instructions: impl Into<String>,
    ) -> Self {
        Self {
            system: system.into(),
            tools,
            task_instructions: task_instructions.into(),
            history: Vec::new(),
            epoch: 0,
        }
    }

    /// Append one message to the history tail.
    ///
    /// The prefix and all previously appended history entries are unchanged
    /// by construction: this method only pushes a new tail element.
    pub fn append_message(&mut self, message: Message) {
        self.history.push(message);
    }

    /// The constant system prompt section.
    #[must_use]
    pub fn system_prompt(&self) -> &str {
        &self.system
    }

    /// The constant task-instructions section.
    #[must_use]
    pub fn task_instructions(&self) -> &str {
        &self.task_instructions
    }

    /// The history entries currently appended to this prefix.
    #[must_use]
    pub fn history(&self) -> &[Message] {
        &self.history
    }

    /// The current cache epoch, starting at `0`.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The outbound wire-order messages: system prompt, task instructions,
    /// then the appended history.
    #[must_use]
    pub fn messages(&self) -> Vec<Message> {
        let mut messages = Vec::with_capacity(self.history.len() + 2);
        messages.push(Message::System {
            content: self.system.clone(),
        });
        messages.push(Message::User {
            content: self.task_instructions.clone(),
        });
        messages.extend(self.history.iter().cloned());
        messages
    }

    /// Replace the history with a deterministic compaction rewrite and open
    /// the next cache epoch, returning the new epoch.
    ///
    /// This is the one deliberate non-append rewrite boundary: outside it the
    /// history is append-only, and every compaction opens a fresh cache epoch.
    pub fn open_new_cache_epoch(&mut self, history: Vec<Message>) -> u64 {
        self.history = history;
        self.epoch = self.epoch.saturating_add(1);
        self.epoch
    }

    /// Canonical bytes of the constant prefix: system prompt, tool schemas,
    /// then task instructions.
    #[must_use]
    pub fn prefix_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(&PrefixWire {
            system_prompt: &self.system,
            tool_schemas: &self.tools,
            task_instructions: &self.task_instructions,
        })
        .expect("serializing the prompt prefix to JSON cannot fail")
    }

    /// Canonical bytes for each appended history entry, in append order.
    #[must_use]
    pub fn history_entry_bytes(&self) -> Vec<Vec<u8>> {
        self.history.iter().map(Message::canonical_bytes).collect()
    }

    /// Build the outbound chat request: system prompt, task instructions,
    /// then the append-only history, with the constant tool schemas attached.
    #[must_use]
    pub fn to_request(&self, model: impl Into<String>) -> ChatRequest {
        let mut messages = Vec::with_capacity(self.history.len() + 2);
        messages.push(
            Message::System {
                content: self.system.clone(),
            }
            .to_chat_message(),
        );
        messages.push(
            Message::User {
                content: self.task_instructions.clone(),
            }
            .to_chat_message(),
        );
        messages.extend(self.history.iter().map(Message::to_chat_message));

        ChatRequest {
            model: model.into(),
            messages,
            tools: if self.tools.is_empty() {
                None
            } else {
                Some(self.tools.clone())
            },
            tool_choice: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::gateway::{FunctionCall, FunctionDefinition};

    fn tool_call(id: &str, name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: id.to_owned(),
            kind: "function".to_owned(),
            function: FunctionCall {
                name: name.to_owned(),
                arguments: arguments.to_owned(),
            },
        }
    }

    fn read_file_tool() -> ChatTool {
        let parameters: Value = serde_json::from_str(
            r#"{"type":"object","properties":{"path":{"type":"string"}},"required":["path"],"b":1,"a":2}"#,
        )
        .expect("valid schema JSON");
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "read_file".to_owned(),
                description: Some("read a file".to_owned()),
                parameters,
            },
        }
    }

    fn as_str(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).expect("canonical JSON is UTF-8")
    }

    #[test]
    fn message_serialization_has_fixed_field_order() {
        let user = Message::User {
            content: "hello".to_owned(),
        };
        assert_eq!(
            as_str(&user.canonical_bytes()),
            r#"{"role":"user","content":"hello"}"#
        );

        let tool = Message::Tool {
            content: "done".to_owned(),
            tool_call_id: "call_1".to_owned(),
        };
        assert_eq!(
            as_str(&tool.canonical_bytes()),
            r#"{"role":"tool","content":"done","tool_call_id":"call_1"}"#
        );

        let assistant = Message::Assistant {
            content: "thinking".to_owned(),
            tool_calls: Some(vec![tool_call("call_1", "read_file", "{}")]),
        };
        assert_eq!(
            as_str(&assistant.canonical_bytes()),
            r#"{"role":"assistant","content":"thinking","tool_calls":[{"id":"call_1","type":"function","function":{"name":"read_file","arguments":"{}"}}]}"#
        );

        assert_eq!(user.role(), "user");
        assert_eq!(user.content(), "hello");
        assert!(user.tool_calls().is_none());
        assert!(user.tool_call_id().is_none());
        assert_eq!(assistant.tool_calls().map(<[ToolCall]>::len), Some(1));
        assert_eq!(tool.tool_call_id(), Some("call_1"));
    }

    #[test]
    fn message_serialization_escapes_control_characters_without_raw_ansi() {
        let message = Message::User {
            content: "red \u{1b}[31m世界\nnext".to_owned(),
        };
        let bytes = message.canonical_bytes();
        assert!(!bytes.contains(&0x1b), "raw ESC byte in {bytes:?}");
        assert!(!bytes.contains(&b'\n'), "raw newline in {bytes:?}");
        assert!(
            !as_str(&bytes).contains('\u{1b}'),
            "ANSI escape leaked into canonical message"
        );
        let parsed: Value = serde_json::from_slice(&bytes).expect("valid JSON");
        assert_eq!(parsed["content"], "red \u{1b}[31m世界\nnext");
        assert!(bytes.windows("世界".len()).any(|w| w == "世界".as_bytes()));
    }

    #[test]
    fn prefix_bytes_are_stable_across_consecutive_turns() {
        let mut prefix =
            PromptPrefix::new("system prompt", vec![read_file_tool()], "task instructions");
        let initial_prefix = prefix.prefix_bytes();
        assert!(prefix.history_entry_bytes().is_empty());

        let prefix_text = as_str(&initial_prefix);
        let system_pos = prefix_text
            .find("system prompt")
            .expect("system prompt present");
        let tool_pos = prefix_text.find("read_file").expect("tool schema present");
        let instructions_pos = prefix_text
            .find("task instructions")
            .expect("task instructions present");
        assert!(system_pos < tool_pos, "prefix text: {prefix_text}");
        assert!(tool_pos < instructions_pos, "prefix text: {prefix_text}");
        assert!(
            prefix_text.contains(r#""a":2,"b":1"#),
            "tool schema JSON keys must be BTreeMap-sorted: {prefix_text}"
        );

        let turn_one_user = Message::User {
            content: "turn one".to_owned(),
        };
        prefix.append_message(turn_one_user.clone());
        let after_turn_one = prefix.history_entry_bytes();
        assert_eq!(after_turn_one.len(), 1);
        assert_eq!(after_turn_one[0], turn_one_user.canonical_bytes());
        assert_eq!(prefix.prefix_bytes(), initial_prefix);

        let turn_one_assistant = Message::Assistant {
            content: "calling tool".to_owned(),
            tool_calls: Some(vec![tool_call("call_1", "read_file", r#"{"path":"a"}"#)]),
        };
        prefix.append_message(turn_one_assistant.clone());
        let after_assistant = prefix.history_entry_bytes();
        assert_eq!(after_assistant.len(), 2);
        assert_eq!(after_assistant[0], after_turn_one[0]);
        assert_eq!(after_assistant[1], turn_one_assistant.canonical_bytes());
        assert_eq!(prefix.prefix_bytes(), initial_prefix);

        let turn_two_user = Message::User {
            content: "turn two".to_owned(),
        };
        prefix.append_message(turn_two_user);
        let after_turn_two = prefix.history_entry_bytes();
        assert_eq!(after_turn_two.len(), 3);
        assert_eq!(after_turn_two[0], after_turn_one[0]);
        assert_eq!(after_turn_two[1], after_assistant[1]);
        assert_eq!(
            after_turn_two[2],
            Message::User {
                content: "turn two".to_owned()
            }
            .canonical_bytes()
        );
        assert_eq!(prefix.prefix_bytes(), initial_prefix);
    }

    #[test]
    fn to_request_orders_prefix_sections_then_history() {
        let mut prefix =
            PromptPrefix::new("system prompt", vec![read_file_tool()], "task instructions");
        prefix.append_message(Message::User {
            content: "first".to_owned(),
        });
        prefix.append_message(Message::Assistant {
            content: String::new(),
            tool_calls: Some(vec![tool_call("call_1", "read_file", "{}")]),
        });

        let request = prefix.to_request("test-model");
        assert_eq!(request.model, "test-model");
        assert!(request.tool_choice.is_none());
        assert_eq!(request.tools.as_ref().map(Vec::len), Some(1));
        assert_eq!(
            request
                .tools
                .as_ref()
                .map(|tools| tools[0].function.name.as_str()),
            Some("read_file")
        );
        let roles: Vec<&str> = request
            .messages
            .iter()
            .map(|message| message.role.as_str())
            .collect();
        assert_eq!(roles, vec!["system", "user", "user", "assistant"]);
        assert_eq!(
            request.messages[0].content.as_deref(),
            Some("system prompt")
        );
        assert_eq!(
            request.messages[1].content.as_deref(),
            Some("task instructions")
        );
        assert_eq!(request.messages[2].content.as_deref(), Some("first"));
        assert_eq!(
            request.messages[3]
                .tool_calls
                .as_ref()
                .map(|calls| calls[0].id.as_str()),
            Some("call_1")
        );

        let without_tools = PromptPrefix::new("system", Vec::new(), "instructions");
        assert!(without_tools.to_request("m").tools.is_none());
    }

    #[test]
    fn prefix_changes_when_a_prefix_section_changes() {
        let base = PromptPrefix::new("system", Vec::new(), "instructions").prefix_bytes();
        let other_system = PromptPrefix::new("other system", Vec::new(), "instructions");
        let other_instructions = PromptPrefix::new("system", Vec::new(), "other instructions");
        let other_tools = PromptPrefix::new("system", vec![read_file_tool()], "instructions");

        assert_ne!(base, other_system.prefix_bytes());
        assert_ne!(base, other_instructions.prefix_bytes());
        assert_ne!(base, other_tools.prefix_bytes());
    }

    #[test]
    fn tool_arguments_remain_canonical_json_values() {
        let prefix = PromptPrefix::new("system", vec![read_file_tool()], "instructions");
        let value =
            serde_json::to_value(prefix.to_request("m").tools.expect("tools present")[0].clone())
                .expect("serialize tool");
        assert_eq!(value["function"]["parameters"]["a"], json!(2));
    }
}
