//! Sliding-window doom-loop detection and tool-call normalization.
//!
//! The guard tracks the last ten normalized tool calls. Repeating the same
//! normalized key five times within that window triggers one corrective
//! warning; reaching eight repeats aborts the session.

use std::collections::{HashSet, VecDeque};

use serde_json::Value;

use crate::gateway::ToolCall;

/// Number of most recent tool calls retained in the sliding window.
pub const WINDOW_SIZE: usize = 10;
/// Repeats within the window at which a corrective nudge is emitted.
pub const NUDGE_THRESHOLD: usize = 5;
/// Repeats within the window at which the session aborts.
pub const ABORT_THRESHOLD: usize = 8;

/// Decision returned for each recorded tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoomDecision {
    /// No threshold crossed.
    Continue,
    /// Emit the single corrective warning for this normalized key.
    Warn,
    /// Abort the session with a `doom_loop` error.
    Abort,
}

/// Sliding-window guard over normalized tool-call keys.
#[derive(Debug, Clone, Default)]
pub struct DoomLoopGuard {
    window: VecDeque<String>,
    warned_keys: HashSet<String>,
}

impl DoomLoopGuard {
    /// Construct an empty guard.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record one normalized tool-call key and return the resulting decision.
    ///
    /// The window holds the last [`WINDOW_SIZE`] calls. Abort wins over warn
    /// at threshold crossings; a key is warned at most once per session.
    pub fn record(&mut self, normalized_key: &str) -> DoomDecision {
        self.window.push_back(normalized_key.to_owned());
        while self.window.len() > WINDOW_SIZE {
            self.window.pop_front();
        }

        let repeats = self
            .window
            .iter()
            .filter(|key| key.as_str() == normalized_key)
            .count();
        if repeats >= ABORT_THRESHOLD {
            return DoomDecision::Abort;
        }
        if repeats >= NUDGE_THRESHOLD && self.warned_keys.insert(normalized_key.to_owned()) {
            return DoomDecision::Warn;
        }
        DoomDecision::Continue
    }

    /// Normalize a tool call into its doom-loop comparison key.
    ///
    /// The key is the tool name plus either the leading command program and
    /// first subcommand for `run_command`, or the primary path/pattern
    /// basename for other tools. Flags and other arguments are elided, path
    /// tokens are reduced to basenames, and malformed argument JSON falls
    /// back to a raw-string key instead of panicking.
    #[must_use]
    pub fn normalize_tool_call(&self, call: &ToolCall) -> String {
        let name = call.function.name.as_str();
        let arguments = call.function.arguments.as_str();
        match serde_json::from_str::<Value>(arguments) {
            Ok(Value::Object(object)) => match primary_subject(name, &object) {
                Some(subject) if !subject.is_empty() => format!("{name}:{subject}"),
                _ => raw_fallback(name, arguments),
            },
            _ => raw_fallback(name, arguments),
        }
    }
}

fn raw_fallback(name: &str, arguments: &str) -> String {
    format!("{name}:raw:{arguments}")
}

fn primary_subject(name: &str, object: &serde_json::Map<String, Value>) -> Option<String> {
    match name {
        "run_command" => command_subject(object),
        "edit_file" => edit_subject(object),
        "read_file" | "write_file" => object
            .get("path")
            .and_then(Value::as_str)
            .map(|value| basename(value).to_owned()),
        "search_files" => object
            .get("pattern")
            .and_then(Value::as_str)
            .map(|value| basename(value).to_owned()),
        "list_files" => object
            .get("glob")
            .and_then(Value::as_str)
            .or_else(|| object.get("path").and_then(Value::as_str))
            .map(|value| basename(value).to_owned()),
        _ => object
            .get("path")
            .and_then(Value::as_str)
            .or_else(|| object.get("pattern").and_then(Value::as_str))
            .or_else(|| object.get("glob").and_then(Value::as_str))
            .or_else(|| object.get("file_path").and_then(Value::as_str))
            .or_else(|| object.get("file").and_then(Value::as_str))
            .or_else(|| object.values().find_map(Value::as_str))
            .map(|value| basename(value).to_owned()),
    }
}

fn command_subject(object: &serde_json::Map<String, Value>) -> Option<String> {
    let argv = object.get("argv")?.as_array()?;
    let program = argv.first()?.as_str()?;
    let program = basename(program);
    if program.is_empty() {
        return None;
    }
    let subcommand = argv
        .iter()
        .skip(1)
        .filter_map(Value::as_str)
        .find(|token| !token.starts_with('-') && !token.starts_with('+'))
        .map(basename)
        .filter(|token| !token.is_empty());
    Some(match subcommand {
        Some(subcommand) => format!("{program} {subcommand}"),
        None => program.to_owned(),
    })
}

fn edit_subject(object: &serde_json::Map<String, Value>) -> Option<String> {
    let from_edits = object
        .get("edits")
        .and_then(Value::as_array)
        .and_then(|edits| edits.first())
        .and_then(Value::as_object)
        .and_then(|edit| edit.get("path"))
        .and_then(Value::as_str);
    let path = from_edits.or_else(|| object.get("path").and_then(Value::as_str))?;
    let basename = basename(path);
    (!basename.is_empty()).then(|| basename.to_owned())
}

fn basename(token: &str) -> &str {
    let trimmed = token.trim_end_matches('/');
    if trimmed.is_empty() {
        return trimmed;
    }
    trimmed.rsplit('/').next().unwrap_or(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::FunctionCall;

    fn call(name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: "call_1".to_owned(),
            kind: "function".to_owned(),
            function: FunctionCall {
                name: name.to_owned(),
                arguments: arguments.to_owned(),
            },
        }
    }

    #[test]
    fn normalizes_command_program_and_first_subcommand_only() {
        let guard = DoomLoopGuard::new();
        assert_eq!(
            guard.normalize_tool_call(&call(
                "run_command",
                r#"{"argv":["/usr/bin/cargo","test","--all-targets","--","--nocapture"],"timeout_seconds":30}"#
            )),
            "run_command:cargo test"
        );
        assert_eq!(
            guard.normalize_tool_call(&call(
                "run_command",
                r#"{"argv":["git","status","--short"]}"#
            )),
            "run_command:git status"
        );
        assert_eq!(
            guard.normalize_tool_call(&call(
                "run_command",
                r#"{"argv":["cargo","--release","test","--lib"]}"#
            )),
            "run_command:cargo test"
        );
        assert_eq!(
            guard.normalize_tool_call(&call("run_command", r#"{"argv":["/bin/ls","-la"]}"#)),
            "run_command:ls"
        );
    }

    #[test]
    fn normalizes_primary_path_or_pattern_basename_for_file_tools() {
        let guard = DoomLoopGuard::new();
        assert_eq!(
            guard.normalize_tool_call(&call(
                "read_file",
                r#"{"path":"src/deep/lib.rs","start_line":1}"#
            )),
            "read_file:lib.rs"
        );
        assert_eq!(
            guard.normalize_tool_call(&call(
                "write_file",
                r#"{"path":"crates/a/src/lib.rs","content":"secret"}"#
            )),
            "write_file:lib.rs"
        );
        assert_eq!(
            guard.normalize_tool_call(&call(
                "edit_file",
                r#"{"edits":[{"path":"src/a/mod.rs","target":"a","replacement":"b"},{"path":"other.rs","target":"c","replacement":"d"}]}"#
            )),
            "edit_file:mod.rs"
        );
        assert_eq!(
            guard.normalize_tool_call(&call(
                "search_files",
                r#"{"pattern":"BadStruct","path":"src"}"#
            )),
            "search_files:BadStruct"
        );
        assert_eq!(
            guard.normalize_tool_call(&call(
                "list_files",
                r#"{"glob":"src/**/*.rs","max_entries":50}"#
            )),
            "list_files:*.rs"
        );
    }

    #[test]
    fn malformed_argument_json_uses_a_raw_string_fallback_key_without_panicking() {
        let guard = DoomLoopGuard::new();
        let malformed = call("run_command", "{\"argv\":[\"cargo\"");
        let first = guard.normalize_tool_call(&malformed);
        assert_eq!(first, "run_command:raw:{\"argv\":[\"cargo\"");
        assert_eq!(first, guard.normalize_tool_call(&malformed));
        assert_ne!(
            first,
            guard.normalize_tool_call(&call("run_command", "{different malformed"))
        );

        let wrong_shape = call("read_file", "[\"not\",\"an\",\"object\"]");
        assert_eq!(
            guard.normalize_tool_call(&wrong_shape),
            "read_file:raw:[\"not\",\"an\",\"object\"]"
        );

        let missing_primary = call("read_file", r#"{"start_line":1}"#);
        assert_eq!(
            guard.normalize_tool_call(&missing_primary),
            "read_file:raw:{\"start_line\":1}"
        );
    }

    #[test]
    fn nudge_fires_at_exactly_five_repeats_and_only_once_per_key() {
        let mut guard = DoomLoopGuard::new();
        let decisions: Vec<DoomDecision> = (0..5).map(|_| guard.record("key")).collect();
        assert_eq!(
            decisions,
            vec![
                DoomDecision::Continue,
                DoomDecision::Continue,
                DoomDecision::Continue,
                DoomDecision::Continue,
                DoomDecision::Warn,
            ]
        );
        assert_eq!(guard.record("key"), DoomDecision::Continue);
        assert_eq!(guard.record("key"), DoomDecision::Continue);

        // Evict the key from the 10-call window, then repeat it again: the
        // single session warning must not fire a second time.
        for index in 0..WINDOW_SIZE {
            let noise = format!("other-{index}");
            assert_eq!(guard.record(&noise), DoomDecision::Continue);
        }
        for _ in 0..4 {
            assert_eq!(guard.record("key"), DoomDecision::Continue);
        }
        assert_eq!(guard.record("key"), DoomDecision::Continue);
    }

    #[test]
    fn abort_fires_at_exactly_eight_repeats() {
        let mut guard = DoomLoopGuard::new();
        for _ in 0..5 {
            guard.record("key");
        }
        assert_eq!(guard.record("key"), DoomDecision::Continue);
        assert_eq!(guard.record("key"), DoomDecision::Continue);
        assert_eq!(guard.record("key"), DoomDecision::Abort);
    }

    #[test]
    fn repeats_outside_the_last_ten_calls_do_not_count() {
        let mut guard = DoomLoopGuard::new();
        for _ in 0..4 {
            assert_eq!(guard.record("key"), DoomDecision::Continue);
        }
        for index in 0..WINDOW_SIZE {
            let noise = format!("noise-{index}");
            assert_eq!(guard.record(&noise), DoomDecision::Continue);
        }
        for _ in 0..4 {
            assert_eq!(guard.record("key"), DoomDecision::Continue);
        }
        assert_eq!(guard.record("key"), DoomDecision::Warn);
    }

    #[test]
    fn abort_does_not_fire_when_only_seven_repeats_remain_in_window() {
        let mut guard = DoomLoopGuard::new();
        for _ in 0..7 {
            guard.record("key");
        }
        for index in 0..3 {
            guard.record(&format!("noise-{index}"));
        }
        assert_eq!(guard.record("key"), DoomDecision::Continue);
    }
}
