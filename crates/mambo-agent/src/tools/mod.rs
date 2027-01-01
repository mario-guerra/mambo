//! Tool dispatch seam, T2 shared tool core, and the default unavailable-tool
//! stub.
//!
//! T1 ships no coding tools; [`UnavailableToolDispatcher`] answers every tool
//! call with a structured recoverable tool error so the protocol loop can
//! continue without crashing. T2 adds the shared tool core consumed by the
//! six workspace tools: the structured [`ToolResultEnvelope`] failure shape,
//! [`WorkspaceContainment`] path resolution, [`truncate_head_tail`] output
//! capping, and the [`ToolRegistry`] dispatch hook invoked from the T1 turn
//! loop.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::AgentConfig;
use crate::gateway::{ChatTool, ToolCall};

pub mod command;
pub mod file;
pub mod list;
pub mod search;

pub use command::{
    COMMAND_FAILED_CODE, COMMAND_TIMEOUT_CODE, CommandTimeoutControl, EnvSanitizer,
    RedactedCommandOutput, RunCommandTool,
};
pub use file::{
    EditFileTool, NOT_UNIQUE_CODE, RANGE_OUT_OF_BOUNDS_CODE, ReadFileTool, TARGET_NOT_FOUND_CODE,
    WriteFileTool,
};
pub use list::{LIST_FILES_DEFAULT_IGNORES, ListFilesTool};
pub use search::{INVALID_REGEX_CODE, SearchFilesTool};

/// The six T2 tool names, in schema declaration order.
pub const T2_TOOL_NAMES: [&str; 6] = [
    "read_file",
    "edit_file",
    "write_file",
    "search_files",
    "list_files",
    "run_command",
];

/// Structured tool-error code for every workspace-containment rejection.
pub const PATH_OUTSIDE_WORKSPACE_CODE: &str = "path_outside_workspace";
/// Structured tool-error code for malformed tool arguments.
pub const INVALID_ARGUMENTS_CODE: &str = "invalid_arguments";
/// Structured tool-error code for a tool name that is not registered.
pub const UNKNOWN_TOOL_CODE: &str = "unknown_tool";
/// Structured tool-error code for a workspace root that cannot be resolved.
pub const WORKSPACE_INVALID_CODE: &str = "workspace_invalid";
/// Structured tool-error code for a missing file or directory.
pub const NOT_FOUND_CODE: &str = "not_found";
/// Structured tool-error code for an operating-system I/O failure.
pub const IO_ERROR_CODE: &str = "io_error";
/// Structured tool-error code for registering a name outside [`T2_TOOL_NAMES`].
pub const INVALID_TOOL_NAME_CODE: &str = "invalid_tool_name";
/// Structured tool-error code for registering the same tool name twice.
pub const DUPLICATE_TOOL_CODE: &str = "duplicate_tool";

/// Upper bound on a structured tool-error message before serialization.
pub const TOOL_ERROR_MESSAGE_MAX_BYTES: usize = 4096;
/// Number of most recent turns preserved verbatim by compaction.
pub const KEEP_RECENT_TURNS: usize = 2;
/// Maximum lines returned by a single `read_file` call.
pub const READ_FILE_MAX_LINES: usize = 2000;
/// Maximum matches returned by a single `search_files` call.
pub const SEARCH_FILES_MAX_MATCHES: usize = 200;
/// Maximum bytes per matched line returned by `search_files`.
pub const SEARCH_FILES_MAX_LINE_BYTES: usize = 512;
/// Maximum entries returned by a single `list_files` call.
pub const LIST_FILES_MAX_ENTRIES: usize = 500;

/// Exact environment variable names passed to `run_command` children.
pub const RUN_COMMAND_ENV_ALLOW: [&str; 17] = [
    "PATH",
    "HOME",
    "TMPDIR",
    "TMP",
    "TEMP",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "USER",
    "LOGNAME",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "RUSTUP_TOOLCHAIN",
    "CARGO_NET_OFFLINE",
    "XDG_CACHE_HOME",
    "XDG_CONFIG_HOME",
];

/// Case-insensitive deny patterns for `run_command` environment names; deny
/// always wins over [`RUN_COMMAND_ENV_ALLOW`].
pub const RUN_COMMAND_ENV_DENY_PATTERNS: [&str; 14] = [
    "MAMBO_*",
    "*TOKEN*",
    "*SECRET*",
    "*PASSWORD*",
    "*PASSWD*",
    "*API_KEY*",
    "*PRIVATE_KEY*",
    "*CREDENTIAL*",
    "AWS_*",
    "OPENAI_*",
    "ANTHROPIC_*",
    "OPENROUTER_*",
    "GITHUB_*",
    "GH_*",
];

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

/// Structured T2 tool failure: a stable code plus a human-readable message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolError {
    /// Stable machine-readable error code (for example
    /// `path_outside_workspace`).
    pub code: String,
    /// Human-readable explanation returned to the model.
    pub message: String,
}

impl ToolError {
    /// Build a structured tool error.
    #[must_use]
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Structured ok/error content type for T2 tool results.
///
/// A failure serializes exactly as
/// `{"ok":false,"error":{"code":"...","message":"..."}}`; a success serializes
/// as `{"ok":true,"content":"..."}`. Absent fields are omitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolResultEnvelope {
    /// Whether the tool succeeded.
    pub ok: bool,
    /// Result content on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    /// Structured failure on error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolError>,
}

impl ToolResultEnvelope {
    /// Build a successful envelope carrying `content`.
    #[must_use]
    pub fn success(content: impl Into<String>) -> Self {
        Self {
            ok: true,
            content: Some(content.into()),
            error: None,
        }
    }

    /// Build a failure envelope carrying `code` and `message`.
    #[must_use]
    pub fn failure(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            ok: false,
            content: None,
            error: Some(ToolError::new(code, message)),
        }
    }

    /// Serialize this envelope to one compact JSON string.
    #[must_use]
    pub fn to_json_string(&self) -> String {
        serde_json::to_string(self).expect("serializing a tool result envelope cannot fail")
    }
}

/// Cap `text` at `max_bytes`, preserving head and tail with an exact
/// `[truncated N bytes]` marker where `N` is the number of omitted bytes.
///
/// The returned string never exceeds `max_bytes` whenever the marker fits
/// (`max_bytes >= len("[truncated <text.len()> bytes]")`). Head and tail
/// boundaries are adjusted to UTF-8 character boundaries. For degenerate
/// limits too small to carry a marker, the result is the longest UTF-8
/// prefix that fits in `max_bytes`.
#[must_use]
pub fn truncate_head_tail(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    if max_bytes == 0 {
        return String::new();
    }
    // Upper bound on the marker length: omitted <= text.len(), so the digit
    // count cannot exceed that of `text.len()`.
    let max_marker = format!("[truncated {} bytes]", text.len());
    if max_marker.len() > max_bytes {
        return utf8_prefix(text, max_bytes).to_owned();
    }
    let budget = max_bytes - max_marker.len();
    let (head, tail) = split_head_tail(text, budget);
    let omitted = text.len() - (head.len() + tail.len());
    let marker = format!("[truncated {omitted} bytes]");
    let mut result = String::with_capacity(head.len() + marker.len() + tail.len());
    result.push_str(head);
    result.push_str(&marker);
    result.push_str(tail);
    result
}

/// Longest UTF-8 prefix of `text` whose byte length is at most `max_bytes`.
fn utf8_prefix(text: &str, max_bytes: usize) -> &str {
    let mut end = max_bytes.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Split `text` into a head prefix and a tail suffix whose combined byte
/// length is at most `budget`, without splitting a UTF-8 code point.
fn split_head_tail(text: &str, budget: usize) -> (&str, &str) {
    let head_budget = budget / 2;
    let tail_budget = budget - head_budget;
    let mut head_end = head_budget.min(text.len());
    while head_end > 0 && !text.is_char_boundary(head_end) {
        head_end -= 1;
    }
    let mut tail_start = text.len() - tail_budget.min(text.len());
    while tail_start < text.len() && !text.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if tail_start < head_end {
        tail_start = head_end;
    }
    (&text[..head_end], &text[tail_start..])
}

/// Compile a `list_files` glob filter against the `globset` crate.
///
/// Malformed patterns are a recoverable caller error and return a structured
/// `invalid_arguments` tool error rather than panicking.
pub fn compile_glob_matcher(pattern: &str) -> Result<globset::GlobMatcher, ToolError> {
    let glob = globset::Glob::new(pattern).map_err(|error| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("invalid glob pattern {pattern:?}: {error}"),
        )
    })?;
    Ok(glob.compile_matcher())
}

/// Canonical workspace root plus fail-closed path resolution for existing
/// and create paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceContainment {
    root: PathBuf,
}

impl WorkspaceContainment {
    /// Canonicalize `workspace_root` and build a containment resolver.
    pub fn new(workspace_root: &Path) -> Result<Self, ToolError> {
        if workspace_root.as_os_str().is_empty() {
            return Err(ToolError::new(
                WORKSPACE_INVALID_CODE,
                "workspace root must not be empty",
            ));
        }
        let canonical = std::fs::canonicalize(workspace_root).map_err(|error| {
            ToolError::new(
                WORKSPACE_INVALID_CODE,
                format!(
                    "workspace root {} cannot be resolved: {error}",
                    workspace_root.display()
                ),
            )
        })?;
        if !canonical.is_dir() {
            return Err(ToolError::new(
                WORKSPACE_INVALID_CODE,
                format!(
                    "workspace root {} is not a directory",
                    workspace_root.display()
                ),
            ));
        }
        Ok(Self { root: canonical })
    }

    /// The canonical workspace root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a path that is expected to exist.
    ///
    /// Returns the canonical target path inside the workspace root. `..`
    /// escapes, absolute outside paths, symlink escapes, and dangling
    /// symlinks fail closed with [`PATH_OUTSIDE_WORKSPACE_CODE`]; a missing
    /// non-symlink path fails with [`NOT_FOUND_CODE`].
    pub fn resolve_existing(&self, candidate: &Path) -> Result<PathBuf, ToolError> {
        let lexical = self.normalize_lexically(candidate)?;
        let relative = lexical
            .strip_prefix(&self.root)
            .map_err(|_| outside_workspace(candidate))?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(part) = component else {
                return Err(outside_workspace(candidate));
            };
            let next = current.join(part);
            match std::fs::symlink_metadata(&next) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        current = self.resolve_symlink(&next, candidate)?;
                    } else {
                        current = next;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(ToolError::new(
                        NOT_FOUND_CODE,
                        format!("path {} does not exist", candidate.display()),
                    ));
                }
                Err(error) => return Err(io_error(candidate, &error)),
            }
        }
        let canonical = std::fs::canonicalize(&current).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                outside_workspace(candidate)
            } else {
                io_error(candidate, &error)
            }
        })?;
        if canonical.starts_with(&self.root) {
            Ok(canonical)
        } else {
            Err(outside_workspace(candidate))
        }
    }

    /// Resolve a path that may be created (its final component may not exist
    /// yet).
    ///
    /// Existing components are resolved from the root, following symlinks and
    /// rejecting any that escape the workspace or dangle. Missing components
    /// are appended lexically to the deepest resolved ancestor.
    pub fn resolve_for_create(&self, candidate: &Path) -> Result<PathBuf, ToolError> {
        let lexical = self.normalize_lexically(candidate)?;
        let relative = lexical
            .strip_prefix(&self.root)
            .map_err(|_| outside_workspace(candidate))?;
        let parts: Vec<&std::ffi::OsStr> = relative
            .components()
            .filter_map(|component| match component {
                Component::Normal(part) => Some(part),
                _ => None,
            })
            .collect();
        let mut current = self.root.clone();
        for (index, part) in parts.iter().enumerate() {
            let next = current.join(part);
            match std::fs::symlink_metadata(&next) {
                Ok(metadata) => {
                    if metadata.file_type().is_symlink() {
                        current = self.resolve_symlink(&next, candidate)?;
                    } else {
                        current = next;
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    for remaining in &parts[index..] {
                        current.push(remaining);
                    }
                    if current.starts_with(&self.root) {
                        return Ok(current);
                    }
                    return Err(outside_workspace(candidate));
                }
                Err(error) => return Err(io_error(candidate, &error)),
            }
        }
        Ok(current)
    }

    /// Lexically normalize `candidate` against the canonical root.
    fn normalize_lexically(&self, candidate: &Path) -> Result<PathBuf, ToolError> {
        if candidate.as_os_str().is_empty() {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                "path must not be empty",
            ));
        }
        if candidate.to_string_lossy().contains('\0') {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                "path must not contain a NUL byte",
            ));
        }
        let raw = if candidate.is_absolute() {
            candidate.to_path_buf()
        } else {
            self.root.join(candidate)
        };
        let mut normalized = PathBuf::new();
        for component in raw.components() {
            match component {
                Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
                Component::RootDir => normalized.push(Component::RootDir.as_os_str()),
                Component::CurDir => {}
                Component::ParentDir => {
                    if !normalized.pop() {
                        return Err(outside_workspace(candidate));
                    }
                }
                Component::Normal(part) => normalized.push(part),
            }
        }
        if normalized.starts_with(&self.root) {
            Ok(normalized)
        } else {
            Err(outside_workspace(candidate))
        }
    }

    /// Follow a symlink component, rejecting escapes and dangling targets.
    fn resolve_symlink(&self, link: &Path, candidate: &Path) -> Result<PathBuf, ToolError> {
        match std::fs::canonicalize(link) {
            Ok(target) if target.starts_with(&self.root) => Ok(target),
            Ok(_) => Err(outside_workspace(candidate)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Err(outside_workspace(candidate))
            }
            Err(error) => Err(io_error(candidate, &error)),
        }
    }
}

fn outside_workspace(candidate: &Path) -> ToolError {
    ToolError::new(
        PATH_OUTSIDE_WORKSPACE_CODE,
        format!("path {} is outside the workspace root", candidate.display()),
    )
}

pub(crate) fn io_error(candidate: &Path, error: &std::io::Error) -> ToolError {
    ToolError::new(
        IO_ERROR_CODE,
        format!(
            "path {} could not be resolved: {error}",
            candidate.display()
        ),
    )
}

/// One T2 coding tool registered in a [`ToolRegistry`].
pub trait Tool: Send + Sync {
    /// Canonical tool name, one of [`T2_TOOL_NAMES`].
    fn name(&self) -> &str;

    /// OpenAI-style function schema advertised in the prompt prefix.
    fn schema(&self) -> ChatTool;

    /// Execute parsed JSON arguments, returning content on success or a
    /// structured [`ToolError`] failure.
    fn execute(&self, arguments: &Value) -> Result<String, ToolError>;
}

/// T2 tool registry and dispatch hook implementing the T1 [`ToolDispatcher`]
/// seam for the six tool names.
pub struct ToolRegistry {
    max_output_bytes: usize,
    tools: BTreeMap<String, Box<dyn Tool>>,
}

impl ToolRegistry {
    /// Build an empty registry capping every tool result at
    /// `max_output_bytes` bytes.
    #[must_use]
    pub fn new(max_output_bytes: u64) -> Self {
        Self {
            max_output_bytes: usize::try_from(max_output_bytes).unwrap_or(usize::MAX),
            tools: BTreeMap::new(),
        }
    }

    /// Build an empty registry using the T1 `--max-tool-output-bytes` cap.
    #[must_use]
    pub fn from_config(config: &AgentConfig) -> Self {
        Self::new(config.max_tool_output_bytes)
    }

    /// Configured maximum tool-result byte cap.
    #[must_use]
    pub fn max_output_bytes(&self) -> usize {
        self.max_output_bytes
    }

    /// Register one of the six T2 tools.
    pub fn register(&mut self, tool: Box<dyn Tool>) -> Result<(), ToolError> {
        let name = tool.name().to_owned();
        if !T2_TOOL_NAMES.contains(&name.as_str()) {
            return Err(ToolError::new(
                INVALID_TOOL_NAME_CODE,
                format!("tool name '{name}' is not a T2 tool"),
            ));
        }
        if self.tools.contains_key(&name) {
            return Err(ToolError::new(
                DUPLICATE_TOOL_CODE,
                format!("tool name '{name}' is already registered"),
            ));
        }
        self.tools.insert(name, tool);
        Ok(())
    }

    /// Whether `name` is registered.
    #[must_use]
    pub fn is_registered(&self, name: &str) -> bool {
        self.tools.contains_key(name)
    }

    /// Registered tool schemas in deterministic name order.
    #[must_use]
    pub fn schemas(&self) -> Vec<ChatTool> {
        self.tools.values().map(|tool| tool.schema()).collect()
    }

    /// Wrap a structured failure as a capped `ToolResultPayload`.
    ///
    /// The error message is bounded until the serialized envelope fits the
    /// configured cap, so all failures keep the exact structured JSON shape
    /// whenever the cap can hold the envelope at all.
    fn failure_payload(&self, call_id: &str, error: ToolError) -> ToolResultPayload {
        let cap = self.max_output_bytes;
        let mut message_limit = cap.min(TOOL_ERROR_MESSAGE_MAX_BYTES);
        loop {
            let bounded = truncate_head_tail(&error.message, message_limit);
            let message_truncated = bounded != error.message;
            let serialized =
                ToolResultEnvelope::failure(error.code.clone(), bounded).to_json_string();
            if serialized.len() <= cap {
                return ToolResultPayload::new(
                    call_id.to_owned(),
                    false,
                    serialized,
                    message_truncated,
                );
            }
            if message_limit == 0 {
                let content = truncate_head_tail(&serialized, cap);
                let truncated = content.len() != serialized.len();
                return ToolResultPayload::new(call_id.to_owned(), false, content, truncated);
            }
            let overflow = serialized.len() - cap;
            message_limit = message_limit.saturating_sub(overflow.max(1));
        }
    }
}

impl ToolDispatcher for ToolRegistry {
    fn dispatch(&mut self, call: &ToolCall) -> ToolResultPayload {
        let tool_name = call.function.name.as_str();
        let Some(tool) = self.tools.get(tool_name) else {
            return self.failure_payload(
                &call.id,
                ToolError::new(
                    UNKNOWN_TOOL_CODE,
                    format!("tool '{tool_name}' is not registered"),
                ),
            );
        };
        let arguments = match parse_tool_arguments(&call.function.arguments) {
            Ok(arguments) => arguments,
            Err(error) => return self.failure_payload(&call.id, error),
        };
        match tool.execute(&arguments) {
            Ok(content) => {
                let capped = truncate_head_tail(&content, self.max_output_bytes);
                let truncated = capped.len() != content.len();
                ToolResultPayload::new(call.id.clone(), true, capped, truncated)
            }
            Err(error) => self.failure_payload(&call.id, error),
        }
    }
}

/// Parse model-emitted tool arguments as a JSON object.
fn parse_tool_arguments(raw: &str) -> Result<Value, ToolError> {
    let value: Value = serde_json::from_str(raw).map_err(|error| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("tool arguments are not valid JSON: {error}"),
        )
    })?;
    if value.is_object() {
        Ok(value)
    } else {
        Err(ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "tool arguments must be a JSON object",
        ))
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

    #[test]
    fn tool_result_envelope_failure_serializes_exactly() {
        let envelope = ToolResultEnvelope::failure(PATH_OUTSIDE_WORKSPACE_CODE, "escaped");
        assert_eq!(
            envelope.to_json_string(),
            r#"{"ok":false,"error":{"code":"path_outside_workspace","message":"escaped"}}"#
        );
        let success = ToolResultEnvelope::success("done");
        assert_eq!(success.to_json_string(), r#"{"ok":true,"content":"done"}"#);
    }

    #[test]
    fn truncate_head_tail_keeps_head_and_tail_within_the_cap() {
        let text = format!("HEAD{}TAIL", "x".repeat(200));
        let truncated = truncate_head_tail(&text, 60);
        assert!(truncated.len() <= 60, "len {}", truncated.len());
        assert!(truncated.starts_with("HEAD"));
        assert!(truncated.ends_with("TAIL"));
        assert!(truncated.contains("[truncated "));
        assert!(truncated.contains(" bytes]"));
        assert_eq!(truncate_head_tail("short", 10), "short");
    }

    #[test]
    fn workspace_containment_rejects_dot_dot_escape() {
        let root = std::env::temp_dir().join(format!(
            "mambo-tool-core-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("temp root");
        let containment = WorkspaceContainment::new(&root).expect("containment");
        let error = containment
            .resolve_for_create(Path::new("../escape.txt"))
            .expect_err("dot-dot escape rejected");
        assert_eq!(error.code, PATH_OUTSIDE_WORKSPACE_CODE);
        let _ = std::fs::remove_dir_all(&root);
    }
}
