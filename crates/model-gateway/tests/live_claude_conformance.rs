//! Live-runtime conformance probe (SALSA-3-31 AC9): the pinned Claude Code
//! runtime (2.1.331), launched with the exact permitted headless invocation
//! from the capture procedure and pointed at a locally running facade,
//! completes one full Messages turn against a stub Anthropic upstream —
//! proving the frozen `claude-2.1.331-messages-sse-v1` profile serves the
//! live binary, not just the committed fixture.
//!
//! `#[ignore]`d (the same opt-in convention as `live_codex_conformance`):
//! requires the pinned runtime binary on the host — at
//! `$SALSA_CLAUDE_RUNTIME_BIN`, or the operator-pinned default
//! `~/.salsa-runtimes/claude-code-2.1.331/claude-darwin-arm64`. Run with:
//! `cargo test -p model-gateway --test live_claude_conformance -- --ignored --nocapture`
//!
//! The runtime's nonessential probes (`/v1/me`, token counting, …) 404 at
//! the facade; that is expected and harmless (ticket §1b): the only route
//! the turn needs is the frozen `/v1/messages` profile.

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use model_gateway::{
    AnthropicMessagesClient, AttributionRow, AttributionStore, FacadeHandle, FacadeIdentity,
    Gateway, InMemoryDailySpendLedger, NoopSpanSink, OpenAiCompatibleClient, RoutingTable,
    StageBudget, StoreFuture,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// The stub assistant text the agent must print to prove the turn completed.
const STUB_TEXT: &str = "CAPTURE OK";

#[derive(Default)]
struct MemoryStore(Mutex<Vec<AttributionRow>>);

impl AttributionStore for MemoryStore {
    fn write<'a>(&'a self, row: &'a AttributionRow) -> StoreFuture<'a> {
        Box::pin(async move {
            self.0.lock().expect("memory store mutex").push(row.clone());
            Ok(())
        })
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// The pinned runtime binary: `$SALSA_CLAUDE_RUNTIME_BIN` when set, else
/// the operator-pinned install location from the capture procedure.
fn runtime_binary() -> PathBuf {
    if let Ok(path) = std::env::var("SALSA_CLAUDE_RUNTIME_BIN") {
        return PathBuf::from(path);
    }
    let home = std::env::var("HOME").expect("HOME is set");
    Path::new(&home).join(".salsa-runtimes/claude-code-2.1.331/claude-darwin-arm64")
}

/// The exact conformant Messages SSE reply shape the capture listener
/// hand-authored (claude-capture `DEFAULT_SSE`): `message_start` carries
/// the authoritative input usage, the final `message_delta` the
/// authoritative output usage.
fn stub_sse_body() -> String {
    [
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_stub\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"stub-model\",\"content\":[],\"stop_reason\":null,\"stop_sequence\":null,\"usage\":{\"input_tokens\":64,\"cache_creation_input_tokens\":0,\"cache_read_input_tokens\":0,\"output_tokens\":1}}}\n\n".to_owned(),
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n".to_owned(),
        "event: ping\ndata: {\"type\": \"ping\"}\n\n".to_owned(),
        format!("event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{STUB_TEXT}\"}}}}\n\n"),
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n".to_owned(),
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":5}}\n\n".to_owned(),
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n".to_owned(),
    ]
    .concat()
}

/// A loopback stub upstream serving the canned Messages SSE stream for
/// every connection, for the facade's Anthropic client to call.
async fn stub_upstream() -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind stub upstream");
    let address = listener.local_addr().expect("stub upstream address");
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut request_bytes = Vec::new();
                let mut buffer = [0_u8; 8192];
                loop {
                    let Ok(read) = stream.read(&mut buffer).await else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    request_bytes.extend_from_slice(&buffer[..read]);
                    if let Some(headers_end) = request_bytes
                        .windows(4)
                        .position(|part| part == b"\r\n\r\n")
                    {
                        let headers = String::from_utf8_lossy(&request_bytes[..headers_end]);
                        let content_length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .unwrap_or(0);
                        if request_bytes.len() >= headers_end + 4 + content_length {
                            break;
                        }
                    }
                }
                let body = stub_sse_body();
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes()).await;
            });
        }
    });
    format!("http://{address}")
}

/// AC9: one full live turn — facade gates + frozen Messages parse + model
/// splice + budget admission + stub-upstream SSE relay — and the pinned
/// runtime exits without a wire error, printing the stubbed assistant text.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the pinned Claude Code 2.1.331 runtime binary on the host"]
async fn pinned_claude_completes_a_turn_against_the_messages_facade() {
    let binary = runtime_binary();
    assert!(
        binary.is_file(),
        "pinned runtime binary not found at {} (set SALSA_CLAUDE_RUNTIME_BIN)",
        binary.display()
    );

    let upstream_base_url = stub_upstream().await;
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        RoutingTable::load(workspace_root().join("config/routing.v2.toml"))
            .expect("routing table loads"),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "unused-key", Duration::from_secs(60))
            .expect("provider client"),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    )
    .with_anthropic_provider(
        AnthropicMessagesClient::new(upstream_base_url, "stub-key", Duration::from_secs(60))
            .expect("anthropic client"),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds loopback");
    let identity = FacadeIdentity {
        request_id: "live-claude-conformance-req".to_owned(),
        stage_id: "live-claude-conformance-stage".to_owned(),
        stage_name: "code".to_owned(),
    };
    let registration = facade
        .register(
            identity.clone(),
            StageBudget {
                cost_usd: 2.0,
                wall_time_seconds: 300,
                max_agent_turns: 8,
            },
            15.0,
            1,
        )
        .await
        .expect("registration admits");

    // The runtime derives `{ANTHROPIC_BASE_URL}/v1/messages?beta=true`
    // itself: the base URL carries NO `/v1` suffix.
    let base_url = format!("http://{}", facade.local_addr());
    let custom_headers = format!(
        "x-salsa-request-id: {}\nx-salsa-stage-id: {}\nx-salsa-stage-name: {}",
        identity.request_id, identity.stage_id, identity.stage_name
    );
    // The permitted headless invocation from the capture procedure /
    // authorization report, with the registration token as the bearer and
    // the identity headers via ANTHROPIC_CUSTOM_HEADERS. The cwd must exist
    // and be writable; use a workspace-target scratch directory.
    let cwd = workspace_root().join("target/claude-live-cwd");
    std::fs::create_dir_all(&cwd).expect("create live cwd");
    let mut command = Command::new(&binary);
    command
        .current_dir(&cwd)
        .env_remove("ANTHROPIC_API_KEY")
        .env("ANTHROPIC_BASE_URL", &base_url)
        .env("ANTHROPIC_AUTH_TOKEN", &registration.token)
        .env("ANTHROPIC_CUSTOM_HEADERS", &custom_headers)
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("DISABLE_TELEMETRY", "1")
        .env("DISABLE_ERROR_REPORTING", "1")
        .env("DISABLE_UPDATES", "1")
        .arg("-p")
        .arg("--bare")
        .arg("--dangerously-skip-permissions")
        .arg("--output-format")
        .arg("stream-json")
        .arg("--verbose")
        .arg("--no-session-persistence")
        .arg("--max-turns")
        .arg("1")
        .arg("Reply with exactly the words CAPTURE OK and nothing else.");

    println!(
        "live probe invocation: {} -p --bare --dangerously-skip-permissions \
         --output-format stream-json --verbose --no-session-persistence \
         --max-turns 1 '<prompt>' (ANTHROPIC_BASE_URL={base_url}, token redacted)",
        binary.display()
    );

    let output = tokio::task::spawn_blocking(move || command.output())
        .await
        .expect("join runtime")
        .expect("spawn runtime");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    println!("live probe status: {:?}", output.status);
    println!("live probe stdout:\n{stdout}");
    println!("live probe stderr:\n{stderr}");

    assert!(
        output.status.success(),
        "the pinned runtime must exit successfully; stderr:\n{stderr}"
    );
    assert!(
        stdout.contains(STUB_TEXT),
        "the agent must print the stubbed assistant text"
    );

    // The turn went through the admitted session: usage from the stub's
    // message_start/message_delta events was attributed.
    let rows = store.0.lock().expect("rows").clone();
    assert!(!rows.is_empty(), "at least one attributed model call");
    assert_eq!(rows[0].invocation.input_tokens, 64);
    assert_eq!(rows[0].invocation.output_tokens, 5);

    let report = facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert!(report.requests_served >= 1);
    facade.shutdown().await;
}
