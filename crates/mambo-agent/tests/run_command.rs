//! Integration tests for the shell-free `run_command` tool: argv validation,
//! canonical workspace cwd, environment sanitization, timeout behavior,
//! redaction-before-truncation, and non-zero-exit results, exercised through
//! the public `Tool` and `ToolRegistry` seams.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use reqwest::header::HeaderValue;
use serde_json::{Value, json};

use mambo_agent::config::{
    AgentConfig, DEFAULT_COMMAND_TIMEOUT_SECONDS, LEASE_TOKEN_ENV, Secret, StageHeaders,
};
use mambo_agent::gateway::{FunctionCall, ToolCall};
use mambo_agent::redaction::Redactor;
use mambo_agent::tools::{
    COMMAND_FAILED_CODE, COMMAND_TIMEOUT_CODE, CommandTimeoutControl, EnvSanitizer,
    INVALID_ARGUMENTS_CODE, IO_ERROR_CODE, RUN_COMMAND_ENV_ALLOW, RedactedCommandOutput,
    RunCommandTool, Tool, ToolDispatcher, ToolRegistry, ToolResultPayload, WorkspaceContainment,
};

const TEST_TOKEN: &str = "test-placeholder";
const TRUNCATION_TOKEN: &str = "Zq7UniqueCommandSecretXy9";
static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let mut root = std::env::temp_dir();
        root.push(format!(
            "mambo-run-command-{label}-{}-{id}",
            std::process::id()
        ));
        if root.exists() {
            let _ = std::fs::remove_dir_all(&root);
        }
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let root = std::fs::canonicalize(&root).expect("canonical temp workspace");
        Self { root }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.path(relative)).expect("read fixture file")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn env_map(pairs: &[(&str, &str)]) -> BTreeMap<OsString, OsString> {
    pairs
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

fn base_env() -> BTreeMap<OsString, OsString> {
    env_map(&[
        ("PATH", "/usr/local/bin:/usr/bin:/bin"),
        ("HOME", "/tmp"),
        ("LANG", "C.UTF-8"),
        ("CARGO_HOME", "/tmp/mambo-test-cargo-home"),
    ])
}

fn tool_for(
    workspace: &TempWorkspace,
    timeout_seconds: u64,
    max_output_bytes: usize,
    environment: BTreeMap<OsString, OsString>,
) -> RunCommandTool {
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    RunCommandTool::new(
        containment,
        CommandTimeoutControl::from_seconds(timeout_seconds),
        Redactor::new(&Secret::new(TEST_TOKEN).expect("valid test secret")),
        max_output_bytes,
    )
    .with_environment(environment)
}

fn registry_with(
    workspace: &TempWorkspace,
    timeout_seconds: u64,
    max_output_bytes: u64,
) -> ToolRegistry {
    let mut registry = ToolRegistry::new(max_output_bytes);
    let tool = tool_for(
        workspace,
        timeout_seconds,
        usize::try_from(max_output_bytes).unwrap_or(usize::MAX),
        base_env(),
    );
    registry
        .register(Box::new(tool))
        .expect("register run_command");
    registry
}

fn dispatch(registry: &mut ToolRegistry, arguments: Value) -> ToolResultPayload {
    let call = ToolCall {
        id: "call_1".to_owned(),
        kind: "function".to_owned(),
        function: FunctionCall {
            name: "run_command".to_owned(),
            arguments: arguments.to_string(),
        },
    };
    registry.dispatch(&call)
}

fn expect_ok(registry: &mut ToolRegistry, arguments: Value) -> String {
    let payload = dispatch(registry, arguments);
    assert!(
        payload.ok,
        "expected success from run_command, got {}",
        payload.content
    );
    assert_eq!(payload.bytes, payload.content.len() as u64);
    payload.content
}

fn expect_failure(
    registry: &mut ToolRegistry,
    arguments: Value,
) -> (ToolResultPayload, String, String) {
    let payload = dispatch(registry, arguments);
    assert!(
        !payload.ok,
        "expected failure envelope from run_command, got success: {}",
        payload.content
    );
    assert_eq!(payload.bytes, payload.content.len() as u64);
    let parsed: Value = serde_json::from_str(&payload.content).expect("failure envelope is JSON");
    assert_eq!(parsed["ok"], false);
    let code = parsed["error"]["code"]
        .as_str()
        .expect("error code string")
        .to_owned();
    let message = parsed["error"]["message"]
        .as_str()
        .expect("error message string")
        .to_owned();
    (payload, code, message)
}

fn expect_error_code(registry: &mut ToolRegistry, arguments: Value, expected: &str) -> String {
    let (_, code, message) = expect_failure(registry, arguments);
    assert_eq!(
        code, expected,
        "unexpected error envelope message: {message}"
    );
    message
}

#[test]
fn run_command_schema_registers_with_the_argv_and_timeout_contract() {
    let workspace = TempWorkspace::new("schema");
    let mut registry = registry_with(&workspace, 10, 16_384);

    let schemas = registry.schemas();
    let schema = schemas
        .iter()
        .find(|schema| schema.function.name == "run_command")
        .expect("run_command schema registered");
    assert_eq!(schema.kind, "function");
    let parameters = &schema.function.parameters;
    assert_eq!(parameters["type"], "object");
    assert_eq!(parameters["properties"]["argv"]["type"], "array");
    assert_eq!(parameters["properties"]["argv"]["items"]["type"], "string");
    assert_eq!(
        parameters["properties"]["timeout_seconds"]["type"],
        "integer"
    );
    assert_eq!(parameters["required"], json!(["argv"]));

    let output = expect_ok(&mut registry, json!({"argv": ["/bin/echo", "schema-ok"]}));
    assert_eq!(output.trim(), "schema-ok");
}

#[test]
fn run_command_rejects_string_empty_and_nul_argv_with_invalid_arguments() {
    let workspace = TempWorkspace::new("invalid-argv");
    let mut registry = registry_with(&workspace, 10, 16_384);

    let cases = [
        ("string argv", json!({"argv": "echo hi"})),
        ("missing argv", json!({})),
        ("object argv", json!({"argv": {"0": "/bin/echo"}})),
        ("empty argv", json!({"argv": []})),
        ("non-string element", json!({"argv": ["/bin/echo", 7]})),
        ("nul in argument", json!({"argv": ["/bin/echo", "a\0b"]})),
        ("nul in program", json!({"argv": ["/bin/ec\0ho", "x"]})),
        ("empty program", json!({"argv": [""]})),
    ];
    for (label, arguments) in cases {
        let message = expect_error_code(&mut registry, arguments, INVALID_ARGUMENTS_CODE);
        assert!(
            message.to_lowercase().contains("argv"),
            "{label}: message should name argv, got {message:?}"
        );
    }

    for arguments in [
        json!({"argv": ["/bin/echo", "x"], "timeout_seconds": 0}),
        json!({"argv": ["/bin/echo", "x"], "timeout_seconds": -1}),
        json!({"argv": ["/bin/echo", "x"], "timeout_seconds": 1.5}),
        json!({"argv": ["/bin/echo", "x"], "timeout_seconds": "5"}),
    ] {
        let message = expect_error_code(&mut registry, arguments, INVALID_ARGUMENTS_CODE);
        assert!(
            message.contains("timeout_seconds"),
            "message should name timeout_seconds, got {message:?}"
        );
    }
}

#[test]
fn run_command_executes_shell_free_from_the_canonical_workspace_root() {
    let workspace = TempWorkspace::new("cwd");
    let mut registry = registry_with(&workspace, 10, 16_384);

    // A shell would interpret `;` and run `touch`; shell-free argv keeps the
    // metacharacters as literal echo arguments.
    let literal = expect_ok(
        &mut registry,
        json!({"argv": ["/bin/echo", "alpha;", "touch", "shell-proof-marker"]}),
    );
    assert_eq!(literal.trim(), "alpha; touch shell-proof-marker");
    assert!(
        !workspace.path("shell-proof-marker").exists(),
        "shell metacharacters must not be interpreted"
    );

    let cwd = expect_ok(&mut registry, json!({"argv": ["/bin/sh", "-c", "pwd -P"]}));
    assert_eq!(cwd.trim(), workspace.root().to_string_lossy());

    let _ = expect_ok(
        &mut registry,
        json!({"argv": ["/bin/sh", "-c", "printf created > cwd-marker.txt"]}),
    );
    assert!(workspace.path("cwd-marker.txt").exists());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let alias = workspace.root().with_file_name(format!(
            "{}-alias-{}",
            workspace
                .root()
                .file_name()
                .expect("workspace directory name")
                .to_string_lossy(),
            NEXT_TEMP.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_file(&alias);
        symlink(workspace.root(), &alias).expect("workspace alias symlink");
        let containment = WorkspaceContainment::new(&alias).expect("alias containment");
        assert_eq!(containment.root(), workspace.root());
        let tool = RunCommandTool::new(
            containment,
            CommandTimeoutControl::from_seconds(10),
            Redactor::new(&Secret::new(TEST_TOKEN).expect("valid test secret")),
            16_384,
        )
        .with_environment(base_env());
        let output = tool
            .execute(&json!({"argv": ["/bin/sh", "-c", "pwd -P"]}))
            .expect("pwd through alias containment");
        assert_eq!(output.trim(), workspace.root().to_string_lossy());
        let _ = std::fs::remove_file(&alias);
    }
}

#[test]
fn env_sanitizer_keeps_only_allow_listed_variables_and_rejects_credentials() {
    let sanitizer = EnvSanitizer::new();
    let mut environment = BTreeMap::new();
    for name in RUN_COMMAND_ENV_ALLOW {
        environment.insert(OsString::from(name), OsString::from(format!("safe-{name}")));
    }
    let denied = [
        (LEASE_TOKEN_ENV, "test-placeholder"),
        ("MAMBO_GATEWAY_BASE_URL", "http://127.0.0.1:1"),
        ("GITHUB_TOKEN", "fake"),
        ("GH_TOKEN", "fake"),
        ("AWS_ACCESS_KEY_ID", "fake"),
        ("AWS_SECRET_ACCESS_KEY", "fake"),
        ("OPENAI_API_KEY", "fake"),
        ("ANTHROPIC_API_KEY", "fake"),
        ("OPENROUTER_API_KEY", "fake"),
        ("DB_PASSWORD", "fake"),
        ("DB_PASSWD", "fake"),
        ("MY_API_KEY", "fake"),
        ("CLIENT_SECRET", "fake"),
        ("PRIVATE_KEY", "fake"),
        ("CREDENTIAL_FILE", "fake"),
        ("github_token", "fake"),
        ("Path", "/bin"),
        ("UNLISTED_VARIABLE", "fake"),
    ];
    for (name, value) in denied {
        environment.insert(OsString::from(name), OsString::from(value));
    }

    let sanitized = sanitizer.sanitize(&environment);
    assert_eq!(sanitized.len(), RUN_COMMAND_ENV_ALLOW.len());
    for name in RUN_COMMAND_ENV_ALLOW {
        let expected = format!("safe-{name}");
        assert_eq!(
            sanitized
                .get(OsStr::new(name))
                .and_then(|value| value.to_str()),
            Some(expected.as_str()),
            "allow-listed variable {name} must be preserved"
        );
        assert!(sanitizer.is_allowed(OsStr::new(name)));
    }
    for (name, _) in denied {
        assert!(
            !sanitized.contains_key(OsStr::new(name)),
            "variable {name} must be excluded"
        );
        assert!(
            !sanitizer.is_allowed(OsStr::new(name)),
            "variable {name} must be rejected"
        );
    }
    assert!(!sanitizer.is_allowed(OsStr::new("path")));
}

#[test]
fn run_command_child_environment_excludes_credentials_and_preserves_safe_variables() {
    let workspace = TempWorkspace::new("env");
    let environment = env_map(&[
        ("PATH", "/usr/local/bin:/usr/bin:/bin"),
        ("HOME", "/tmp"),
        ("CARGO_HOME", "/tmp/cargo-home"),
        ("LANG", "C.UTF-8"),
        (LEASE_TOKEN_ENV, "test-placeholder"),
        ("MAMBO_GATEWAY_BASE_URL", "http://127.0.0.1:1"),
        ("GITHUB_TOKEN", "ghp_fake_token_value"),
        ("AWS_SECRET_ACCESS_KEY", "aws_fake_secret_value"),
        ("OPENAI_API_KEY", "sk-fake-provider-key"),
        ("DB_PASSWORD", "fake-password-value"),
        ("ARBITRARY_UNLISTED", "must-not-reach-child"),
    ]);
    let mut registry = ToolRegistry::new(16_384);
    registry
        .register(Box::new(tool_for(&workspace, 10, 16_384, environment)))
        .expect("register run_command");

    let output = expect_ok(&mut registry, json!({"argv": ["/usr/bin/env"]}));
    let mut names = BTreeSet::new();
    let mut values = BTreeMap::new();
    for line in output.lines() {
        if let Some((name, value)) = line.split_once('=') {
            names.insert(name.to_owned());
            values.insert(name.to_owned(), value.to_owned());
        }
    }
    let expected: BTreeSet<String> = ["PATH", "HOME", "CARGO_HOME", "LANG"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(names, expected);
    assert_eq!(values["PATH"], "/usr/local/bin:/usr/bin:/bin");
    assert_eq!(values["HOME"], "/tmp");
    assert_eq!(values["CARGO_HOME"], "/tmp/cargo-home");
    assert_eq!(values["LANG"], "C.UTF-8");
    for forbidden in [
        "test-placeholder",
        "ghp_fake_token_value",
        "aws_fake_secret_value",
        "sk-fake-provider-key",
        "fake-password-value",
        "must-not-reach-child",
        "MAMBO_",
        LEASE_TOKEN_ENV,
    ] {
        assert!(
            !output.contains(forbidden),
            "child environment leaked {forbidden:?}: {output}"
        );
    }

    let probe = expect_ok(
        &mut registry,
        json!({
            "argv": [
                "/bin/sh",
                "-c",
                "printf '%s|%s' \"${MAMBO_STAGE_TOKEN:-missing}\" \"${GITHUB_TOKEN:-missing}\""
            ]
        }),
    );
    assert_eq!(probe, "missing|missing");
}

#[test]
fn command_timeout_control_defaults_to_300_seconds_and_clamps_requests() {
    let control = CommandTimeoutControl::default();
    assert_eq!(DEFAULT_COMMAND_TIMEOUT_SECONDS, 300);
    assert_eq!(control.ceiling(), Duration::from_secs(300));
    assert_eq!(control.effective_timeout(None), Duration::from_secs(300));
    assert_eq!(control.effective_timeout(Some(30)), Duration::from_secs(30));
    assert_eq!(
        control.effective_timeout(Some(900)),
        Duration::from_secs(300)
    );

    let configured = CommandTimeoutControl::from_seconds(5);
    assert_eq!(configured.ceiling(), Duration::from_secs(5));
    assert_eq!(configured.effective_timeout(None), Duration::from_secs(5));
    assert_eq!(
        configured.effective_timeout(Some(2)),
        Duration::from_secs(2)
    );
    assert_eq!(
        configured.effective_timeout(Some(60)),
        Duration::from_secs(5)
    );
}

#[test]
fn run_command_timeout_kills_and_reaps_the_child_process() {
    let workspace = TempWorkspace::new("timeout-kill");
    let mut registry = registry_with(&workspace, 10, 16_384);
    let started = Instant::now();
    let (payload, code, message) = expect_failure(
        &mut registry,
        json!({
            "argv": [
                "/bin/sh",
                "-c",
                "printf before-timeout; echo $$ > child.pid; exec /bin/sleep 30"
            ],
            "timeout_seconds": 1
        }),
    );
    let elapsed = started.elapsed();
    assert_eq!(code, COMMAND_TIMEOUT_CODE);
    assert!(
        message.contains("timed out"),
        "message should explain timeout: {message}"
    );
    assert!(
        message.contains("before-timeout"),
        "timeout failure should retain bounded partial output: {message}"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "requested 1s timeout should fire promptly, took {elapsed:?}"
    );
    assert!(
        !payload.ok,
        "timeout must be returned as a failure envelope"
    );

    let pid: u32 = workspace
        .read("child.pid")
        .trim()
        .parse()
        .expect("child pid integer");
    assert!(pid > 0, "child pid must be positive");
    #[cfg(target_os = "linux")]
    {
        let proc_path = format!("/proc/{pid}");
        let mut reaped = false;
        for _ in 0..200 {
            if !Path::new(&proc_path).exists() {
                reaped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            reaped,
            "timed-out child pid {pid} still retained in /proc after kill+wait"
        );
    }
}

#[test]
fn run_command_request_cannot_exceed_the_configured_timeout_ceiling() {
    let workspace = TempWorkspace::new("timeout-ceiling");
    let mut registry = registry_with(&workspace, 1, 16_384);
    let started = Instant::now();
    let (_, code, message) = expect_failure(
        &mut registry,
        json!({
            "argv": ["/bin/sh", "-c", "exec /bin/sleep 20"],
            "timeout_seconds": 30
        }),
    );
    let elapsed = started.elapsed();
    assert_eq!(code, COMMAND_TIMEOUT_CODE);
    assert!(message.contains("timed out"), "message: {message}");
    assert!(
        elapsed < Duration::from_secs(5),
        "ceiling of 1s must override a 30s request, took {elapsed:?}"
    );
}

#[test]
fn redacted_command_output_redacts_combined_streams() {
    let redactor = Redactor::new(&Secret::new(TRUNCATION_TOKEN).expect("valid test secret"));
    let combined = format!("stdout {TRUNCATION_TOKEN} stderr");
    let output = RedactedCommandOutput::from_combined(&combined, &redactor);
    assert_eq!(output.content(), "stdout [REDACTED] stderr");
    let content = output.into_string();
    assert!(!content.contains(TRUNCATION_TOKEN));
    assert!(content.contains("[REDACTED]"));
}

#[test]
fn run_command_combines_stdout_and_stderr_and_redacts_both() {
    let workspace = TempWorkspace::new("redact-streams");
    let mut registry = registry_with(&workspace, 10, 16_384);
    let output = expect_ok(
        &mut registry,
        json!({
            "argv": [
                "/bin/sh",
                "-c",
                "printf 'stdout-line '; printf '%s' \"$1\" >&2",
                "sh",
                TEST_TOKEN
            ]
        }),
    );
    assert!(output.contains("stdout-line "), "output: {output:?}");
    assert!(output.contains("[REDACTED]"), "output: {output:?}");
    assert!(!output.contains(TEST_TOKEN), "output: {output:?}");
}

#[test]
fn run_command_redacts_output_before_head_tail_truncation() {
    let workspace = TempWorkspace::new("redact-before-truncate");
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let tool = RunCommandTool::new(
        containment,
        CommandTimeoutControl::from_seconds(10),
        Redactor::new(&Secret::new(TRUNCATION_TOKEN).expect("valid test secret")),
        128,
    )
    .with_environment(base_env());
    let mut registry = ToolRegistry::new(128);
    registry
        .register(Box::new(tool))
        .expect("register run_command");

    // Placed so that truncating first would leak the leading token bytes
    // inside the head half of the truncated output.
    let payload_text = format!(
        "{} {} {}",
        "H".repeat(45),
        TRUNCATION_TOKEN,
        "T".repeat(200)
    );
    let payload = dispatch(
        &mut registry,
        json!({
            "argv": ["/bin/sh", "-c", "printf '%s' \"$1\"", "sh", payload_text]
        }),
    );
    assert!(payload.ok, "expected success, got {}", payload.content);
    assert!(payload.truncated, "long output should be truncated");
    assert!(
        payload.content.len() <= 128,
        "content length {}",
        payload.content.len()
    );
    assert!(payload.content.starts_with(&"H".repeat(45)));
    assert!(payload.content.contains("[truncated "));
    assert!(
        !payload.content.contains("Zq7"),
        "token prefix leaked across truncation boundary: {:?}",
        payload.content
    );
    assert!(!payload.content.contains(TRUNCATION_TOKEN));
    assert!(
        payload.content.contains("[REDACT"),
        "redaction replacement should be present in the head: {:?}",
        payload.content
    );
}

#[test]
fn run_command_nonzero_exit_returns_failure_with_exit_code_and_output() {
    let workspace = TempWorkspace::new("nonzero");
    let mut registry = registry_with(&workspace, 10, 16_384);
    let (payload, code, message) = expect_failure(
        &mut registry,
        json!({
            "argv": [
                "/bin/sh",
                "-c",
                "printf 'failure-detail '; printf '%s' \"$1\"; exit 7",
                "sh",
                TEST_TOKEN
            ]
        }),
    );
    assert_eq!(code, COMMAND_FAILED_CODE);
    assert!(
        message.contains("code 7"),
        "failure message must carry the exit code: {message:?}"
    );
    assert!(
        message.contains("failure-detail"),
        "failure message must carry command output: {message:?}"
    );
    assert!(
        message.contains("[REDACTED]"),
        "failure output must be redacted: {message:?}"
    );
    assert!(!message.contains(TEST_TOKEN));
    assert!(!payload.ok);
}

#[test]
fn run_command_nonzero_exit_bounds_long_output() {
    let workspace = TempWorkspace::new("nonzero-bounded");
    let mut registry = registry_with(&workspace, 10, 256);
    let long_output = "X".repeat(4_000);
    let (payload, code, message) = expect_failure(
        &mut registry,
        json!({
            "argv": [
                "/bin/sh",
                "-c",
                "printf '%s' \"$1\"; exit 3",
                "sh",
                long_output
            ]
        }),
    );
    assert_eq!(code, COMMAND_FAILED_CODE);
    assert!(
        message.contains("code 3"),
        "exit code must survive truncation: {message:?}"
    );
    assert!(
        payload.content.len() <= 256,
        "failure envelope exceeds configured cap: {} bytes",
        payload.content.len()
    );
    assert!(
        payload.truncated,
        "long failing output should be reported as truncated"
    );
    assert!(
        message.contains("[truncated "),
        "bounded failure output should carry the truncation marker: {message:?}"
    );
}

#[test]
fn run_command_success_output_is_capped_with_head_and_tail_marker() {
    let workspace = TempWorkspace::new("success-bounded");
    let mut registry = registry_with(&workspace, 10, 128);
    let head = "HEAD-MARKER-";
    let tail = "-TAIL-MARKER";
    let output_text = format!("{head}{}{tail}", "m".repeat(1_000));
    let payload = dispatch(
        &mut registry,
        json!({
            "argv": [
                "/bin/sh",
                "-c",
                "printf '%s' \"$1\"",
                "sh",
                output_text
            ]
        }),
    );
    assert!(payload.ok, "expected success, got {}", payload.content);
    assert!(payload.truncated);
    assert!(
        payload.content.len() <= 128,
        "content length {}",
        payload.content.len()
    );
    assert!(payload.content.starts_with(head));
    assert!(payload.content.ends_with(tail));
    assert!(payload.content.contains("[truncated "));
}

#[test]
fn run_command_uses_config_timeout_ceiling_and_output_cap() {
    let workspace = TempWorkspace::new("from-config");
    let config = AgentConfig {
        gateway_base_url: "http://127.0.0.1:1".to_owned(),
        model: "test-model".to_owned(),
        lease_token: Secret::new(TEST_TOKEN).expect("valid test secret"),
        stage_headers: StageHeaders {
            request_id: HeaderValue::from_static("req-1"),
            stage_id: HeaderValue::from_static("stage-1"),
            stage_name: HeaderValue::from_static("code"),
        },
        max_turns: 120,
        max_context_tokens: 100_000,
        max_tool_output_bytes: 96,
        compaction_threshold_pct: 75,
        command_timeout_seconds: 1,
        request_timeout_seconds: 5,
        workspace: workspace.root().to_path_buf(),
        instructions: "test instructions".to_owned(),
    };
    let tool = RunCommandTool::from_config(&config)
        .expect("run_command tool from config")
        .with_environment(base_env());
    let mut registry = ToolRegistry::from_config(&config);
    registry
        .register(Box::new(tool))
        .expect("register run_command");

    let long_output = "C".repeat(1_000);
    let capped = dispatch(
        &mut registry,
        json!({
            "argv": [
                "/bin/sh",
                "-c",
                "printf '%s' \"$1\"",
                "sh",
                long_output
            ]
        }),
    );
    assert!(capped.ok, "expected success, got {}", capped.content);
    assert!(capped.truncated);
    assert!(
        capped.content.len() <= 96,
        "configured cap not applied: {} bytes",
        capped.content.len()
    );
    assert!(capped.content.contains("[truncated "));

    let redacted = expect_ok(
        &mut registry,
        json!({
            "argv": ["/bin/sh", "-c", "printf '%s' \"$1\"", "sh", TEST_TOKEN]
        }),
    );
    assert_eq!(redacted, "[REDACTED]");

    let started = Instant::now();
    let (_, code, message) = expect_failure(
        &mut registry,
        json!({
            "argv": ["/bin/sh", "-c", "exec /bin/sleep 20"],
            "timeout_seconds": 30
        }),
    );
    let elapsed = started.elapsed();
    assert_eq!(code, COMMAND_TIMEOUT_CODE);
    assert!(message.contains("timed out"), "message: {message}");
    assert!(
        elapsed < Duration::from_secs(5),
        "configured 1s ceiling should win over 30s request, took {elapsed:?}"
    );
}

#[test]
fn run_command_spawn_failure_is_a_structured_error() {
    let workspace = TempWorkspace::new("spawn-failure");
    let mut registry = registry_with(&workspace, 10, 16_384);
    let (_, code, message) = expect_failure(
        &mut registry,
        json!({"argv": ["/definitely/not/a/real/binary-mambo-40175"]}),
    );
    assert_eq!(code, IO_ERROR_CODE);
    assert!(
        message.contains("could not be started"),
        "message should explain spawn failure: {message:?}"
    );
}
