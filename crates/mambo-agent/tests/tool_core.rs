//! Integration tests for the T2 shared tool core: structured result envelopes,
//! workspace containment, head+tail truncation, the tool registry, and its
//! dispatch from the unchanged T1 turn loop.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use reqwest::header::HeaderValue;
use serde_json::{Value, json};

use mambo_agent::config::{AgentConfig, Secret, StageHeaders};
use mambo_agent::events::{Event, EventSink};
use mambo_agent::gateway::{ChatTool, FunctionCall, FunctionDefinition, GatewayClient, ToolCall};
use mambo_agent::prompt::PromptPrefix;
use mambo_agent::protocol::{ProtocolLoop, Terminal};
use mambo_agent::tools::{
    DUPLICATE_TOOL_CODE, INVALID_ARGUMENTS_CODE, INVALID_TOOL_NAME_CODE, NOT_FOUND_CODE,
    PATH_OUTSIDE_WORKSPACE_CODE, T2_TOOL_NAMES, Tool, ToolDispatcher, ToolError, ToolRegistry,
    ToolResultEnvelope, UNKNOWN_TOOL_CODE, WORKSPACE_INVALID_CODE, WorkspaceContainment,
    compile_glob_matcher, truncate_head_tail,
};

const TEST_TOKEN: &str = "test-placeholder";
static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let mut root = std::env::temp_dir();
        root.push(format!(
            "mambo-tool-core-{label}-{}-{id}",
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

    fn write(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent directory");
        }
        std::fs::write(&path, content).expect("write fixture file");
        path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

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

struct TestTool {
    name: &'static str,
    result: Result<String, ToolError>,
    calls: Option<Arc<Mutex<Vec<String>>>>,
}

impl Tool for TestTool {
    fn name(&self) -> &str {
        self.name
    }

    fn schema(&self) -> ChatTool {
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: self.name.to_owned(),
                description: Some(format!("test tool {}", self.name)),
                parameters: json!({"type": "object"}),
            },
        }
    }

    fn execute(&self, arguments: &Value) -> Result<String, ToolError> {
        if let Some(calls) = &self.calls {
            calls
                .lock()
                .expect("calls lock")
                .push(format!("{}:{arguments}", self.name));
        }
        self.result.clone()
    }
}

fn test_tool(
    name: &'static str,
    result: Result<String, ToolError>,
    calls: Option<Arc<Mutex<Vec<String>>>>,
) -> Box<dyn Tool> {
    Box::new(TestTool {
        name,
        result,
        calls,
    })
}

fn test_config(base_url: &str, max_turns: u32, max_tool_output_bytes: u64) -> AgentConfig {
    AgentConfig {
        gateway_base_url: base_url.to_owned(),
        model: "test-model".to_owned(),
        lease_token: Secret::new(TEST_TOKEN).expect("valid secret"),
        stage_headers: StageHeaders {
            request_id: HeaderValue::from_static("req-1"),
            stage_id: HeaderValue::from_static("stage-1"),
            stage_name: HeaderValue::from_static("code"),
        },
        max_turns,
        max_context_tokens: 100_000,
        max_tool_output_bytes,
        compaction_threshold_pct: 75,
        command_timeout_seconds: 300,
        request_timeout_seconds: 5,
        workspace: PathBuf::from("/workspace"),
        instructions: "complete the task".to_owned(),
    }
}

#[test]
fn glob_matcher_accepts_list_files_patterns_and_rejects_malformed_patterns() {
    let matcher = compile_glob_matcher("src/**/*.rs").expect("valid glob");
    assert!(matcher.is_match("src/main.rs"));
    assert!(matcher.is_match("src/tools/mod.rs"));
    assert!(!matcher.is_match("docs/readme.md"));
    let error = compile_glob_matcher("[").expect_err("malformed glob rejected");
    assert_eq!(error.code, INVALID_ARGUMENTS_CODE);
}

#[test]
fn failure_envelope_serializes_to_the_contract_shape() {
    let envelope = ToolResultEnvelope::failure(PATH_OUTSIDE_WORKSPACE_CODE, "escaped");
    assert_eq!(
        envelope.to_json_string(),
        r#"{"ok":false,"error":{"code":"path_outside_workspace","message":"escaped"}}"#
    );
    assert_eq!(
        ToolResultEnvelope::success("done").to_json_string(),
        r#"{"ok":true,"content":"done"}"#
    );

    let mut registry = ToolRegistry::new(16_384);
    let payload = registry.dispatch(&tool_call("call_1", "read_file", "{}"));
    assert!(!payload.ok);
    assert_eq!(
        payload.content,
        r#"{"ok":false,"error":{"code":"unknown_tool","message":"tool 'read_file' is not registered"}}"#
    );
}

#[test]
fn truncate_head_tail_preserves_head_and_tail_with_exact_marker() {
    let head = "HEAD-";
    let tail = "-TAIL";
    let text = format!("{head}{}{tail}", "a".repeat(500));
    let capped = truncate_head_tail(&text, 100);

    assert!(capped.len() <= 100, "capped length {}", capped.len());
    assert!(capped.starts_with(head));
    assert!(capped.ends_with(tail));

    let marker_start = capped
        .find("[truncated ")
        .expect("truncated marker present");
    let marker_end = marker_start
        + capped[marker_start..]
            .find(" bytes]")
            .expect("marker end present")
        + " bytes]".len();
    let marker = &capped[marker_start..marker_end];
    let omitted: usize = marker
        .strip_prefix("[truncated ")
        .and_then(|rest| rest.strip_suffix(" bytes]"))
        .expect("marker format")
        .parse()
        .expect("omitted byte count is numeric");
    let kept = capped[..marker_start].len() + capped[marker_end..].len();
    assert_eq!(omitted, text.len() - kept);
    assert!(text.starts_with(&capped[..marker_start]));
    assert!(text.ends_with(&capped[marker_end..]));
    assert!(!capped[..marker_start].is_empty(), "head must be preserved");
    assert!(!capped[marker_end..].is_empty(), "tail must be preserved");
}

#[test]
fn truncate_head_tail_returns_text_unchanged_at_or_below_limit() {
    let text = "héllo world";
    assert_eq!(truncate_head_tail(text, text.len()), text);
    assert_eq!(truncate_head_tail(text, text.len() + 10), text);
    assert_eq!(truncate_head_tail("", 0), "");
    assert!(!truncate_head_tail(text, text.len()).contains("[truncated "));
}

#[test]
fn truncate_head_tail_respects_utf8_boundaries_and_never_exceeds_limit() {
    let text = "é世界-".repeat(80);
    for limit in [0usize, 1, 2, 5, 20, 21, 22, 23, 31, 40, 64, 99, 100, 257] {
        let capped = truncate_head_tail(&text, limit);
        assert!(
            capped.len() <= limit,
            "limit {limit} produced {} bytes",
            capped.len()
        );
    }

    let tricky = format!("a{}b", "é".repeat(50));
    let capped = truncate_head_tail(&tricky, 40);
    assert!(capped.len() <= 40);
    let marker_start = capped.find("[truncated ").expect("marker present");
    assert!(tricky.starts_with(&capped[..marker_start]));
    assert!(capped.ends_with('b'));

    // A limit too small to carry a marker still stays within the cap and
    // emits a valid UTF-8 prefix.
    let tiny = truncate_head_tail("ééé", 1);
    assert!(tiny.is_empty());
    let prefix = truncate_head_tail("abcédef", 4);
    assert_eq!(prefix, "abc");
}

#[test]
fn workspace_containment_resolves_existing_and_create_paths_inside_root() {
    let workspace = TempWorkspace::new("inside");
    let file = workspace.write("src/file.txt", "content");
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    assert_eq!(containment.root(), workspace.root());

    let existing = containment
        .resolve_existing(Path::new("src/file.txt"))
        .expect("existing inside");
    assert_eq!(existing, file);
    let dotted = containment
        .resolve_existing(Path::new("src/../src/file.txt"))
        .expect("dot-dot staying inside");
    assert_eq!(dotted, file);
    let absolute = containment
        .resolve_existing(&file)
        .expect("absolute path inside");
    assert_eq!(absolute, file);

    let created = containment
        .resolve_for_create(Path::new("new/dir/file.txt"))
        .expect("create path");
    assert_eq!(created, workspace.root().join("new/dir/file.txt"));
    let created_dotdot = containment
        .resolve_for_create(Path::new("src/../new.txt"))
        .expect("create with dot-dot staying inside");
    assert_eq!(created_dotdot, workspace.root().join("new.txt"));
}

#[test]
fn workspace_containment_rejects_parent_escape_and_absolute_outside() {
    let workspace = TempWorkspace::new("escape");
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");

    for candidate in ["../outside.txt", "src/../../outside.txt", ".."] {
        let create_error = containment
            .resolve_for_create(Path::new(candidate))
            .expect_err("create escape rejected");
        assert_eq!(
            create_error.code, PATH_OUTSIDE_WORKSPACE_CODE,
            "create candidate {candidate}"
        );
        let existing_error = containment
            .resolve_existing(Path::new(candidate))
            .expect_err("existing escape rejected");
        assert_eq!(
            existing_error.code, PATH_OUTSIDE_WORKSPACE_CODE,
            "existing candidate {candidate}"
        );
    }

    let outside = std::env::temp_dir().join("mambo-tool-core-outside-absolute.txt");
    let create_error = containment
        .resolve_for_create(&outside)
        .expect_err("absolute outside create rejected");
    assert_eq!(create_error.code, PATH_OUTSIDE_WORKSPACE_CODE);
    let existing_error = containment
        .resolve_existing(&outside)
        .expect_err("absolute outside existing rejected");
    assert_eq!(existing_error.code, PATH_OUTSIDE_WORKSPACE_CODE);
}

#[cfg(unix)]
#[test]
fn workspace_containment_rejects_symlink_escapes_for_existing_and_create() {
    use std::os::unix::fs::symlink;

    let workspace = TempWorkspace::new("symlink");
    let outside = TempWorkspace::new("symlink-outside");
    let outside_file = outside.write("secret.txt", "secret");
    symlink(&outside_file, workspace.root().join("escape-file")).expect("outside file symlink");
    symlink(outside.root(), workspace.root().join("escape-dir")).expect("outside dir symlink");

    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    for candidate in ["escape-file", "escape-dir/secret.txt"] {
        let existing = containment
            .resolve_existing(Path::new(candidate))
            .expect_err("existing symlink escape rejected");
        assert_eq!(
            existing.code, PATH_OUTSIDE_WORKSPACE_CODE,
            "existing {candidate}"
        );
        let create = containment
            .resolve_for_create(Path::new(candidate))
            .expect_err("create symlink escape rejected");
        assert_eq!(
            create.code, PATH_OUTSIDE_WORKSPACE_CODE,
            "create {candidate}"
        );
    }
    let create_through = containment
        .resolve_for_create(Path::new("escape-dir/new-file.txt"))
        .expect_err("create through escaping symlink dir rejected");
    assert_eq!(create_through.code, PATH_OUTSIDE_WORKSPACE_CODE);

    let inside = workspace.write("inside.txt", "ok");
    symlink(&inside, workspace.root().join("inside-link")).expect("inside file symlink");
    assert_eq!(
        containment
            .resolve_existing(Path::new("inside-link"))
            .expect("inside symlink allowed"),
        inside
    );
    let inside_dir = workspace.root().join("real-dir");
    std::fs::create_dir_all(&inside_dir).expect("real dir");
    symlink(&inside_dir, workspace.root().join("dir-link")).expect("inside dir symlink");
    assert_eq!(
        containment
            .resolve_for_create(Path::new("dir-link/child.txt"))
            .expect("create through inside symlink allowed"),
        inside_dir.join("child.txt")
    );
}

#[cfg(unix)]
#[test]
fn workspace_containment_rejects_dangling_symlinks_fail_closed() {
    use std::os::unix::fs::symlink;

    let workspace = TempWorkspace::new("dangling");
    symlink(
        workspace.root().join("missing-target.txt"),
        workspace.root().join("dangling-link"),
    )
    .expect("dangling file symlink");
    symlink(
        workspace.root().join("missing-dir"),
        workspace.root().join("dangling-dir"),
    )
    .expect("dangling dir symlink");

    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    for candidate in ["dangling-link", "dangling-dir", "dangling-dir/child.txt"] {
        let existing = containment
            .resolve_existing(Path::new(candidate))
            .expect_err("existing dangling symlink rejected");
        assert_eq!(
            existing.code, PATH_OUTSIDE_WORKSPACE_CODE,
            "existing {candidate}"
        );
        let create = containment
            .resolve_for_create(Path::new(candidate))
            .expect_err("create dangling symlink rejected");
        assert_eq!(
            create.code, PATH_OUTSIDE_WORKSPACE_CODE,
            "create {candidate}"
        );
    }
}

#[test]
fn workspace_containment_reports_missing_paths_and_invalid_roots() {
    let workspace = TempWorkspace::new("missing");
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let missing = containment
        .resolve_existing(Path::new("absent.txt"))
        .expect_err("missing non-symlink path");
    assert_eq!(missing.code, NOT_FOUND_CODE);

    let escape_missing = containment
        .resolve_existing(Path::new("../absent.txt"))
        .expect_err("missing outside path still rejected as outside");
    assert_eq!(escape_missing.code, PATH_OUTSIDE_WORKSPACE_CODE);

    let invalid = WorkspaceContainment::new(&workspace.root().join("does-not-exist"))
        .expect_err("missing root rejected");
    assert_eq!(invalid.code, WORKSPACE_INVALID_CODE);
}

#[test]
fn registry_registers_and_dispatches_the_six_tools() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut registry = ToolRegistry::new(16_384);
    for name in T2_TOOL_NAMES {
        registry
            .register(test_tool(
                name,
                Ok(format!("result:{name}")),
                Some(Arc::clone(&calls)),
            ))
            .expect("register T2 tool");
    }
    let schema_names: Vec<String> = registry
        .schemas()
        .into_iter()
        .map(|schema| schema.function.name)
        .collect();
    assert_eq!(schema_names.len(), 6);
    for name in T2_TOOL_NAMES {
        assert!(schema_names.iter().any(|schema| schema == name));
    }

    for (index, name) in T2_TOOL_NAMES.iter().enumerate() {
        let payload = registry.dispatch(&tool_call(&format!("call_{index}"), name, r#"{"x":1}"#));
        assert!(payload.ok, "tool {name} should succeed");
        assert_eq!(payload.call_id, format!("call_{index}"));
        assert_eq!(payload.content, format!("result:{name}"));
        assert!(!payload.truncated);
        assert_eq!(payload.bytes, payload.content.len() as u64);
    }
    let recorded = calls.lock().expect("calls lock").clone();
    let expected: Vec<String> = T2_TOOL_NAMES
        .iter()
        .map(|name| format!("{name}:{{\"x\":1}}"))
        .collect();
    assert_eq!(recorded, expected);
}

#[test]
fn registry_rejects_unknown_and_duplicate_tool_names() {
    let mut registry = ToolRegistry::new(16_384);
    let unknown = registry
        .register(test_tool("apply_patch", Ok("x".to_owned()), None))
        .expect_err("non-T2 tool name rejected");
    assert_eq!(unknown.code, INVALID_TOOL_NAME_CODE);

    registry
        .register(test_tool("read_file", Ok("first".to_owned()), None))
        .expect("first registration");
    let duplicate = registry
        .register(test_tool("read_file", Ok("second".to_owned()), None))
        .expect_err("duplicate registration rejected");
    assert_eq!(duplicate.code, DUPLICATE_TOOL_CODE);
    assert!(registry.is_registered("read_file"));
    assert!(!registry.is_registered("write_file"));
}

#[test]
fn registry_returns_structured_failures_for_unknown_tools_and_malformed_arguments() {
    let mut registry = ToolRegistry::new(16_384);
    registry
        .register(test_tool("read_file", Ok("content".to_owned()), None))
        .expect("register read_file");

    let unknown = registry.dispatch(&tool_call("c1", "write_file", "{}"));
    assert!(!unknown.ok);
    assert_eq!(unknown.call_id, "c1");
    let parsed: Value = serde_json::from_str(&unknown.content).expect("failure is JSON");
    assert_eq!(parsed["ok"], false);
    assert_eq!(parsed["error"]["code"], UNKNOWN_TOOL_CODE);
    assert!(
        parsed["error"]["message"]
            .as_str()
            .expect("message string")
            .contains("write_file")
    );

    for (call_id, raw) in [
        ("c2", "{not json"),
        ("c3", "[]"),
        ("c4", ""),
        ("c5", "\"text\""),
    ] {
        let payload = registry.dispatch(&tool_call(call_id, "read_file", raw));
        assert!(!payload.ok, "raw arguments {raw:?} must fail");
        assert_eq!(payload.call_id, call_id);
        let parsed: Value = serde_json::from_str(&payload.content).expect("failure is JSON");
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["error"]["code"], INVALID_ARGUMENTS_CODE);
    }

    let mut failing = ToolRegistry::new(16_384);
    failing
        .register(test_tool(
            "edit_file",
            Err(ToolError::new("edit_not_unique", "target appears twice")),
            None,
        ))
        .expect("register edit_file");
    let payload = failing.dispatch(&tool_call("c6", "edit_file", r#"{"edits":[]}"#));
    assert!(!payload.ok);
    let parsed: Value = serde_json::from_str(&payload.content).expect("failure is JSON");
    assert_eq!(parsed["ok"], false);
    assert_eq!(parsed["error"]["code"], "edit_not_unique");
    assert_eq!(parsed["error"]["message"], "target appears twice");
}

#[test]
fn registry_keeps_failure_envelopes_valid_json_under_tight_caps() {
    let mut registry = ToolRegistry::new(96);
    let message = format!("HEAD{}TAIL", "m".repeat(200));
    registry
        .register(test_tool(
            "edit_file",
            Err(ToolError::new("edit_not_unique", message)),
            None,
        ))
        .expect("register edit_file");
    let payload = registry.dispatch(&tool_call("c1", "edit_file", "{}"));
    assert!(!payload.ok);
    assert!(payload.truncated);
    assert!(payload.content.len() <= 96);
    let parsed: Value =
        serde_json::from_str(&payload.content).expect("failure envelope remains JSON");
    assert_eq!(parsed["ok"], false);
    assert_eq!(parsed["error"]["code"], "edit_not_unique");
    let message = parsed["error"]["message"].as_str().expect("message string");
    assert!(message.starts_with("HEAD"));
    assert!(message.ends_with("TAIL"));
    assert!(message.contains("[truncated "));
}

#[test]
fn registry_caps_tool_results_at_the_configured_byte_limit() {
    let long = format!("HEAD{}TAIL", "z".repeat(200));
    let mut registry = ToolRegistry::new(64);
    registry
        .register(test_tool("read_file", Ok(long.clone()), None))
        .expect("register read_file");
    let payload = registry.dispatch(&tool_call("c1", "read_file", "{}"));
    assert!(payload.ok);
    assert!(payload.truncated);
    assert!(payload.content.len() <= 64);
    assert_eq!(payload.bytes, payload.content.len() as u64);
    assert!(payload.content.starts_with("HEAD"));
    assert!(payload.content.ends_with("TAIL"));
    assert!(payload.content.contains("[truncated "));

    let mut short = ToolRegistry::new(1024);
    short
        .register(test_tool("write_file", Ok("short".to_owned()), None))
        .expect("register write_file");
    let payload = short.dispatch(&tool_call("c2", "write_file", "{}"));
    assert!(payload.ok);
    assert!(!payload.truncated);
    assert_eq!(payload.content, "short");

    let config = test_config("http://127.0.0.1:1", 32, 64);
    let mut configured = ToolRegistry::from_config(&config);
    configured
        .register(test_tool("search_files", Ok(long), None))
        .expect("register search_files");
    let payload = configured.dispatch(&tool_call("c3", "search_files", "{}"));
    assert!(payload.truncated);
    assert!(payload.content.len() <= 64);
}

#[derive(Clone, Default)]
struct RecordingSink {
    events: Arc<Mutex<Vec<Event>>>,
}

impl EventSink for RecordingSink {
    fn emit(&mut self, event: &Event) -> io::Result<()> {
        self.events.lock().expect("events lock").push(event.clone());
        Ok(())
    }
}

struct FakeGateway {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<String>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl FakeGateway {
    fn spawn(bodies: Vec<String>) -> Self {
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
            let mut served = 0usize;
            while !shutdown_for_thread.load(Ordering::SeqCst) && served < bodies.len() {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
                        let body = &bodies[served];
                        let request = read_request(&mut stream);
                        requests_for_thread
                            .lock()
                            .expect("requests lock")
                            .push(request);
                        let wire = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = stream.write_all(wire.as_bytes());
                        let _ = stream.flush();
                        served += 1;
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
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

    fn requests(&self) -> Vec<String> {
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

fn read_request(stream: &mut TcpStream) -> String {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(_) => break,
        };
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(header_end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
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
    match raw.split_once("\r\n\r\n") {
        Some((_, body)) => body.to_owned(),
        None => String::new(),
    }
}

fn gateway_tool_call_response() -> String {
    let tool_calls: Vec<Value> = T2_TOOL_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            json!({
                "id": format!("call_{index}"),
                "type": "function",
                "function": {"name": name, "arguments": "{}"}
            })
        })
        .collect();
    json!({
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": tool_calls
            },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string()
}

fn gateway_completion_response() -> String {
    json!({
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "all done"},
            "finish_reason": "stop"
        }]
    })
    .to_string()
}

#[tokio::test]
async fn t2_registry_dispatch_is_invoked_from_the_t1_turn_loop() {
    let gateway = FakeGateway::spawn(vec![
        gateway_tool_call_response(),
        gateway_completion_response(),
    ]);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut registry = ToolRegistry::new(16_384);
    for name in T2_TOOL_NAMES {
        registry
            .register(test_tool(
                name,
                Ok(format!("result:{name}")),
                Some(Arc::clone(&calls)),
            ))
            .expect("register T2 tool");
    }
    let schemas = registry.schemas();
    assert_eq!(schemas.len(), 6);

    let config = test_config(&gateway.base_url(), 10, 16_384);
    let gateway_client = GatewayClient::new(&config).expect("gateway client");
    let prefix = PromptPrefix::new("system prompt", schemas, "complete the task");
    let sink = RecordingSink::default();
    let observed = Arc::clone(&sink.events);
    let mut session = ProtocolLoop::new(config, gateway_client, prefix, registry, sink);

    let terminal = session.run().await.expect("session run");
    match terminal {
        Terminal::Completed { turn, .. } => assert_eq!(turn, 2),
        other => panic!("expected completed terminal, got {other:?}"),
    }

    let recorded = calls.lock().expect("calls lock").clone();
    let expected: Vec<String> = T2_TOOL_NAMES
        .iter()
        .map(|name| format!("{name}:{{}}"))
        .collect();
    assert_eq!(recorded, expected, "all six tools dispatched from the loop");

    let events = observed.lock().expect("events lock").clone();
    let tool_names: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            Event::ToolCall { tool, .. } => Some(tool.clone()),
            _ => None,
        })
        .collect();
    let expected_names: Vec<String> = T2_TOOL_NAMES
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    assert_eq!(tool_names, expected_names);
    let results: Vec<(String, bool)> = events
        .iter()
        .filter_map(|event| match event {
            Event::ToolResult { call_id, ok, .. } => Some((call_id.clone(), *ok)),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 6);
    assert!(results.iter().all(|(_, ok)| *ok));
    assert!(matches!(events.last(), Some(Event::SessionEnd { .. })));

    let requests = gateway.requests();
    assert_eq!(requests.len(), 2);
    let first: Value = serde_json::from_str(&requests[0]).expect("first request JSON");
    let advertised: Vec<&str> = first["tools"]
        .as_array()
        .expect("tools advertised")
        .iter()
        .filter_map(|tool| tool["function"]["name"].as_str())
        .collect();
    assert_eq!(advertised.len(), 6);
    for name in T2_TOOL_NAMES {
        assert!(advertised.contains(&name), "schema for {name} advertised");
    }

    let second: Value = serde_json::from_str(&requests[1]).expect("second request JSON");
    let tool_messages: Vec<&Value> = second["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|message| message["role"] == "tool")
        .collect();
    assert_eq!(tool_messages.len(), 6);
    for (index, name) in T2_TOOL_NAMES.iter().enumerate() {
        let expected_content = format!("result:{name}");
        let expected_id = format!("call_{index}");
        assert!(
            tool_messages.iter().any(|message| {
                message["content"] == expected_content.as_str()
                    && message["tool_call_id"] == expected_id.as_str()
            }),
            "tool result for {name} fed back to the model"
        );
    }
}
