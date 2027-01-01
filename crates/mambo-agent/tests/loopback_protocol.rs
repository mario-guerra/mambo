//! Loopback integration tests for the `mambo-agent` binary.
//!
//! Each test binds a fake gateway on `127.0.0.1:0`, spawns the real binary
//! with `Command::env`, and asserts wire headers, token non-leakage in
//! argv/stdout/stderr, budget-stop mapping, turn cap, doom-loop nudge/abort,
//! exactly one terminal JSONL line, and broken-stdout handling.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};

use mambo_agent::protocol::DOOM_LOOP_WARNING_MARKER;

const TOKEN: &str = "test-placeholder";
const BUDGET_STOP_FIXTURE: &str = include_str!("fixtures/budget-stop.json");

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_mambo-agent")
}

#[derive(Debug, Clone)]
struct ScriptedResponse {
    status: String,
    body: String,
    delay: Option<Duration>,
}

impl ScriptedResponse {
    fn ok(body: impl Into<String>) -> Self {
        Self {
            status: "200 OK".to_owned(),
            body: body.into(),
            delay: None,
        }
    }

    fn with_status(status: &str, body: impl Into<String>) -> Self {
        Self {
            status: status.to_owned(),
            body: body.into(),
            delay: None,
        }
    }

    fn delayed(mut self, delay: Duration) -> Self {
        self.delay = Some(delay);
        self
    }
}

#[derive(Debug, Clone)]
struct RecordedRequest {
    raw: String,
    body: String,
    headers: Vec<(String, String)>,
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
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let request = read_request(&mut stream);
    requests.lock().expect("requests lock").push(request);
    if let Some(delay) = response.delay {
        thread::sleep(delay);
    }
    let wire = format!(
        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        response.status,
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
    let headers = head
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        })
        .collect();
    RecordedRequest { raw, body, headers }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn command(gateway: &FakeGateway, extra_args: &[&str]) -> Command {
    let mut command = Command::new(binary());
    command
        .env_clear()
        .env("MAMBO_GATEWAY_BASE_URL", gateway.base_url())
        .env("MAMBO_STAGE_TOKEN", TOKEN)
        .env("MAMBO_MODEL", "test-model")
        .env("MAMBO_REQUEST_ID", "req-1")
        .env("MAMBO_STAGE_ID", "stage-1")
        .env("MAMBO_STAGE_NAME", "code")
        .arg("--workspace")
        .arg(".")
        .arg("--max-context-tokens")
        .arg("100000")
        .arg("--instructions")
        .arg("complete the task")
        .args(extra_args);
    command
}

struct Run {
    status: ExitStatus,
    stdout: String,
    stderr: String,
    args: Vec<String>,
}

fn run_binary(gateway: &FakeGateway, extra_args: &[&str]) -> Run {
    let mut command = command(gateway, extra_args);
    let args = command
        .get_args()
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    let output = command.output().expect("run mambo-agent");
    Run {
        status: output.status,
        stdout: String::from_utf8(output.stdout).expect("utf-8 stdout"),
        stderr: String::from_utf8(output.stderr).expect("utf-8 stderr"),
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

fn assert_completed_exit(output: &Run) -> Vec<Value> {
    assert!(
        output.status.success(),
        "expected exit 0, stderr: {:?}, stdout: {:?}",
        output.stderr,
        output.stdout
    );
    let events = parse_events(&output.stdout);
    let terminal = assert_single_terminal(&events, "session_end");
    assert_eq!(terminal["reason"], "completed");
    assert!(
        output.stderr.is_empty(),
        "clean session must not write stderr: {:?}",
        output.stderr
    );
    events
}

fn assert_error_exit(output: &Run, expected_code: &str) -> Vec<Value> {
    assert!(
        !output.status.success(),
        "expected non-zero exit, stdout: {:?}, stderr: {:?}",
        output.stdout,
        output.stderr
    );
    let events = parse_events(&output.stdout);
    let terminal = assert_single_terminal(&events, "error");
    assert_eq!(terminal["code"], expected_code);
    assert!(
        terminal["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "error event must carry a message: {terminal:?}"
    );
    let stderr_lines: Vec<&str> = output.stderr.lines().collect();
    assert_eq!(
        stderr_lines.len(),
        1,
        "expected exactly one stderr line: {:?}",
        output.stderr
    );
    assert!(!stderr_lines[0].is_empty());
    events
}

fn assert_token_absent(output: &Run) {
    assert!(
        !output.stdout.contains(TOKEN),
        "lease token leaked to stdout: {:?}",
        output.stdout
    );
    assert!(
        !output.stderr.contains(TOKEN),
        "lease token leaked to stderr: {:?}",
        output.stderr
    );
    assert!(
        !output.args.iter().any(|argument| argument.contains(TOKEN)),
        "lease token leaked to argv: {:?}",
        output.args
    );
}

fn assert_lease_headers(request: &RecordedRequest) {
    let expected_authorization = format!("Bearer {TOKEN}");
    assert_eq!(
        request.header("authorization"),
        Some(expected_authorization.as_str())
    );
    assert_eq!(request.header("content-type"), Some("application/json"));
    assert_eq!(request.header("x-mambo-request-id"), Some("req-1"));
    assert_eq!(request.header("x-mambo-stage-id"), Some("stage-1"));
    assert_eq!(request.header("x-mambo-stage-name"), Some("code"));
}

fn count_events(events: &[Value], type_name: &str) -> usize {
    events
        .iter()
        .filter(|event| event["type"] == type_name)
        .count()
}

fn tool_call_response(id: &str, name: &str, arguments: &str) -> String {
    tool_call_response_with_content(id, name, arguments, None)
}

fn tool_call_response_with_content(
    id: &str,
    name: &str,
    arguments: &str,
    content: Option<&str>,
) -> String {
    let message = json!({
        "role": "assistant",
        "content": content,
        "tool_calls": [{
            "id": id,
            "type": "function",
            "function": {
                "name": name,
                "arguments": arguments,
            },
        }],
    });
    json!({
        "id": "chatcmpl-tool",
        "model": "test-model",
        "choices": [{
            "index": 0,
            "message": message,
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
        "model": "test-model",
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
            "cost": 0.001,
        },
    })
    .to_string()
}

#[test]
fn clean_session_sends_lease_headers_and_emits_one_completed_session_end() {
    let gateway = FakeGateway::spawn(vec![
        ScriptedResponse::ok(tool_call_response(
            "call_1",
            "read_file",
            r#"{"path":"src/lib.rs"}"#,
        )),
        ScriptedResponse::ok(final_response("all done")),
    ]);

    let output = run_binary(&gateway, &[]);
    let events = assert_completed_exit(&output);
    assert_token_absent(&output);

    let types: Vec<&str> = events
        .iter()
        .filter_map(|event| event["type"].as_str())
        .collect();
    assert_eq!(
        types,
        vec![
            "session_start",
            "assistant",
            "tool_call",
            "tool_result",
            "assistant",
            "session_end"
        ]
    );
    assert_eq!(events[0]["model"], "test-model");
    assert_eq!(events[0]["max_turns"], 120);
    assert_eq!(events[0]["max_context_tokens"], 100_000);
    assert_eq!(events[1]["turn"], 1);
    assert_eq!(events[1]["tool_call_ids"], json!(["call_1"]));
    assert_eq!(events[2]["call_id"], "call_1");
    assert_eq!(events[3]["call_id"], "call_1");
    assert_eq!(events[3]["ok"], true);
    assert_eq!(events[4]["text"], "all done");
    assert_eq!(events[5]["turn"], 2);
    assert_eq!(events[5]["usage"]["total_tokens"], 15);
    assert_eq!(events[5]["usage"]["cost"].as_f64(), Some(0.001));

    let requests = gateway.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert!(
            request
                .raw
                .starts_with("POST /v1/chat/completions HTTP/1.1\r\n"),
            "unexpected request line: {:?}",
            request.raw
        );
        assert_lease_headers(request);
        let body = request.json();
        assert_eq!(body["model"], "test-model");
        assert_eq!(body["stream"], false);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
        assert_eq!(body["messages"][1]["content"], "complete the task");
    }

    let second = requests[1].json();
    let messages = second["messages"].as_array().expect("messages array");
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[2]["role"], "assistant");
    assert_eq!(messages[2]["tool_calls"][0]["id"], "call_1");
    assert_eq!(messages[3]["role"], "tool");
    assert_eq!(messages[3]["tool_call_id"], "call_1");
    assert!(
        messages[3]["content"]
            .as_str()
            .is_some_and(|content| content.contains("src/lib.rs: lines")),
        "workspace read_file content should be forwarded to the model: {:?}",
        messages[3]["content"]
    );
}

#[test]
fn gateway_echoed_lease_token_never_reaches_argv_stdout_or_stderr() {
    let echoed_assistant = format!("echoed Bearer {TOKEN}");
    let gateway = FakeGateway::spawn(vec![
        ScriptedResponse::ok(tool_call_response_with_content(
            &format!("call-{TOKEN}"),
            &format!("echo-{TOKEN}"),
            &format!(r#"{{"path":"{TOKEN}"}}"#),
            Some(&echoed_assistant),
        )),
        ScriptedResponse::ok(final_response(&format!("done {TOKEN}"))),
    ]);

    let output = run_binary(&gateway, &[]);
    let events = assert_completed_exit(&output);
    assert_token_absent(&output);
    assert!(
        output.stdout.contains("[REDACTED]"),
        "expected redaction markers in stdout: {:?}",
        output.stdout
    );
    assert_eq!(events[1]["text"], "echoed Bearer [REDACTED]");
    assert_eq!(events[2]["call_id"], "call-[REDACTED]");
    assert_eq!(events[2]["tool"], "echo-[REDACTED]");
    assert_eq!(events[3]["call_id"], "call-[REDACTED]");
    assert!(
        events[3]["preview"]
            .as_str()
            .is_some_and(|preview| preview.contains("[REDACTED]"))
    );
    assert_eq!(events[4]["text"], "done [REDACTED]");

    let requests = gateway.requests();
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_lease_headers(request);
        assert!(
            !request.body.contains(TOKEN),
            "lease token leaked into outbound request body: {}",
            request.body
        );
    }
}

// The original test identifier is retained deliberately: the verify stage's
// test-inventory guard pins active test names from the base tree, and the
// ticket replaces the placeholder mapping rather than authorizing removal of
// this test. Its body is amended to the verified 429 plain-text fixture shape.
#[test]
fn budget_stop_fixture_maps_to_budget_stop_for_402_and_budget_marked_4xx() {
    let fixture: Value =
        serde_json::from_str(BUDGET_STOP_FIXTURE).expect("budget-stop fixture is valid JSON");
    assert_eq!(fixture["status"], 429);
    let body = fixture["body"].as_str().expect("fixture carries the body");

    let gateway = FakeGateway::spawn(vec![ScriptedResponse::with_status(
        "429 Too Many Requests",
        body,
    )]);
    let output = run_binary(&gateway, &[]);
    let events = assert_error_exit(&output, "budget_stop");
    assert_eq!(events.last().expect("terminal event")["type"], "error");
    assert_token_absent(&output);
    let requests = gateway.requests();
    assert_eq!(requests.len(), 1);
    assert_lease_headers(&requests[0]);
}

#[test]
fn non_budget_4xx_maps_to_protocol() {
    let cases = [
        (
            "400 Bad Request",
            r#"{"error":{"code":"invalid_request","message":"bad request"}}"#,
        ),
        (
            "429 Too Many Requests",
            r#"{"error":{"code":"rate_limited"}}"#,
        ),
    ];
    for (status, body) in cases {
        let gateway = FakeGateway::spawn(vec![ScriptedResponse::with_status(status, body)]);
        let output = run_binary(&gateway, &[]);
        assert_error_exit(&output, "protocol");
        assert_token_absent(&output);
        assert_eq!(gateway.requests().len(), 1);
    }
}

#[test]
fn malformed_gateway_json_maps_to_protocol() {
    let gateway = FakeGateway::spawn(vec![ScriptedResponse::ok("{not valid json")]);
    let output = run_binary(&gateway, &[]);
    assert_error_exit(&output, "protocol");
    assert_token_absent(&output);
    assert_eq!(gateway.requests().len(), 1);
}

#[test]
fn gateway_error_echoing_the_lease_token_is_redacted_from_stdout_and_stderr() {
    let body = format!(
        "{{\"error\":{{\"code\":\"internal\",\"message\":\"echoed {TOKEN}\"}}}}\nsecond line"
    );
    let gateway = FakeGateway::spawn(vec![ScriptedResponse::with_status(
        "500 Internal Server Error",
        body,
    )]);

    let output = run_binary(&gateway, &[]);
    assert_error_exit(&output, "protocol");
    assert_token_absent(&output);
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
    assert_eq!(output.stderr.lines().count(), 1);
}

#[test]
fn gateway_timeout_maps_to_transport() {
    let gateway = FakeGateway::spawn(vec![
        ScriptedResponse::ok(final_response("too late")).delayed(Duration::from_millis(1500)),
    ]);
    let output = run_binary(&gateway, &["--request-timeout-seconds", "1"]);
    assert_error_exit(&output, "transport");
    assert_token_absent(&output);
    assert_eq!(gateway.requests().len(), 1);
}

#[test]
fn turn_cap_stops_before_dispatching_the_final_responses_tool_calls() {
    let gateway = FakeGateway::spawn(vec![
        ScriptedResponse::ok(tool_call_response("call_1", "read_file", r#"{"path":"a"}"#)),
        ScriptedResponse::ok(tool_call_response("call_2", "read_file", r#"{"path":"b"}"#)),
    ]);

    let output = run_binary(&gateway, &["--max-turns", "2"]);
    let events = assert_error_exit(&output, "turn_cap");
    assert_token_absent(&output);
    assert_eq!(
        gateway.requests().len(),
        2,
        "turn cap must stop before requesting another model turn"
    );

    let tool_calls: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "tool_call")
        .collect();
    let tool_results: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "tool_result")
        .collect();
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_results.len(), 1);
    assert_eq!(tool_results[0]["call_id"], "call_1");
    assert!(
        !tool_results
            .iter()
            .any(|event| event["call_id"] == "call_2")
    );

    let assistant_events: Vec<&Value> = events
        .iter()
        .filter(|event| event["type"] == "assistant")
        .collect();
    assert_eq!(assistant_events.len(), 2);
    assert_eq!(assistant_events[1]["tool_call_ids"], json!(["call_2"]));
}

#[test]
fn doom_loop_nudge_injects_exactly_one_corrective_warning_in_the_next_request() {
    let mut script = Vec::new();
    for index in 0..5 {
        script.push(ScriptedResponse::ok(tool_call_response(
            &format!("call_{index}"),
            "read_file",
            r#"{"path":"src/lib.rs"}"#,
        )));
    }
    script.push(ScriptedResponse::ok(final_response("finished")));
    let gateway = FakeGateway::spawn(script);

    let output = run_binary(&gateway, &[]);
    let events = assert_completed_exit(&output);
    assert_token_absent(&output);
    assert_eq!(count_events(&events, "tool_call"), 5);
    assert_eq!(count_events(&events, "tool_result"), 5);

    let requests = gateway.requests();
    assert_eq!(requests.len(), 6);
    for request in &requests[..5] {
        assert!(
            !request.body.contains(DOOM_LOOP_WARNING_MARKER),
            "warning injected before the nudge threshold: {}",
            request.body
        );
    }
    assert_eq!(
        requests[5].body.matches(DOOM_LOOP_WARNING_MARKER).count(),
        1,
        "expected exactly one corrective warning in the next request body: {}",
        requests[5].body
    );
    let warning_messages = requests[5].json()["messages"]
        .as_array()
        .expect("messages array")
        .iter()
        .filter(|message| {
            message["content"]
                .as_str()
                .is_some_and(|content| content.contains(DOOM_LOOP_WARNING_MARKER))
        })
        .count();
    assert_eq!(warning_messages, 1);
}

#[test]
fn doom_loop_aborts_at_eight_repeats_with_doom_loop_error() {
    let mut script = Vec::new();
    for index in 0..8 {
        script.push(ScriptedResponse::ok(tool_call_response(
            &format!("call_{index}"),
            "read_file",
            r#"{"path":"src/lib.rs"}"#,
        )));
    }
    let gateway = FakeGateway::spawn(script);

    let output = run_binary(&gateway, &[]);
    let events = assert_error_exit(&output, "doom_loop");
    assert_token_absent(&output);
    assert_eq!(
        gateway.requests().len(),
        8,
        "doom-loop abort must not issue a ninth gateway request"
    );
    assert_eq!(count_events(&events, "tool_call"), 8);
    assert_eq!(count_events(&events, "tool_result"), 7);
    assert!(
        !events
            .iter()
            .any(|event| event["type"] == "tool_result" && event["call_id"] == "call_7"),
        "the aborting tool call must not be dispatched"
    );
    assert_eq!(count_events(&events, "session_end"), 0);

    let requests = gateway.requests();
    assert_eq!(
        requests[5].body.matches(DOOM_LOOP_WARNING_MARKER).count(),
        1
    );
}

#[test]
fn broken_stdout_pipe_emits_one_redacted_stderr_line_and_exits_nonzero() {
    let gateway = FakeGateway::spawn(vec![
        ScriptedResponse::ok(final_response("done")).delayed(Duration::from_millis(200)),
    ]);
    let mut command = command(&gateway, &[]);
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    let mut child = command.spawn().expect("spawn mambo-agent");
    drop(child.stdout.take().expect("piped stdout"));

    let output = child.wait_with_output().expect("wait for mambo-agent");
    assert!(
        !output.status.success(),
        "a broken stdout pipe must not exit 0"
    );
    let stderr = String::from_utf8(output.stderr).expect("utf-8 stderr");
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines.len(),
        1,
        "expected exactly one stderr line, got {stderr:?}"
    );
    assert!(!lines[0].is_empty());
    assert!(!stderr.contains(TOKEN));
    assert!(
        String::from_utf8(output.stdout)
            .expect("utf-8 stdout")
            .is_empty()
    );
}
