//! Deterministic automatic compaction tests: token estimation, threshold
//! boundaries, the pinned state block projection, cache-epoch rewrites,
//! verbatim preservation of the system prompt/task brief/recent turns, the
//! no-gateway-request compaction path, and the post-compaction growth guard.

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use reqwest::header::HeaderValue;
use serde_json::{Value, json};

use mambo_agent::compaction::{
    COMPACTION_THRESHOLD_PCT, CompactionController, CompactionTrigger, PINNED_STATE_MARKER,
    PINNED_STATE_PREVIEW_BYTES, PinnedStateBlock, TokenEstimator,
};
use mambo_agent::config::{AgentConfig, Secret, StageHeaders};
use mambo_agent::events::{Event, EventSink};
use mambo_agent::gateway::{FunctionCall, GatewayClient, ToolCall};
use mambo_agent::ledger::{ToolLedger, ToolLedgerEntry};
use mambo_agent::prompt::{Message, PromptPrefix};
use mambo_agent::protocol::{ProtocolLoop, Terminal};
use mambo_agent::redaction::Redactor;
use mambo_agent::tools::{ToolDispatcher, ToolResultEnvelope, ToolResultPayload};

const TEST_TOKEN: &str = "test-placeholder";

fn assistant(content: &str) -> Message {
    Message::Assistant {
        content: content.to_owned(),
        tool_calls: None,
    }
}

fn assistant_call(id: &str, name: &str, arguments: &str) -> Message {
    Message::Assistant {
        content: String::new(),
        tool_calls: Some(vec![ToolCall {
            id: id.to_owned(),
            kind: "function".to_owned(),
            function: FunctionCall {
                name: name.to_owned(),
                arguments: arguments.to_owned(),
            },
        }]),
    }
}

fn tool_message(id: &str, content: &str) -> Message {
    Message::Tool {
        content: content.to_owned(),
        tool_call_id: id.to_owned(),
    }
}

fn ledger_entry(
    call_id: &str,
    tool: &str,
    arguments: Value,
    ok: bool,
    content: &str,
) -> ToolLedgerEntry {
    ToolLedgerEntry {
        call_id: call_id.to_owned(),
        tool: tool.to_owned(),
        arguments,
        result: if ok {
            ToolResultEnvelope::success(content)
        } else {
            ToolResultEnvelope::failure("tool_error", content)
        },
    }
}

fn max_context_for_threshold(threshold: u64) -> u64 {
    let mut max = u64::try_from((u128::from(threshold) * 100).div_ceil(75)).unwrap_or(u64::MAX);
    while CompactionTrigger::new(max).threshold_tokens() < threshold {
        max += 1;
    }
    while max > 0 && CompactionTrigger::new(max - 1).threshold_tokens() >= threshold {
        max -= 1;
    }
    max
}

#[test]
fn token_estimator_matches_ceil_bytes_and_message_overhead() {
    assert_eq!(TokenEstimator::estimated_tokens(0, 0), 0);
    assert_eq!(TokenEstimator::estimated_tokens(1, 0), 1);
    assert_eq!(TokenEstimator::estimated_tokens(2, 0), 1);
    assert_eq!(TokenEstimator::estimated_tokens(3, 0), 1);
    assert_eq!(TokenEstimator::estimated_tokens(4, 0), 2);
    assert_eq!(TokenEstimator::estimated_tokens(100, 3), 34 + 24);
    assert_eq!(TokenEstimator::estimated_tokens(100, 0), 34);

    let messages = vec![
        Message::User {
            content: "abc".to_owned(),
        },
        Message::Assistant {
            content: "def".to_owned(),
            tool_calls: None,
        },
    ];
    let total_bytes: u64 = messages
        .iter()
        .map(|message| message.canonical_bytes().len() as u64)
        .sum();
    assert_eq!(
        TokenEstimator::estimate_messages(&messages),
        TokenEstimator::estimated_tokens(total_bytes, messages.len() as u64)
    );

    let mut prefix = PromptPrefix::new("system", Vec::new(), "instructions");
    prefix.append_message(assistant("history"));
    let prefix_bytes: u64 = prefix
        .messages()
        .iter()
        .map(|message| message.canonical_bytes().len() as u64)
        .sum();
    assert_eq!(
        TokenEstimator::estimate_prefix(&prefix),
        TokenEstimator::estimated_tokens(prefix_bytes, 3)
    );
}

#[test]
fn compaction_trigger_is_strictly_above_the_75_percent_boundary() {
    let trigger = CompactionTrigger::new(100_000);
    assert_eq!(trigger.threshold_pct(), COMPACTION_THRESHOLD_PCT);
    assert_eq!(trigger.threshold_tokens(), 75_000);
    assert!(!trigger.should_trigger(75_000));
    assert!(!trigger.should_trigger(0));
    assert!(trigger.should_trigger(75_001));

    let floor_trigger = CompactionTrigger::new(101);
    assert_eq!(floor_trigger.threshold_tokens(), 75);
    assert!(!floor_trigger.should_trigger(75));
    assert!(floor_trigger.should_trigger(76));

    let custom = CompactionTrigger::with_threshold_pct(1_000, 60);
    assert_eq!(custom.threshold_tokens(), 600);
    assert!(!custom.should_trigger(600));
    assert!(custom.should_trigger(601));
    assert_eq!(
        CompactionTrigger::with_threshold_pct(100, 250).threshold_pct(),
        100
    );
}

#[test]
fn ledger_records_structured_envelopes_and_redacts_secrets() {
    let mut ledger = ToolLedger::new();
    let failure = ToolResultEnvelope::failure("path_outside_workspace", "escaped").to_json_string();
    let payload = ToolResultPayload::new("call_1", false, failure, false);
    ledger.record_payload("read_file", r#"{"path":"../x"}"#, &payload);

    let plain_payload = ToolResultPayload::new("call_2", true, "plain result", false);
    ledger.record_payload("read_file", r#"{"path":"src/lib.rs"}"#, &plain_payload);

    assert_eq!(ledger.len(), 2);
    assert_eq!(ledger.entries()[0].call_id, "call_1");
    assert_eq!(ledger.entries()[0].tool, "read_file");
    assert_eq!(ledger.entries()[0].arguments["path"], "../x");
    assert_eq!(
        ledger.entries()[0].result,
        ToolResultEnvelope::failure("path_outside_workspace", "escaped")
    );
    assert_eq!(
        ledger.entries()[1].result,
        ToolResultEnvelope::success("plain result")
    );

    let secret = Secret::new(TEST_TOKEN).expect("valid secret");
    let redactor = Redactor::new(&secret);
    let mut secret_ledger = ToolLedger::new();
    let secret_payload = ToolResultPayload::new(
        "call-3",
        true,
        ToolResultEnvelope::success(format!("output {TEST_TOKEN}")).to_json_string(),
        false,
    );
    secret_ledger.record_payload(
        "write_file",
        &format!(r#"{{"path":"src/{TEST_TOKEN}.rs"}}"#),
        &secret_payload,
    );
    let redacted = secret_ledger.entries()[0].redacted(&redactor);
    assert!(!redacted.call_id.contains(TEST_TOKEN));
    assert!(
        !redacted
            .result
            .content
            .as_deref()
            .unwrap_or("")
            .contains(TEST_TOKEN)
    );
    let mut redacted_ledger = ToolLedger::new();
    redacted_ledger.append(redacted);
    let statement = redactor.redact(&format!("said {TEST_TOKEN}"));
    let block = PinnedStateBlock::from_ledger(&redacted_ledger, 1, 0, Some(&statement));
    let rendered = block.render();
    assert!(
        !rendered.contains(TEST_TOKEN),
        "pinned state leaked secret: {rendered}"
    );
}

#[test]
fn pinned_state_block_is_deterministic_sorted_and_bounded() {
    let mut ledger = ToolLedger::new();
    ledger.append(ledger_entry(
        "c1",
        "write_file",
        json!({"path": "src/z.rs", "content": "z"}),
        true,
        "wrote src/z.rs",
    ));
    ledger.append(ledger_entry(
        "c2",
        "edit_file",
        json!({"edits": [
            {"path": "src/b.rs", "target": "x", "replacement": "y"},
            {"path": "src/a.rs", "target": "x", "replacement": "y"}
        ]}),
        true,
        "edited",
    ));
    ledger.append(ledger_entry(
        "c3",
        "edit_file",
        json!({"edits": [{"path": "src/failed.rs"}]}),
        false,
        "target not found",
    ));
    ledger.append(ledger_entry(
        "c4",
        "write_file",
        json!({"path": "src/a.rs", "content": "a"}),
        true,
        "wrote src/a.rs",
    ));
    for index in 1..=7 {
        let outcome = if index == 7 {
            "X".repeat(2_000)
        } else {
            format!("outcome-{index}")
        };
        ledger.append(ledger_entry(
            &format!("cmd-{index}"),
            "run_command",
            json!({"argv": ["cargo", "check", format!("step-{index}")]}),
            index % 2 == 1,
            &outcome,
        ));
    }

    let long_statement = "S".repeat(2_000);
    let first = PinnedStateBlock::from_ledger(&ledger, 3, 2, Some(&long_statement));
    let second = PinnedStateBlock::from_ledger(&ledger, 3, 2, Some(&long_statement));

    assert_eq!(first, second);
    assert_eq!(first.render(), second.render());
    assert_eq!(
        first.modified_files,
        vec!["src/a.rs", "src/b.rs", "src/z.rs"]
    );
    assert_eq!(first.recent_commands.len(), 5);
    assert_eq!(
        first.recent_commands[0].argv,
        vec!["cargo", "check", "step-3"]
    );
    assert!(first.recent_commands[0].ok);
    assert!(!first.recent_commands[1].ok);
    assert_eq!(
        first.recent_commands[4].outcome.len(),
        PINNED_STATE_PREVIEW_BYTES
    );
    assert!(first.recent_commands[4].outcome.contains("[truncated "));
    assert!(first.recent_commands[4].outcome.len() <= PINNED_STATE_PREVIEW_BYTES);
    let statement = first
        .last_assistant_statement
        .as_deref()
        .expect("statement");
    assert_eq!(statement.len(), PINNED_STATE_PREVIEW_BYTES);
    assert!(statement.contains("[truncated "));

    let rendered = first.render();
    assert!(rendered.starts_with(PINNED_STATE_MARKER));
    let parsed: Value = serde_json::from_str(
        rendered
            .strip_prefix(PINNED_STATE_MARKER)
            .expect("marker prefix")
            .trim_start(),
    )
    .expect("pinned state block is JSON");
    let mut keys: Vec<&str> = parsed
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "epoch",
            "kept_turns",
            "last_assistant_statement",
            "modified_files",
            "recent_commands",
        ],
        "pinned state block must carry only deterministic projected fields"
    );
    assert_eq!(parsed["epoch"], 3);
    assert_eq!(parsed["kept_turns"], 2);
    assert_eq!(
        parsed["modified_files"],
        json!(["src/a.rs", "src/b.rs", "src/z.rs"])
    );

    let mut reversed = ToolLedger::new();
    for entry in ledger.entries().iter().rev() {
        reversed.append(entry.clone());
    }
    assert_eq!(reversed.modified_files(), first.modified_files);
}

#[test]
fn compaction_preserves_prefix_and_recent_turns_and_emits_accurate_epoch() {
    let mut prefix = PromptPrefix::new("SYSTEM PROMPT", Vec::new(), "TASK BRIEF");
    prefix.append_message(assistant_call("call_1", "read_file", r#"{"path":"a"}"#));
    prefix.append_message(tool_message("call_1", "tool one"));
    prefix.append_message(assistant_call("call_2", "read_file", r#"{"path":"b"}"#));
    prefix.append_message(tool_message("call_2", "tool two"));
    prefix.append_message(assistant_call(
        "call_3",
        "write_file",
        r#"{"path":"src/main.rs"}"#,
    ));
    prefix.append_message(tool_message("call_3", "tool three"));
    prefix.append_message(assistant("final thought"));

    let old_history = prefix.history().to_vec();
    let prefix_bytes = prefix.prefix_bytes();
    let mut ledger = ToolLedger::new();
    ledger.append(ledger_entry(
        "call_3",
        "write_file",
        json!({"path": "src/main.rs", "content": "fn main() {}"}),
        true,
        "wrote src/main.rs",
    ));
    ledger.append(ledger_entry(
        "cmd-1",
        "run_command",
        json!({"argv": ["cargo", "test"]}),
        true,
        "all tests passed",
    ));

    let before = TokenEstimator::estimate_prefix(&prefix);
    assert!(before > 1);
    let max_context_tokens = max_context_for_threshold(before - 1);
    let trigger = CompactionTrigger::new(max_context_tokens);
    assert_eq!(trigger.threshold_tokens(), before - 1);
    let mut controller = CompactionController::new(trigger);

    let outcome = controller
        .maybe_compact(&mut prefix, &ledger, Some("final thought"))
        .expect("threshold exceeded");
    assert_eq!(outcome.new_epoch.epoch, 1);
    assert_eq!(outcome.new_epoch.before_tokens, before);
    assert_eq!(outcome.new_epoch.kept_turns, 2);
    assert_eq!(prefix.epoch(), 1);
    assert_eq!(prefix.system_prompt(), "SYSTEM PROMPT");
    assert_eq!(prefix.task_instructions(), "TASK BRIEF");
    assert_eq!(prefix.prefix_bytes(), prefix_bytes);

    let history = prefix.history();
    assert!(
        matches!(&history[0], Message::System { content } if content.starts_with(PINNED_STATE_MARKER))
    );
    assert_eq!(history.len(), 1 + 2 + 1);
    assert_eq!(&history[1..], &old_history[4..7]);
    assert!(
        !history
            .iter()
            .any(|message| message.content().contains("tool one")),
        "older turns must be dropped"
    );
    assert!(
        !history
            .iter()
            .any(|message| message.content().contains("tool two")),
        "turns older than KEEP_RECENT_TURNS must be dropped"
    );
    let pinned = PinnedStateBlock::from_ledger(&ledger, 1, 2, Some("final thought"));
    assert_eq!(history[0].content(), pinned.render());
    assert_eq!(outcome.pinned_state, pinned);
    assert_eq!(outcome.history, history);

    let after = TokenEstimator::estimate_prefix(&prefix);
    assert_eq!(outcome.new_epoch.after_tokens, after);
    assert!(after < before);

    let request = prefix.to_request("test-model");
    assert_eq!(request.messages.len(), 2 + history.len());
    assert_eq!(
        request.messages[0].content.as_deref(),
        Some("SYSTEM PROMPT")
    );
    assert_eq!(request.messages[1].content.as_deref(), Some("TASK BRIEF"));
    assert_eq!(
        request.messages[2].content.as_deref(),
        Some(history[0].content())
    );

    assert_eq!(
        outcome.event(7),
        Event::Compaction {
            turn: 7,
            epoch: 1,
            before_tokens: before,
            after_tokens: after,
            kept_turns: 2,
        }
    );
}

#[test]
fn compaction_drops_to_one_recent_turn_when_still_above_threshold() {
    let mut prefix = PromptPrefix::new("SYSTEM PROMPT", Vec::new(), "TASK BRIEF");
    prefix.append_message(assistant_call("call_1", "read_file", "{}"));
    prefix.append_message(tool_message("call_1", &"A".repeat(600)));
    prefix.append_message(assistant_call("call_2", "read_file", "{}"));
    prefix.append_message(tool_message("call_2", &"B".repeat(600)));
    prefix.append_message(assistant("most recent statement"));

    let ledger = ToolLedger::new();
    let trigger = CompactionTrigger::new(10);
    assert_eq!(trigger.threshold_tokens(), 7);
    let mut controller = CompactionController::new(trigger);

    let outcome = controller
        .maybe_compact(&mut prefix, &ledger, Some("most recent statement"))
        .expect("threshold exceeded");
    assert_eq!(outcome.new_epoch.kept_turns, 1);
    assert_eq!(outcome.pinned_state.kept_turns, 1);
    let history = prefix.history();
    assert_eq!(history.len(), 1 + 1);
    assert_eq!(history[1], assistant("most recent statement"));
    assert!(
        !history
            .iter()
            .any(|message| message.content().contains("AAAA"))
    );
    assert!(
        !history
            .iter()
            .any(|message| message.content().contains("BBBB"))
    );
    assert!(
        !history
            .iter()
            .any(|message| message.content().contains("call_2"))
    );
    assert!(outcome.new_epoch.after_tokens > trigger.threshold_tokens());
}

#[test]
fn compaction_with_no_assistant_turns_keeps_zero_turns() {
    let mut prefix = PromptPrefix::new("SYSTEM PROMPT", Vec::new(), "TASK BRIEF");
    prefix.append_message(Message::System {
        content: "orphan warning".to_owned(),
    });
    let ledger = ToolLedger::new();
    let mut controller = CompactionController::new(CompactionTrigger::new(1));

    let outcome = controller
        .maybe_compact(&mut prefix, &ledger, None)
        .expect("threshold exceeded");
    assert_eq!(outcome.new_epoch.kept_turns, 0);
    assert_eq!(prefix.history().len(), 1);
    assert!(
        prefix.history()[0]
            .content()
            .starts_with(PINNED_STATE_MARKER)
    );
}

#[test]
fn post_compaction_growth_guard_allows_one_compaction_per_growth_step() {
    let mut prefix = PromptPrefix::new("SYSTEM PROMPT", Vec::new(), "TASK BRIEF");
    prefix.append_message(assistant_call("call_1", "read_file", "{}"));
    prefix.append_message(tool_message("call_1", &"A".repeat(600)));
    prefix.append_message(assistant_call("call_2", "read_file", "{}"));
    prefix.append_message(tool_message("call_2", &"B".repeat(600)));
    let ledger = ToolLedger::new();
    let mut controller = CompactionController::new(CompactionTrigger::new(10));

    let first = controller
        .maybe_compact(&mut prefix, &ledger, None)
        .expect("first compaction");
    assert_eq!(first.new_epoch.epoch, 1);

    // Post-compaction estimate is still above threshold, but no new message
    // has been appended, so no second compaction may fire.
    assert_eq!(
        controller.maybe_compact(&mut prefix, &ledger, None),
        None,
        "growth guard must prevent a compaction loop"
    );

    prefix.append_message(assistant("new growth"));
    let second = controller
        .maybe_compact(&mut prefix, &ledger, Some("new growth"))
        .expect("compaction after growth");
    assert_eq!(second.new_epoch.epoch, 2);
    assert!(second.new_epoch.epoch > first.new_epoch.epoch);
}

struct FixedResultDispatcher {
    content: String,
    calls: Arc<Mutex<Vec<String>>>,
}

impl ToolDispatcher for FixedResultDispatcher {
    fn dispatch(&mut self, call: &ToolCall) -> ToolResultPayload {
        self.calls.lock().expect("calls lock").push(call.id.clone());
        ToolResultPayload::new(call.id.clone(), true, self.content.clone(), false)
    }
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

fn test_config(base_url: &str, max_context_tokens: u64) -> AgentConfig {
    AgentConfig {
        gateway_base_url: base_url.to_owned(),
        model: "test-model".to_owned(),
        lease_token: Secret::new(TEST_TOKEN).expect("valid secret"),
        stage_headers: StageHeaders {
            request_id: HeaderValue::from_static("req-1"),
            stage_id: HeaderValue::from_static("stage-1"),
            stage_name: HeaderValue::from_static("code"),
        },
        max_turns: 10,
        max_context_tokens,
        max_tool_output_bytes: 16_384,
        compaction_threshold_pct: 75,
        command_timeout_seconds: 300,
        request_timeout_seconds: 5,
        workspace: PathBuf::from("/workspace"),
        instructions: "complete the task".to_owned(),
    }
}

fn tool_call_response(id: &str) -> String {
    json!({
        "choices": [{
            "index": 0,
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": [{
                    "id": id,
                    "type": "function",
                    "function": {"name": "read_file", "arguments": "{}"}
                }]
            },
            "finish_reason": "tool_calls"
        }],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
    })
    .to_string()
}

fn final_response(content: &str) -> String {
    json!({
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop"
        }],
        "usage": {"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15}
    })
    .to_string()
}

#[tokio::test]
async fn protocol_loop_compacts_without_a_gateway_request_and_emits_accurate_event() {
    let system = "S".repeat(200);
    let task = "T".repeat(200);
    let result_text = "R".repeat(400);
    let gateway = FakeGateway::spawn(vec![
        tool_call_response("call_1"),
        tool_call_response("call_2"),
        tool_call_response("call_3"),
        final_response("done"),
    ]);

    let mut before_prefix = PromptPrefix::new(system.clone(), Vec::new(), task.clone());
    let mut before_two_prefix = PromptPrefix::new(system.clone(), Vec::new(), task.clone());
    for id in ["call_1", "call_2", "call_3"] {
        before_prefix.append_message(assistant_call(id, "read_file", "{}"));
        before_prefix.append_message(tool_message(id, &result_text));
        if id != "call_3" {
            before_two_prefix.append_message(assistant_call(id, "read_file", "{}"));
            before_two_prefix.append_message(tool_message(id, &result_text));
        }
    }
    let expected_before = TokenEstimator::estimate_prefix(&before_prefix);
    let expected_two_turns = TokenEstimator::estimate_prefix(&before_two_prefix);
    assert!(expected_two_turns < expected_before);
    let threshold = expected_before - 1;
    assert!(expected_two_turns <= threshold);
    let max_context_tokens = max_context_for_threshold(threshold);
    assert_eq!(
        CompactionTrigger::new(max_context_tokens).threshold_tokens(),
        threshold
    );

    let mut expected_after_prefix = PromptPrefix::new(system.clone(), Vec::new(), task.clone());
    let pinned = PinnedStateBlock::from_ledger(&ToolLedger::new(), 1, 2, None);
    expected_after_prefix.append_message(Message::System {
        content: pinned.render(),
    });
    expected_after_prefix.append_message(assistant_call("call_2", "read_file", "{}"));
    expected_after_prefix.append_message(tool_message("call_2", &result_text));
    expected_after_prefix.append_message(assistant_call("call_3", "read_file", "{}"));
    expected_after_prefix.append_message(tool_message("call_3", &result_text));
    let expected_after = TokenEstimator::estimate_prefix(&expected_after_prefix);

    let config = test_config(&gateway.base_url(), max_context_tokens);
    let client = GatewayClient::new(&config).expect("gateway client");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let dispatcher = FixedResultDispatcher {
        content: result_text.clone(),
        calls: Arc::clone(&calls),
    };
    let sink = RecordingSink::default();
    let observed = Arc::clone(&sink.events);
    let prefix = PromptPrefix::new(system.clone(), Vec::new(), task.clone());
    let mut session = ProtocolLoop::new(config, client, prefix, dispatcher, sink);

    let terminal = session.run().await.expect("session run");
    match terminal {
        Terminal::Completed { turn, .. } => assert_eq!(turn, 4),
        other => panic!("expected completed terminal, got {other:?}"),
    }

    let requests = gateway.requests();
    assert_eq!(
        requests.len(),
        4,
        "compaction must not issue a gateway request"
    );
    assert_eq!(session.ledger().len(), 3, "ledger records each tool call");
    assert_eq!(session.prefix().epoch(), 1);

    let events = observed.lock().expect("events lock").clone();
    let compactions: Vec<&Event> = events
        .iter()
        .filter(|event| matches!(event, Event::Compaction { .. }))
        .collect();
    assert_eq!(compactions.len(), 1);
    assert_eq!(
        *compactions[0],
        Event::Compaction {
            turn: 4,
            epoch: 1,
            before_tokens: expected_before,
            after_tokens: expected_after,
            kept_turns: 2,
        }
    );

    let fourth: Value = serde_json::from_str(&requests[3]).expect("fourth request JSON");
    let messages = fourth["messages"].as_array().expect("messages array");
    assert_eq!(messages.len(), 7);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[0]["content"], system);
    assert_eq!(messages[1]["role"], "user");
    assert_eq!(messages[1]["content"], task);
    assert_eq!(messages[2]["role"], "system");
    assert!(
        messages[2]["content"]
            .as_str()
            .is_some_and(|content| content.starts_with(PINNED_STATE_MARKER))
    );
    let call_ids: Vec<&str> = messages
        .iter()
        .filter_map(|message| message["tool_calls"][0]["id"].as_str())
        .collect();
    assert_eq!(call_ids, vec!["call_2", "call_3"]);
    assert!(
        !requests[3].contains("call_1"),
        "older turn must be dropped"
    );
    let tool_contents: Vec<&str> = messages
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str())
        .collect();
    assert_eq!(
        tool_contents,
        vec![result_text.as_str(), result_text.as_str()]
    );
}

#[tokio::test]
async fn protocol_loop_honors_the_growth_guard_across_turns() {
    let system = "S".repeat(200);
    let task = "T".repeat(200);
    let result_text = "R".repeat(400);
    let gateway = FakeGateway::spawn(vec![
        tool_call_response("call_1"),
        tool_call_response("call_2"),
        final_response("done"),
    ]);
    let config = test_config(&gateway.base_url(), 10);
    let client = GatewayClient::new(&config).expect("gateway client");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let dispatcher = FixedResultDispatcher {
        content: result_text,
        calls,
    };
    let sink = RecordingSink::default();
    let observed = Arc::clone(&sink.events);
    let prefix = PromptPrefix::new(system, Vec::new(), task);
    let mut session = ProtocolLoop::new(config, client, prefix, dispatcher, sink);

    let terminal = session.run().await.expect("session run");
    match terminal {
        Terminal::Completed { turn, .. } => assert_eq!(turn, 3),
        other => panic!("expected completed terminal, got {other:?}"),
    }
    assert_eq!(gateway.requests().len(), 3);
    assert_eq!(session.prefix().epoch(), 2);

    let events = observed.lock().expect("events lock").clone();
    let compaction_indices: Vec<usize> = events
        .iter()
        .enumerate()
        .filter_map(|(index, event)| matches!(event, Event::Compaction { .. }).then_some(index))
        .collect();
    assert_eq!(compaction_indices.len(), 2);
    let threshold = CompactionTrigger::new(10).threshold_tokens();
    for (event_index, expected_turn, expected_epoch) in
        [(compaction_indices[0], 2, 1), (compaction_indices[1], 3, 2)]
    {
        match &events[event_index] {
            Event::Compaction {
                turn,
                epoch,
                before_tokens,
                after_tokens,
                kept_turns,
            } => {
                assert_eq!(*turn, expected_turn);
                assert_eq!(*epoch, expected_epoch);
                assert_eq!(*kept_turns, 1);
                assert!(*before_tokens > threshold);
                assert!(
                    *after_tokens > threshold,
                    "post-compaction estimate still exceeds the threshold"
                );
            }
            other => panic!("expected compaction event, got {other:?}"),
        }
    }
    assert!(
        events.windows(2).all(|pair| !matches!(
            (&pair[0], &pair[1]),
            (Event::Compaction { .. }, Event::Compaction { .. })
        )),
        "compaction must never loop without new growth: {events:?}"
    );
    assert!(matches!(
        events[compaction_indices[0] - 1],
        Event::ToolResult { .. }
    ));
    assert!(matches!(
        events[compaction_indices[1] - 1],
        Event::ToolResult { .. }
    ));
    assert!(
        session
            .ledger()
            .entries()
            .iter()
            .all(|entry| entry.tool == "read_file")
    );
}
