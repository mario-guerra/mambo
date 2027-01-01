//! Process-level tests for the verified model-gateway budget-stop mapping
//! (MAMBO-40175-03-F2).
//!
//! The committed fixture `tests/fixtures/budget-stop.json` is the single
//! binding source for the verified facade response shape (also asserted by
//! the gateway emitter test in `crates/model-gateway/src/handler.rs`). These
//! tests run the real `mambo-agent` binary against a loopback fake gateway
//! and assert that only the verified shape maps to a terminal
//! `error{code:"budget_stop"}` JSONL line with a non-zero exit.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};

const TOKEN: &str = "test-placeholder";
const BUDGET_STOP_FIXTURE: &str = include_str!("fixtures/budget-stop.json");

fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_mambo-agent")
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
            402 => "Payment Required",
            429 => "Too Many Requests",
            500 => "Internal Server Error",
            _ => "Unknown",
        };
        Self {
            status_line: format!("{status} {reason}"),
            content_type: content_type.to_owned(),
            body: body.into(),
        }
    }
}

#[derive(Clone)]
struct RecordedRequest {
    headers: Vec<(String, String)>,
}

impl RecordedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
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
    requests
        .lock()
        .expect("requests lock")
        .push(read_request(&mut stream));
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
    let head = String::from_utf8_lossy(&buffer)
        .split("\r\n\r\n")
        .next()
        .unwrap_or_default()
        .to_owned();
    let headers = head
        .lines()
        .skip(1)
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_owned(), value.trim().to_owned()))
        })
        .collect();
    RecordedRequest { headers }
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

struct Run {
    success: bool,
    exit_code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run_binary(gateway: &FakeGateway) -> Run {
    let output = Command::new(binary())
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
        .output()
        .expect("run mambo-agent");
    Run {
        success: output.status.success(),
        exit_code: output.status.code(),
        stdout: String::from_utf8(output.stdout).expect("utf-8 stdout"),
        stderr: String::from_utf8(output.stderr).expect("utf-8 stderr"),
    }
}

fn events(stdout: &str) -> Vec<Value> {
    let events: Vec<Value> = stdout
        .lines()
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|e| panic!("bad JSONL {line:?}: {e}"))
        })
        .collect();
    assert!(!events.is_empty(), "no JSONL events emitted");
    events
}

fn assert_error_exit(output: &Run, expected_code: &str) -> Vec<Value> {
    assert!(
        !output.success,
        "expected non-zero exit, stdout: {:?}",
        output.stdout
    );
    assert_eq!(
        output.exit_code,
        Some(1),
        "error termination must exit with code 1, stderr: {:?}",
        output.stderr
    );
    let events = events(&output.stdout);
    let terminal = events.last().expect("terminal event");
    assert_eq!(terminal["type"], "error");
    assert_eq!(terminal["code"], expected_code);
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event["type"].as_str(), Some("session_end" | "error")))
            .count(),
        1,
        "exactly one terminal line: {events:?}"
    );
    events
}

fn assert_called_with_stage_contract(gateway: &FakeGateway) {
    let requests = gateway.requests();
    assert_eq!(requests.len(), 1, "exactly one gateway call");
    let request = &requests[0];
    assert_eq!(
        request.header("authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    assert_eq!(request.header("x-mambo-request-id"), Some("req-1"));
    assert_eq!(request.header("x-mambo-stage-id"), Some("stage-1"));
    assert_eq!(request.header("x-mambo-stage-name"), Some("code"));
}

fn fixture() -> Value {
    serde_json::from_str(BUDGET_STOP_FIXTURE).expect("budget-stop fixture is valid JSON")
}

#[test]
fn verified_budget_stop_fixture_maps_to_terminal_budget_stop_with_nonzero_exit() {
    let fixture = fixture();
    let status = u16::try_from(fixture["status"].as_u64().expect("numeric status"))
        .expect("status fits u16");
    let content_type = fixture["content_type"]
        .as_str()
        .expect("fixture content type");
    let body = fixture["body"].as_str().expect("fixture body");
    assert_eq!(status, 429);
    assert_eq!(content_type, "text/plain; charset=utf-8");
    assert!(body.starts_with("budget enforcement stopped invocation: "));

    let gateway = FakeGateway::spawn(vec![ScriptedResponse::new(status, content_type, body)]);
    let output = run_binary(&gateway);
    let events = assert_error_exit(&output, "budget_stop");
    let terminal = events.last().expect("terminal event");
    assert_eq!(terminal["type"], "error");
    assert_eq!(terminal["code"], "budget_stop");
    assert!(
        terminal["message"]
            .as_str()
            .is_some_and(|message| !message.is_empty()),
        "error line must carry a message: {terminal:?}"
    );
    assert!(!output.stdout.contains(TOKEN));
    assert!(!output.stderr.contains(TOKEN));
    assert_called_with_stage_contract(&gateway);
}

#[test]
fn placeholder_and_neighbouring_shapes_do_not_map_to_budget_stop() {
    let fixture = fixture();
    let verified_body = fixture["body"].as_str().expect("fixture body");

    let cases = [
        // The old placeholder status alone is not the verified shape.
        (
            ScriptedResponse::new(402, "text/plain; charset=utf-8", verified_body),
            "402 with the verified body",
        ),
        (
            ScriptedResponse::new(500, "text/plain; charset=utf-8", verified_body),
            "500 with the verified body",
        ),
        // The old placeholder JSON shapes are no longer accepted.
        (
            ScriptedResponse::new(
                429,
                "application/json",
                r#"{"error":{"code":"budget_stop","message":"stage budget exhausted"}}"#,
            ),
            "placeholder JSON on 429",
        ),
        (
            ScriptedResponse::new(429, "application/json", r#"{"budget_stop":true}"#),
            "placeholder budget_stop flag on 429",
        ),
        // The discriminator prefix requires a budget-stop variant name.
        (
            ScriptedResponse::new(
                429,
                "text/plain; charset=utf-8",
                "budget enforcement stopped invocation: ",
            ),
            "empty budget-stop discriminator",
        ),
        (
            ScriptedResponse::new(429, "text/plain; charset=utf-8", "rate limited"),
            "unrelated 429 plain text",
        ),
    ];

    for (response, label) in cases {
        let gateway = FakeGateway::spawn(vec![response]);
        let output = run_binary(&gateway);
        assert_error_exit(&output, "protocol");
        assert_called_with_stage_contract(&gateway);
        assert!(!output.stdout.contains(TOKEN), "case {label}");
    }
}

#[test]
fn a_successful_chat_completion_is_not_misclassified_as_budget_stop() {
    let body = json!({
        "id": "chatcmpl-1",
        "model": "test-model",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "done"},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 3, "completion_tokens": 1, "total_tokens": 4}
    })
    .to_string();
    let gateway = FakeGateway::spawn(vec![ScriptedResponse::new(200, "application/json", body)]);
    let output = run_binary(&gateway);
    assert!(output.success, "expected exit 0: {:?}", output.stderr);
    let events = events(&output.stdout);
    let terminal = events.last().expect("terminal event");
    assert_eq!(terminal["type"], "session_end");
    assert_eq!(terminal["reason"], "completed");
    assert_called_with_stage_contract(&gateway);
}
