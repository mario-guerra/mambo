//! Shell-free subprocess tool: `run_command`.
//!
//! `run_command` accepts an `argv` array only (never a shell command string),
//! executes the program directly with the canonical workspace root as its
//! working directory, clears the inherited environment and passes only
//! allow-listed safe runtime variables (deny patterns and the verified T1
//! lease-token variable always win), and kills and reaps the child when the
//! effective timeout expires. Combined stdout and stderr is passed through the
//! T1 [`Redactor`] before any head+tail truncation or model visibility.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use globset::GlobBuilder;
use serde_json::{Map, Value, json};

use crate::config::{AgentConfig, DEFAULT_COMMAND_TIMEOUT_SECONDS, LEASE_TOKEN_ENV};
use crate::gateway::{ChatTool, FunctionDefinition};
use crate::redaction::Redactor;
use crate::tools::{
    INVALID_ARGUMENTS_CODE, IO_ERROR_CODE, RUN_COMMAND_ENV_ALLOW, RUN_COMMAND_ENV_DENY_PATTERNS,
    Tool, ToolError, WorkspaceContainment, truncate_head_tail,
};

/// Structured tool-error code for a command that exited non-zero.
pub const COMMAND_FAILED_CODE: &str = "command_failed";
/// Structured tool-error code for a command killed by the timeout.
pub const COMMAND_TIMEOUT_CODE: &str = "command_timeout";

/// Poll interval while waiting for a child process to exit.
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// Chunk size used when draining a child output pipe.
const OUTPUT_CHUNK_BYTES: usize = 8_192;

/// Default and ceiling timeout policy for `run_command`.
///
/// The configured ceiling defaults to [`DEFAULT_COMMAND_TIMEOUT_SECONDS`]. A
/// request may lower the timeout, but a request above the ceiling is clamped
/// to the ceiling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandTimeoutControl {
    ceiling: Duration,
}

impl CommandTimeoutControl {
    /// Build a timeout policy with the given ceiling.
    #[must_use]
    pub fn new(ceiling: Duration) -> Self {
        Self { ceiling }
    }

    /// Build a timeout policy whose ceiling is `ceiling_seconds` seconds.
    #[must_use]
    pub fn from_seconds(ceiling_seconds: u64) -> Self {
        Self {
            ceiling: Duration::from_secs(ceiling_seconds),
        }
    }

    /// Configured timeout ceiling.
    #[must_use]
    pub fn ceiling(&self) -> Duration {
        self.ceiling
    }

    /// Effective timeout for a request, clamped to [`Self::ceiling`].
    ///
    /// A missing request uses the ceiling, so the default timeout is the
    /// configured ceiling (`300` seconds unless configured otherwise).
    #[must_use]
    pub fn effective_timeout(&self, requested_seconds: Option<u64>) -> Duration {
        match requested_seconds {
            Some(seconds) => Duration::from_secs(seconds).min(self.ceiling),
            None => self.ceiling,
        }
    }
}

impl Default for CommandTimeoutControl {
    fn default() -> Self {
        Self::from_seconds(DEFAULT_COMMAND_TIMEOUT_SECONDS)
    }
}

/// Environment filter for `run_command` children.
///
/// The policy is the [`RUN_COMMAND_ENV_ALLOW`] exact allow list with
/// [`RUN_COMMAND_ENV_DENY_PATTERNS`] evaluated case-insensitively; deny wins.
/// The verified T1 lease-token variable is always rejected.
#[derive(Debug, Clone)]
pub struct EnvSanitizer {
    deny: Vec<globset::GlobMatcher>,
}

impl EnvSanitizer {
    /// Build the sanitizer from the fixed allow/deny policy.
    #[must_use]
    pub fn new() -> Self {
        let deny = RUN_COMMAND_ENV_DENY_PATTERNS
            .iter()
            .map(|pattern| {
                GlobBuilder::new(pattern)
                    .case_insensitive(true)
                    .build()
                    .expect("static environment deny pattern is a valid glob")
                    .compile_matcher()
            })
            .collect();
        Self { deny }
    }

    /// Whether `name` may be passed to a child process.
    #[must_use]
    pub fn is_allowed(&self, name: &OsStr) -> bool {
        let Some(name) = name.to_str() else {
            return false;
        };
        if name == LEASE_TOKEN_ENV {
            return false;
        }
        if !RUN_COMMAND_ENV_ALLOW.contains(&name) {
            return false;
        }
        !self.deny.iter().any(|matcher| matcher.is_match(name))
    }

    /// Keep only allowed entries from `environment`.
    #[must_use]
    pub fn sanitize(
        &self,
        environment: &BTreeMap<OsString, OsString>,
    ) -> BTreeMap<OsString, OsString> {
        environment
            .iter()
            .filter(|entry| self.is_allowed(entry.0.as_os_str()))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }
}

impl Default for EnvSanitizer {
    fn default() -> Self {
        Self::new()
    }
}

/// Combined subprocess output with T1 redaction applied.
///
/// Constructing this value redacts every occurrence of the lease token before
/// the output can reach head+tail truncation or the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedCommandOutput {
    content: String,
}

impl RedactedCommandOutput {
    /// Redact `combined` (stdout and stderr already merged) with `redactor`.
    #[must_use]
    pub fn from_combined(combined: &str, redactor: &Redactor) -> Self {
        Self {
            content: redactor.redact(combined),
        }
    }

    /// Redacted output text.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    /// Consume the wrapper and return the redacted output text.
    #[must_use]
    pub fn into_string(self) -> String {
        self.content
    }
}

/// `run_command`: shell-free subprocess execution from the canonical workspace
/// root with a bounded timeout, sanitized environment, and redacted output.
#[derive(Debug, Clone)]
pub struct RunCommandTool {
    containment: WorkspaceContainment,
    timeouts: CommandTimeoutControl,
    redactor: Redactor,
    sanitizer: EnvSanitizer,
    environment: Option<BTreeMap<OsString, OsString>>,
    max_output_bytes: usize,
}

impl RunCommandTool {
    /// Build a `run_command` tool.
    ///
    /// `max_output_bytes` bounds the subprocess output embedded in failure
    /// messages; successful output is bounded by the T2 registry's configured
    /// output cap after redaction.
    #[must_use]
    pub fn new(
        containment: WorkspaceContainment,
        timeouts: CommandTimeoutControl,
        redactor: Redactor,
        max_output_bytes: usize,
    ) -> Self {
        Self {
            containment,
            timeouts,
            redactor,
            sanitizer: EnvSanitizer::new(),
            environment: None,
            max_output_bytes,
        }
    }

    /// Build a `run_command` tool from the resolved T1 configuration.
    pub fn from_config(config: &AgentConfig) -> Result<Self, ToolError> {
        let containment = WorkspaceContainment::new(&config.workspace)?;
        let max_output_bytes = usize::try_from(config.max_tool_output_bytes).unwrap_or(usize::MAX);
        Ok(Self::new(
            containment,
            CommandTimeoutControl::from_seconds(config.command_timeout_seconds),
            Redactor::new(&config.lease_token),
            max_output_bytes,
        ))
    }

    /// Inject the environment source that will be sanitized before it reaches
    /// the child process. Without injection, allow-listed process variables
    /// are read by name.
    #[must_use]
    pub fn with_environment(mut self, environment: BTreeMap<OsString, OsString>) -> Self {
        self.environment = Some(environment);
        self
    }

    fn environment(&self) -> BTreeMap<OsString, OsString> {
        match &self.environment {
            Some(environment) => environment.clone(),
            None => process_environment(),
        }
    }

    fn bound_for_failure(&self, output: &str) -> String {
        truncate_head_tail(output, self.max_output_bytes)
    }
}

impl Tool for RunCommandTool {
    fn name(&self) -> &str {
        "run_command"
    }

    fn schema(&self) -> ChatTool {
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "run_command".to_owned(),
                description: Some(
                    "Execute a program directly from the workspace root using an argv array (no shell), with a bounded timeout and sanitized environment."
                        .to_owned(),
                ),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "argv": {
                            "type": "array",
                            "minItems": 1,
                            "items": {"type": "string"},
                            "description": "Program and arguments executed directly without a shell."
                        },
                        "timeout_seconds": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "Optional timeout in seconds; may lower but not exceed the configured ceiling."
                        }
                    },
                    "required": ["argv"],
                    "additionalProperties": false
                }),
            },
        }
    }

    fn execute(&self, arguments: &Value) -> Result<String, ToolError> {
        let object = arguments.as_object().ok_or_else(|| {
            ToolError::new(
                INVALID_ARGUMENTS_CODE,
                "tool arguments must be a JSON object",
            )
        })?;
        let argv = parse_argv(object)?;
        let requested_timeout = parse_timeout_seconds(object)?;
        let timeout = self.timeouts.effective_timeout(requested_timeout);

        let mut command = Command::new(&argv[0]);
        command.args(&argv[1..]);
        command.current_dir(self.containment.root());
        command.stdin(Stdio::null());
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
        command.env_clear();
        command.envs(self.sanitizer.sanitize(&self.environment()));

        let mut child = command.spawn().map_err(|error| {
            ToolError::new(
                IO_ERROR_CODE,
                format!("command {:?} could not be started: {error}", argv[0]),
            )
        })?;

        let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(ToolError::new(
                IO_ERROR_CODE,
                "command output pipes could not be captured",
            ));
        };

        let combined = Arc::new(Mutex::new(Vec::new()));
        let stdout_reader = spawn_output_reader(stdout, Arc::clone(&combined));
        let stderr_reader = spawn_output_reader(stderr, Arc::clone(&combined));

        let wait_outcome = wait_with_timeout(&mut child, timeout);
        let stdout_result = join_output_reader(stdout_reader);
        let stderr_result = join_output_reader(stderr_reader);

        let outcome = wait_outcome.map_err(|error| {
            ToolError::new(
                IO_ERROR_CODE,
                format!("command {:?} could not be waited on: {error}", argv[0]),
            )
        })?;
        stdout_result.and(stderr_result).map_err(|error| {
            ToolError::new(
                IO_ERROR_CODE,
                format!(
                    "command {:?} output could not be captured: {error}",
                    argv[0]
                ),
            )
        })?;

        let bytes = combined
            .lock()
            .map_err(|_| {
                ToolError::new(
                    IO_ERROR_CODE,
                    "command output buffer was poisoned by a reader failure",
                )
            })?
            .clone();
        let combined_text = String::from_utf8_lossy(&bytes);
        let output =
            RedactedCommandOutput::from_combined(&combined_text, &self.redactor).into_string();

        match outcome {
            WaitOutcome::Exited(status) if status.success() => Ok(output),
            WaitOutcome::Exited(status) => {
                let summary = match status.code() {
                    Some(code) => format!("command exited with code {code}"),
                    None => format!("command terminated without an exit code ({status})"),
                };
                Err(ToolError::new(
                    COMMAND_FAILED_CODE,
                    join_summary(&summary, &self.bound_for_failure(&output)),
                ))
            }
            WaitOutcome::TimedOut => {
                let summary = format!("command timed out after {} seconds", timeout.as_secs());
                Err(ToolError::new(
                    COMMAND_TIMEOUT_CODE,
                    join_summary(&summary, &self.bound_for_failure(&output)),
                ))
            }
        }
    }
}

fn join_summary(summary: &str, output: &str) -> String {
    if output.is_empty() {
        summary.to_owned()
    } else {
        format!("{summary}\n{output}")
    }
}

fn parse_argv(object: &Map<String, Value>) -> Result<Vec<String>, ToolError> {
    let value = object
        .get("argv")
        .ok_or_else(|| ToolError::new(INVALID_ARGUMENTS_CODE, "missing required field 'argv'"))?;
    let Some(items) = value.as_array() else {
        return Err(ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "field 'argv' must be an array of strings; shell command strings are not accepted",
        ));
    };
    if items.is_empty() {
        return Err(ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "field 'argv' must not be empty",
        ));
    }
    let mut argv = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let argument = item.as_str().ok_or_else(|| {
            ToolError::new(
                INVALID_ARGUMENTS_CODE,
                format!("argv[{index}] must be a string"),
            )
        })?;
        if argument.contains('\0') {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                format!("argv[{index}] must not contain a NUL byte"),
            ));
        }
        argv.push(argument.to_owned());
    }
    if argv[0].is_empty() {
        return Err(ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "argv[0] must not be empty",
        ));
    }
    Ok(argv)
}

fn parse_timeout_seconds(object: &Map<String, Value>) -> Result<Option<u64>, ToolError> {
    let Some(value) = object.get("timeout_seconds") else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let seconds = value.as_u64().ok_or_else(|| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "field 'timeout_seconds' must be a positive integer",
        )
    })?;
    if seconds == 0 {
        return Err(ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "field 'timeout_seconds' must be greater than zero",
        ));
    }
    Ok(Some(seconds))
}

/// Read the allow-listed names from the process environment by name.
///
/// `run_command` never enumerates the process environment and never reads
/// credential-like variables at all; the [`EnvSanitizer`] is still applied as
/// defense in depth.
fn process_environment() -> BTreeMap<OsString, OsString> {
    let mut environment = BTreeMap::new();
    for name in RUN_COMMAND_ENV_ALLOW {
        if let Some(value) = std::env::var_os(name) {
            environment.insert(OsString::from(name), value);
        }
    }
    environment
}

enum WaitOutcome {
    Exited(ExitStatus),
    TimedOut,
}

fn wait_with_timeout(child: &mut Child, timeout: Duration) -> io::Result<WaitOutcome> {
    let deadline = Instant::now().checked_add(timeout);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(WaitOutcome::Exited(status)),
            Ok(None) => {}
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        }
        let now = Instant::now();
        if deadline.is_some_and(|deadline| now >= deadline) {
            if let Err(error) = child.kill() {
                if let Ok(Some(status)) = child.try_wait() {
                    return Ok(WaitOutcome::Exited(status));
                }
                let _ = child.wait();
                return Err(error);
            }
            child.wait()?;
            return Ok(WaitOutcome::TimedOut);
        }
        let sleep = match deadline {
            Some(deadline) => deadline
                .saturating_duration_since(now)
                .min(WAIT_POLL_INTERVAL),
            None => WAIT_POLL_INTERVAL,
        };
        if !sleep.is_zero() {
            thread::sleep(sleep);
        }
    }
}

fn spawn_output_reader<R>(
    mut reader: R,
    sink: Arc<Mutex<Vec<u8>>>,
) -> thread::JoinHandle<io::Result<()>>
where
    R: Read + Send + 'static,
{
    thread::spawn(move || {
        let mut buffer = [0_u8; OUTPUT_CHUNK_BYTES];
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            let mut guard = sink
                .lock()
                .map_err(|_| io::Error::other("command output buffer lock was poisoned"))?;
            guard.extend_from_slice(&buffer[..read]);
        }
        Ok(())
    })
}

fn join_output_reader(handle: thread::JoinHandle<io::Result<()>>) -> io::Result<()> {
    handle
        .join()
        .map_err(|_| io::Error::other("command output reader thread panicked"))?
}
