//! Offline loopback conformance tests for the `mambo-agent` binary
//! (MAMBO-40175-04-CONFORMANCE).
//!
//! Every test runs offline with no Docker and no network: a fake gateway is
//! bound on `127.0.0.1:0`, the real `mambo-agent` binary is spawned against
//! it, and the build-level assertions read the committed Plane A image files
//! as text. The edit-and-test scenario drives the complete multi-turn loop
//! (read, edit, run `cargo test`, complete) against an isolated temporary git
//! workspace and asserts a clean transcript and a clean git diff.

use std::collections::VecDeque;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Synthetic lease token; never a real credential. It must travel only
/// through the verified `MAMBO_STAGE_TOKEN` environment variable.
const TOKEN: &str = "test-placeholder-token";
const REQUEST_ID: &str = "req-1";
const STAGE_ID: &str = "stage-1";
const STAGE_NAME: &str = "code";
const MODEL: &str = "test-model";

const BUDGET_STOP_FIXTURE: &str = include_str!("fixtures/budget-stop.json");

/// Explicit upper bound for every loopback test in this file.
const TEST_DEADLINE: Duration = Duration::from_secs(60);
/// Socket read/write bound for the fake gateway, comfortably inside the test
/// deadline.
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(10);

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_mambo-agent")
}

/// Explicit test deadline: every loopback test starts one and asserts it has
/// not been exceeded before it yields.
struct Deadline {
    started: Instant,
}

impl Deadline {
    fn start() -> Self {
        Self {
            started: Instant::now(),
        }
    }

    fn remaining(&self) -> Duration {
        TEST_DEADLINE.saturating_sub(self.started.elapsed())
    }

    fn assert_met(&self, context: &str) {
        let elapsed = self.started.elapsed();
        assert!(
            elapsed <= TEST_DEADLINE,
            "{context} exceeded the explicit {} second loopback deadline (elapsed {elapsed:?})",
            TEST_DEADLINE.as_secs()
        );
    }
}

struct TempDir {
    root: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "mambo-conformance-{label}-{}-{id}",
            std::process::id()
        ));
        if root.exists() {
            let _ = fs::remove_dir_all(&root);
        }
        fs::create_dir_all(&root).expect("create temp directory");
        let root = fs::canonicalize(&root).expect("canonical temp directory");
        Self { root }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn write(&self, relative: &str, content: &str) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create temp fixture parent");
        }
        fs::write(path, content).expect("write temp fixture file");
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[derive(Debug, Clone)]
struct ScriptedResponse {
    status_line: String,
    content_type: String,
    body: String,
}

impl ScriptedResponse {
    fn new(status: u16, content_type: &str, body: impl Into<String>) -> Self {
        let reason = match status {
            200 => "OK",
            429 => "Too Many Requests",
            _ => "Unknown",
        };
        Self {
            status_line: format!("{status} {reason}"),
            content_type: content_type.to_owned(),
            body: body.into(),
        }
    }

    fn ok_json(body: impl Into<String>) -> Self {
        Self::new(200, "application/json", body)
    }
}

#[derive(Debug, Clone)]
struct RecordedRequest {
    request_line: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl RecordedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("request body is not JSON: {error}: {}", self.body))
    }
}

struct FakeGateway {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeGateway {
    fn spawn(script: Vec<ScriptedResponse>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind fake gateway");
        let addr = listener.local_addr().expect("fake gateway addr");
        listener
            .set_nonblocking(true)
            .expect("nonblocking fake gateway listener");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let requests_for_thread = Arc::clone(&requests);
        let shutdown_for_thread = Arc::clone(&shutdown);
        let handle = thread::spawn(move || {
            let mut script = VecDeque::from(script);
            while !shutdown_for_thread.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let Some(response) = script.pop_front() else {
                            break;
                        };
                        handle_connection(stream, &response, &requests_for_thread);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            addr,
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.requests.lock().expect("requests lock").clone()
    }
}

impl Drop for FakeGateway {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(
    mut stream: TcpStream,
    response: &ScriptedResponse,
    requests: &Arc<Mutex<Vec<RecordedRequest>>>,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(SOCKET_IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_IO_TIMEOUT));
    let request = read_request(&mut stream);
    requests.lock().expect("requests lock").push(request);
    let wire = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        response.status_line,
        response.content_type,
        response.body.len(),
        response.body
    );
    let _ = stream.write_all(wire.as_bytes());
    let _ = stream.flush();
}

fn read_request(stream: &mut TcpStream) -> RecordedRequest {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(_) => break,
        };
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(header_end) = find_subsequence(&buffer, b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
            let content_length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    if name.trim().eq_ignore_ascii_case("content-length") {
                        value.trim().parse::<usize>().ok()
                    } else {
                        None
                    }
                })
                .unwrap_or(0);
            let total = header_end + 4 + content_length;
            while buffer.len() < total {
                match stream.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                    Err(_) => break,
                }
            }
            break;
        }
    }
    let raw = String::from_utf8_lossy(&buffer).into_owned();
    let (head, body) = match raw.split_once("\r\n\r\n") {
        Some((head, body)) => (head.to_owned(), body.to_owned()),
        None => (raw.clone(), String::new()),
    };
    let request_line = head.lines().next().unwrap_or_default().to_owned();
    let headers = head
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect();
    RecordedRequest {
        request_line,
        headers,
        body,
    }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

struct Run {
    status: ExitStatus,
    stdout: String,
    stderr: String,
    args: Vec<String>,
}

fn command(gateway: &FakeGateway, workspace: &Path, extra_args: &[&str]) -> Command {
    let mut command = Command::new(binary());
    command
        .env_clear()
        .env("MAMBO_GATEWAY_BASE_URL", gateway.base_url())
        .env("MAMBO_STAGE_TOKEN", TOKEN)
        .env("MAMBO_MODEL", MODEL)
        .env("MAMBO_REQUEST_ID", REQUEST_ID)
        .env("MAMBO_STAGE_ID", STAGE_ID)
        .env("MAMBO_STAGE_NAME", STAGE_NAME);
    // The binary's run_command tool sanitizes its child environment against
    // a fixed allow list; pass through only the variables needed to locate
    // the offline Rust toolchain and the user's home directory.
    for variable in [
        "PATH",
        "HOME",
        "CARGO_HOME",
        "RUSTUP_HOME",
        "CARGO_NET_OFFLINE",
        "LANG",
    ] {
        if let Some(value) = std::env::var_os(variable) {
            command.env(variable, value);
        }
    }
    command
        .arg("--workspace")
        .arg(workspace)
        .arg("--max-context-tokens")
        .arg("100000")
        .arg("--instructions")
        .arg("complete the task")
        .args(extra_args);
    command
}

fn read_pipe(mut pipe: impl Read) -> Vec<u8> {
    let mut bytes = Vec::new();
    let _ = pipe.read_to_end(&mut bytes);
    bytes
}

/// Run the real binary against the fake gateway, enforcing the explicit test
/// deadline by killing a hung child before it can outlive the bound.
fn run_binary(
    gateway: &FakeGateway,
    deadline: &Deadline,
    workspace: &Path,
    extra_args: &[&str],
) -> Run {
    let mut command = command(gateway, workspace, extra_args);
    let args = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().expect("spawn mambo-agent");
    let stdout_pipe = child.stdout.take().expect("piped stdout");
    let stderr_pipe = child.stderr.take().expect("piped stderr");
    let stdout_reader = thread::spawn(move || read_pipe(stdout_pipe));
    let stderr_reader = thread::spawn(move || read_pipe(stderr_pipe));

    let status = loop {
        match child.try_wait().expect("poll mambo-agent") {
            Some(status) => break status,
            None if deadline.remaining().is_zero() => {
                let _ = child.kill();
                let _ = child.wait();
                panic!(
                    "mambo-agent exceeded the explicit {} second loopback deadline",
                    TEST_DEADLINE.as_secs()
                );
            }
            None => thread::sleep(Duration::from_millis(5)),
        }
    };

    let stdout =
        String::from_utf8(stdout_reader.join().expect("stdout reader")).expect("utf-8 stdout");
    let stderr =
        String::from_utf8(stderr_reader.join().expect("stderr reader")).expect("utf-8 stderr");
    Run {
        status,
        stdout,
        stderr,
        args,
    }
}

fn parse_events(stdout: &str) -> Vec<Value> {
    let mut events = Vec::new();
    for line in stdout.lines() {
        assert!(!line.is_empty(), "blank stdout line");
        assert!(!line.contains('\u{1b}'), "raw ANSI escape in {line:?}");
        let event: Value = serde_json::from_str(line)
            .unwrap_or_else(|error| panic!("invalid JSONL line {line:?}: {error}"));
        let event_type = event["type"]
            .as_str()
            .unwrap_or_else(|| panic!("event missing string type: {line:?}"));
        assert!(
            matches!(
                event_type,
                "session_start"
                    | "assistant"
                    | "tool_call"
                    | "tool_result"
                    | "compaction"
                    | "session_end"
                    | "error"
            ),
            "unknown typed event {event_type:?}: {line:?}"
        );
        assert!(
            event["ts"]
                .as_str()
                .is_some_and(|timestamp| !timestamp.is_empty()),
            "event missing ts: {line:?}"
        );
        events.push(event);
    }
    assert!(!events.is_empty(), "no JSONL events emitted");
    events
}

fn assert_single_terminal<'a>(events: &'a [Value], expected_type: &str) -> &'a Value {
    let terminals: Vec<&Value> = events
        .iter()
        .filter(|event| matches!(event["type"].as_str(), Some("session_end" | "error")))
        .collect();
    assert_eq!(
        terminals.len(),
        1,
        "expected exactly one terminal JSONL line: {events:?}"
    );
    assert_eq!(
        terminals[0]["type"], expected_type,
        "unexpected terminal event: {events:?}"
    );
    assert_eq!(
        events.last().map(|event| event["type"].clone()),
        Some(json!(expected_type)),
        "terminal event must be the last stdout line: {events:?}"
    );
    terminals[0]
}

/// Zero occurrences of the lease token in stdout JSONL, stderr, and argv.
fn assert_token_absent(output: &Run) {
    assert_eq!(
        output.stdout.matches(TOKEN).count(),
        0,
        "lease token leaked to stdout JSONL: {:?}",
        output.stdout
    );
    assert_eq!(
        output.stderr.matches(TOKEN).count(),
        0,
        "lease token leaked to stderr: {:?}",
        output.stderr
    );
    for argument in &output.args {
        assert!(
            !argument.contains(TOKEN),
            "lease token leaked to argv: {:?}",
            output.args
        );
    }
}

/// Assert the F1 facade contract on every recorded request: bearer token plus
/// the three `X-Mambo-*` identity headers, JSON content, and the stage model.
fn assert_lease_contract(requests: &[RecordedRequest]) {
    assert!(!requests.is_empty(), "the agent issued no gateway request");
    let authorization = format!("Bearer {TOKEN}");
    for request in requests {
        assert!(
            request
                .request_line
                .starts_with("POST /v1/chat/completions HTTP/1.1"),
            "unexpected request line: {:?}",
            request.request_line
        );
        assert_eq!(
            request.header("authorization"),
            Some(authorization.as_str()),
            "missing or wrong Authorization header"
        );
        assert_eq!(
            request.header("content-type"),
            Some("application/json"),
            "missing or wrong Content-Type header"
        );
        assert_eq!(request.header("x-mambo-request-id"), Some(REQUEST_ID));
        assert_eq!(request.header("x-mambo-stage-id"), Some(STAGE_ID));
        assert_eq!(request.header("x-mambo-stage-name"), Some(STAGE_NAME));
        let body = request.json();
        assert_eq!(body["model"], MODEL);
        assert_eq!(body["stream"], false);
        assert!(
            !request.body.contains(TOKEN),
            "lease token leaked into the outbound request body: {}",
            request.body
        );
    }
}

fn tool_call_response(id: &str, name: &str, arguments: &str) -> String {
    json!({
        "id": "chatcmpl-tool",
        "model": MODEL,
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": id,
                    "type": "function",
                    "function": {
                        "name": name,
                        "arguments": arguments,
                    },
                }],
            },
            "finish_reason": "tool_calls",
        }],
        "usage": {
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "total_tokens": 15,
        },
    })
    .to_string()
}

fn final_response(content: &str) -> String {
    json!({
        "id": "chatcmpl-final",
        "model": MODEL,
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": content,
            },
            "finish_reason": "stop",
        }],
        "usage": {
            "prompt_tokens": 10,
            "completion_tokens": 5,
            "total_tokens": 15,
        },
    })
    .to_string()
}

fn git(workspace: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .args(args)
        .current_dir(workspace)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .expect("run git")
}

fn git_checked(workspace: &Path, args: &[&str]) -> String {
    let output = git(workspace, args);
    assert!(
        output.status.success(),
        "git {args:?} failed: stdout={:?} stderr={:?}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf-8 git stdout")
}

fn init_git_repository(workspace: &Path) {
    assert!(
        git(workspace, &["init", "--quiet"]).status.success(),
        "git init failed"
    );
    assert!(
        git(
            workspace,
            &[
                "-c",
                "user.name=Conformance Test",
                "-c",
                "user.email=conformance@example.invalid",
                "add",
                "-A",
            ]
        )
        .status
        .success(),
        "git add failed"
    );
    assert!(
        git(
            workspace,
            &[
                "-c",
                "user.name=Conformance Test",
                "-c",
                "user.email=conformance@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "-m",
                "initial fixture",
            ]
        )
        .status
        .success(),
        "git commit failed"
    );
}

const FIXTURE_CARGO_TOML: &str = r#"[package]
name = "conformance-fixture"
version = "0.1.0"
edition = "2021"
"#;

const FIXTURE_CARGO_LOCK: &str = r#"# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "conformance-fixture"
version = "0.1.0"
"#;

const FIXTURE_LIB_RS: &str = r#"pub fn answer() -> u32 {
    41
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_is_42() {
        assert_eq!(answer(), 42);
    }
}
"#;

#[test]
fn edit_and_test_loop_exits_zero_with_typed_jsonl_and_clean_git_diff() {
    let deadline = Deadline::start();
    let workspace = TempDir::new("edit-loop");
    workspace.write("Cargo.toml", FIXTURE_CARGO_TOML);
    workspace.write("Cargo.lock", FIXTURE_CARGO_LOCK);
    workspace.write("src/lib.rs", FIXTURE_LIB_RS);
    init_git_repository(workspace.root());

    let target_dir = TempDir::new("target");
    let target_dir_argument = target_dir.root().to_string_lossy().into_owned();
    let edit_arguments = json!({
        "edits": [{
            "path": "src/lib.rs",
            "target": "41",
            "replacement": "42",
        }]
    })
    .to_string();
    let test_arguments = json!({
        "argv": [
            "cargo",
            "test",
            "--offline",
            "--quiet",
            "--target-dir",
            target_dir_argument,
        ]
    })
    .to_string();

    let gateway = FakeGateway::spawn(vec![
        ScriptedResponse::ok_json(tool_call_response(
            "call_read",
            "read_file",
            r#"{"path":"src/lib.rs"}"#,
        )),
        ScriptedResponse::ok_json(tool_call_response(
            "call_edit",
            "edit_file",
            &edit_arguments,
        )),
        ScriptedResponse::ok_json(tool_call_response(
            "call_test",
            "run_command",
            &test_arguments,
        )),
        ScriptedResponse::ok_json(final_response(
            "updated the fixture implementation and verified the test suite",
        )),
    ]);

    let output = run_binary(&gateway, &deadline, workspace.root(), &[]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "edit-and-test loop must exit 0, stderr: {:?}, stdout: {:?}",
        output.stderr,
        output.stdout
    );

    let events = parse_events(&output.stdout);
    let terminal = assert_single_terminal(&events, "session_end");
    assert_eq!(terminal["reason"], "completed");
    assert_eq!(events[0]["type"], "session_start");
    assert_eq!(events[0]["model"], MODEL);

    let tool_names: Vec<&str> = events
        .iter()
        .filter_map(|event| {
            (event["type"] == "tool_call")
                .then(|| event["tool"].as_str())
                .flatten()
        })
        .collect();
    assert_eq!(tool_names, vec!["read_file", "edit_file", "run_command"]);

    let tool_results: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "tool_result")
        .collect();
    assert_eq!(tool_results.len(), 3, "expected one result per tool call");
    for result in &tool_results {
        assert_eq!(
            result["ok"], true,
            "tool call must succeed in the edit-and-test loop: {result:?}"
        );
        assert!(
            result["call_id"]
                .as_str()
                .is_some_and(|call_id| !call_id.is_empty()),
            "tool result must carry its call id: {result:?}"
        );
    }
    assert!(
        tool_results[2]["preview"]
            .as_str()
            .is_some_and(|preview| preview.contains("test result: ok")),
        "run_command must execute the fixture test suite successfully: {:?}",
        tool_results[2]
    );
    assert_token_absent(&output);

    let requests = gateway.requests();
    assert_eq!(requests.len(), 4, "one gateway request per model turn");
    assert_lease_contract(&requests);
    let first_request = requests[0].json();
    let advertised: Vec<&str> = first_request["tools"]
        .as_array()
        .expect("request advertises tool schemas")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    for required in ["read_file", "edit_file", "run_command"] {
        assert!(
            advertised.contains(&required),
            "missing advertised tool {required}: {advertised:?}"
        );
    }

    let diff_check = git(workspace.root(), &["diff", "--check"]);
    assert!(
        diff_check.status.success(),
        "git diff --check failed: {:?}",
        String::from_utf8_lossy(&diff_check.stderr)
    );
    assert!(
        diff_check.stdout.is_empty(),
        "git diff --check must be empty: {:?}",
        String::from_utf8_lossy(&diff_check.stdout)
    );
    assert_eq!(
        git_checked(workspace.root(), &["diff", "--name-only"]).trim(),
        "src/lib.rs",
        "only the expected workspace path may change"
    );
    assert_eq!(
        git_checked(workspace.root(), &["status", "--porcelain"]).trim(),
        "M src/lib.rs",
        "the edit-and-test loop must leave no untracked files behind"
    );
    assert!(
        fs::read_to_string(workspace.root().join("src/lib.rs"))
            .expect("read edited fixture")
            .contains("42")
    );
    deadline.assert_met("edit-and-test loopback test");
}

#[test]
fn turn_cap_with_max_turns_one_terminates_with_turn_cap_error() {
    let deadline = Deadline::start();
    let workspace = TempDir::new("turn-cap");
    let gateway = FakeGateway::spawn(vec![ScriptedResponse::ok_json(tool_call_response(
        "call_1",
        "read_file",
        r#"{"path":"src/lib.rs"}"#,
    ))]);

    let output = run_binary(&gateway, &deadline, workspace.root(), &["--max-turns", "1"]);
    assert!(
        !output.status.success(),
        "turn cap must exit non-zero, stdout: {:?}",
        output.stdout
    );
    assert_ne!(output.status.code(), Some(0));

    let events = parse_events(&output.stdout);
    let terminal = assert_single_terminal(&events, "error");
    assert_eq!(terminal["type"], "error");
    assert_eq!(terminal["code"], "turn_cap");
    assert!(
        terminal["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "turn-cap error line must carry a message: {terminal:?}"
    );
    assert!(
        !events.iter().any(|event| event["type"] == "session_end"),
        "turn cap must not also emit session_end: {events:?}"
    );
    assert_token_absent(&output);

    let requests = gateway.requests();
    assert_eq!(requests.len(), 1, "turn cap stops after one gateway call");
    assert_lease_contract(&requests);
    deadline.assert_met("turn-cap loopback test");
}

#[test]
fn budget_stop_verified_shape_terminates_with_budget_stop_error() {
    let deadline = Deadline::start();
    let fixture: Value =
        serde_json::from_str(BUDGET_STOP_FIXTURE).expect("budget-stop fixture is valid JSON");
    let status = u16::try_from(fixture["status"].as_u64().expect("numeric fixture status"))
        .expect("fixture status fits u16");
    let content_type = fixture["content_type"]
        .as_str()
        .expect("fixture content type");
    let body = fixture["body"].as_str().expect("fixture body");
    assert_eq!(status, 429, "verified facade budget-stop status");
    assert_eq!(content_type, "text/plain; charset=utf-8");
    assert!(body.starts_with("budget enforcement stopped invocation: "));

    let workspace = TempDir::new("budget-stop");
    let gateway = FakeGateway::spawn(vec![ScriptedResponse::new(status, content_type, body)]);

    let output = run_binary(&gateway, &deadline, workspace.root(), &[]);
    assert!(
        !output.status.success(),
        "budget stop must exit non-zero, stdout: {:?}",
        output.stdout
    );
    assert_ne!(output.status.code(), Some(0));

    let events = parse_events(&output.stdout);
    let terminal = assert_single_terminal(&events, "error");
    assert_eq!(terminal["type"], "error");
    assert_eq!(terminal["code"], "budget_stop");
    assert!(
        terminal["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "budget-stop error line must carry a message: {terminal:?}"
    );
    assert!(
        !events.iter().any(|event| event["type"] == "session_end"),
        "budget stop must not also emit session_end: {events:?}"
    );
    assert_token_absent(&output);

    let requests = gateway.requests();
    assert_eq!(requests.len(), 1, "budget stop ends after one gateway call");
    assert_lease_contract(&requests);
    deadline.assert_met("budget-stop loopback test");
}

#[test]
fn build_invariants_cover_the_plane_a_image_contract() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let plane_a = manifest_dir.join("../../infra/plane-a");
    let dockerfile = fs::read_to_string(plane_a.join("Dockerfile.sandbox"))
        .unwrap_or_else(|error| panic!("read Dockerfile.sandbox: {error}"));
    let build_script = fs::read_to_string(plane_a.join("build.sh"))
        .unwrap_or_else(|error| panic!("read build.sh: {error}"));

    for required in [
        "/usr/local/bin/mambo-agent",
        "RUN /usr/local/bin/mambo-agent --version",
        "/usr/local/bin/claude",
        "/usr/local/bin/codex",
    ] {
        assert!(
            dockerfile.contains(required),
            "Dockerfile.sandbox must contain {required:?}"
        );
    }
    assert!(
        build_script.contains("${ROOT}/crates/mambo-agent"),
        "build.sh must stage crates/mambo-agent into the image build context"
    );
    assert!(
        build_script.contains("mambo-agent-src"),
        "build.sh must stage mambo-agent sources into the image build context"
    );

    let facts = fs::read_to_string(manifest_dir.join("docs/verified-facts/t4-facts.md"))
        .expect("read t4-facts.md");
    assert!(
        facts.contains("build_path_available: true"),
        "t4-facts must record build_path_available: true"
    );
}
