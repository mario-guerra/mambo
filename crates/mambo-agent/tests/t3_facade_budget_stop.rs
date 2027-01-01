//! Offline end-to-end verification for the T3 integration seams
//! (MAMBO-40175-03-F5).
//!
//! Each test drives the real `mambo-agent` binary against a fake gateway on
//! `127.0.0.1:0` and asserts the consolidated contract consumed from
//! F1-F4 end to end:
//!
//! - every gateway request carries `Authorization: Bearer <lease token>`
//!   plus the three `X-Mambo-*` identity headers;
//! - the lease token never appears in stdout JSONL or stderr;
//! - the verified budget-stop response (`tests/fixtures/budget-stop.json`)
//!   terminates with one `error{code:"budget_stop"}` line and a non-zero
//!   exit;
//! - a clean completion terminates with `session_end` and exit 0.
//!
//! Every loopback test carries an explicit 30 second deadline: the child is
//! killed and the test fails if it does not finish inside that bound.

use std::collections::VecDeque;
use std::io::Read;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Low-entropy synthetic lease token; never a real credential.
const TOKEN: &str = "test-placeholder";
const REQUEST_ID: &str = "req-1";
const STAGE_ID: &str = "stage-1";
const STAGE_NAME: &str = "code";
const MODEL: &str = "test-model";

const BUDGET_STOP_FIXTURE: &str = include_str!("fixtures/budget-stop.json");

/// Explicit upper bound for every loopback test in this file.
const TEST_DEADLINE: Duration = Duration::from_secs(30);
/// Socket read/write bound for the fake gateway, comfortably inside the test
/// deadline.
const SOCKET_IO_TIMEOUT: Duration = Duration::from_secs(10);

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
    let _ = std::io::Write::write_all(&mut stream, wire.as_bytes());
    let _ = std::io::Write::flush(&mut stream);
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

fn command(gateway: &FakeGateway, extra_args: &[&str]) -> Command {
    let mut command = Command::new(binary());
    command
        .env_clear()
        .env("MAMBO_GATEWAY_BASE_URL", gateway.base_url())
        .env("MAMBO_STAGE_TOKEN", TOKEN)
        .env("MAMBO_MODEL", MODEL)
        .env("MAMBO_REQUEST_ID", REQUEST_ID)
        .env("MAMBO_STAGE_ID", STAGE_ID)
        .env("MAMBO_STAGE_NAME", STAGE_NAME)
        .arg("--workspace")
        .arg(".")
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
fn run_binary(gateway: &FakeGateway, deadline: &Deadline, extra_args: &[&str]) -> Run {
    let mut command = command(gateway, extra_args);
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
        assert!(
            event.get("type").and_then(Value::as_str).is_some(),
            "event missing type: {line:?}"
        );
        assert!(
            event.get("ts").and_then(Value::as_str).is_some(),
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
fn assert_zero_token_occurrences(output: &Run) {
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
fn assert_stage_contract_on_every_request(requests: &[RecordedRequest]) {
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

fn budget_stop_fixture() -> ScriptedResponse {
    let fixture: Value =
        serde_json::from_str(BUDGET_STOP_FIXTURE).expect("budget-stop fixture is valid JSON");
    let status = u16::try_from(fixture["status"].as_u64().expect("numeric fixture status"))
        .expect("fixture status fits u16");
    let content_type = fixture["content_type"]
        .as_str()
        .expect("fixture content type");
    let body = fixture["body"].as_str().expect("fixture body");
    assert_eq!(status, 429, "verified facade budget-stop status");
    ScriptedResponse::new(status, content_type, body)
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

#[test]
fn clean_completion_sends_bearer_and_identity_headers_on_every_request_and_ends_with_session_end() {
    let deadline = Deadline::start();
    let gateway = FakeGateway::spawn(vec![
        ScriptedResponse::ok_json(tool_call_response(
            "call_1",
            "read_file",
            r#"{"path":"src/lib.rs"}"#,
        )),
        ScriptedResponse::ok_json(final_response("all done")),
    ]);

    let output = run_binary(&gateway, &deadline, &[]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "clean completion must exit 0, stderr: {:?}, stdout: {:?}",
        output.stderr,
        output.stdout
    );
    let events = parse_events(&output.stdout);
    let terminal = assert_single_terminal(&events, "session_end");
    assert_eq!(terminal["reason"], "completed");
    assert_eq!(events[0]["type"], "session_start");
    assert_eq!(events[0]["model"], MODEL);
    assert_zero_token_occurrences(&output);

    let requests = gateway.requests();
    assert_eq!(
        requests.len(),
        2,
        "clean completion issues one request per model turn"
    );
    assert_stage_contract_on_every_request(&requests);
    let first = requests[0].json();
    assert_eq!(first["messages"][1]["role"], "user");
    assert_eq!(first["messages"][1]["content"], "complete the task");
    let second = requests[1].json();
    let messages = second["messages"].as_array().expect("messages array");
    assert_eq!(messages.len(), 4, "second turn carries the tool round trip");
    assert_eq!(messages[2]["role"], "assistant");
    assert_eq!(messages[3]["role"], "tool");
    deadline.assert_met("clean completion loopback test");
}

#[test]
fn verified_budget_stop_response_yields_terminal_budget_stop_error_and_nonzero_exit() {
    let deadline = Deadline::start();
    let gateway = FakeGateway::spawn(vec![budget_stop_fixture()]);

    let output = run_binary(&gateway, &deadline, &[]);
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
    assert_zero_token_occurrences(&output);

    let requests = gateway.requests();
    assert_eq!(requests.len(), 1, "budget stop ends after one gateway call");
    assert_stage_contract_on_every_request(&requests);
    deadline.assert_met("budget-stop loopback test");
}

#[test]
fn gateway_echoed_lease_token_never_appears_in_stdout_jsonl_or_stderr() {
    let deadline = Deadline::start();
    let body = format!("budget enforcement stopped invocation: TurnCapExceeded ({TOKEN})");
    let gateway = FakeGateway::spawn(vec![ScriptedResponse::new(
        429,
        "text/plain; charset=utf-8",
        body,
    )]);

    let output = run_binary(&gateway, &deadline, &[]);
    assert!(
        !output.status.success(),
        "echoed budget stop must exit non-zero"
    );
    let events = parse_events(&output.stdout);
    let terminal = assert_single_terminal(&events, "error");
    assert_eq!(terminal["code"], "budget_stop");
    assert_zero_token_occurrences(&output);
    assert!(
        output.stdout.contains("[REDACTED]"),
        "stdout must carry a redaction marker: {:?}",
        output.stdout
    );
    assert!(
        output.stderr.contains("[REDACTED]"),
        "stderr must carry a redaction marker: {:?}",
        output.stderr
    );

    let requests = gateway.requests();
    assert_eq!(requests.len(), 1);
    assert_stage_contract_on_every_request(&requests);
    deadline.assert_met("echoed-token loopback test");
}
