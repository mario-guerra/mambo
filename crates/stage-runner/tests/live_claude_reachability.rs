//! Live Plane-A Claude-harness reachability (SALSA-3-32, opt-in tier):
//! the pinned sandbox image's SECOND agent runtime (Claude Code 2.1.331),
//! launched through the REAL sandbox lifecycle with the adapter's exact
//! argv ([`claude_exec_argv`]) and env-only transport
//! ([`claude_facade_environment`]), completes one full Messages turn
//! through the stage proxy against a stub Anthropic upstream and exits
//! without a network error. The Codex twin is
//! `live_gateway_reachability.rs`; the Messages stub is the capture-frozen
//! shape from `model-gateway/tests/live_claude_conformance.rs`.
//!
//! `#[ignore]`d: requires Docker and a Plane A sandbox image built from
//! the SALSA-3-32 Dockerfile (which ships `/usr/local/bin/claude`),
//! pinned in `config/plane-a.toml`. Run with:
//! `cargo test -p stage-runner --test live_claude_reachability -- --ignored --nocapture`
//!
//! Output never prints bearer tokens or environment values: Claude
//! transport is environment-only, so argv is safe to log verbatim.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use model_gateway::{
    AnthropicMessagesClient, AttributionRow, AttributionStore, FacadeHandle, FacadeIdentity,
    Gateway, InMemoryDailySpendLedger, NoopSpanSink, OpenAiCompatibleClient, RoutingTable,
    StageBudget, StoreFuture,
};
use sandbox::{GatewayEndpoint, load_config, provision_workspace};
use stage_runner::adapters::{StageIdentityValues, claude_exec_argv, claude_facade_environment};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// The stub assistant text the agent must print to prove the turn completed.
const STUB_TEXT: &str = "hi from the messages stub";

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

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .to_path_buf()
}

/// The exact conformant Messages SSE reply the SALSA-3-31 capture froze:
/// `message_start` carries the authoritative input usage, the final
/// `message_delta` the authoritative output usage.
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

fn git_in(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Unique, docker-safe stage identity per test process.
fn unique_identity() -> (String, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    (
        format!("livec-{}", std::process::id()),
        format!("livecs-{nanos}"),
    )
}

/// One full live turn on the SECOND harness: the sandbox crate's launch
/// path (rendered proxy policy with the gateway allow, crate-owned proxy
/// environment), the adapter's exact Claude argv and env-only transport,
/// the facade's frozen `claude-2.1.331-messages-sse-v1` profile, and the
/// stub upstream — the pinned Claude runtime prints the stubbed assistant
/// text and exits without a network error.
#[test]
#[ignore = "requires a local Docker daemon and a Plane A image carrying the pinned Claude runtime (SALSA-3-32 Dockerfile)"]
fn pinned_claude_reaches_the_facade_through_the_sandbox_proxy() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    // Host-loopback facade over a stub Anthropic upstream — no external
    // LLM traffic. The OpenAI-compatible provider is unreachable on
    // purpose: this turn must ride the Messages profile only.
    let upstream_base_url = runtime.block_on(stub_upstream());
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        RoutingTable::load(repo_root().join("config/routing.v2.toml"))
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
    let facade = runtime
        .block_on(FacadeHandle::bind(
            gateway,
            "127.0.0.1:0".parse().expect("loopback addr"),
        ))
        .expect("facade binds loopback");
    let (request_id, stage_id) = unique_identity();
    let identity = FacadeIdentity {
        request_id: request_id.clone(),
        stage_id: stage_id.clone(),
        stage_name: "code".to_owned(),
    };
    let registration = runtime
        .block_on(facade.register(
            identity.clone(),
            StageBudget {
                cost_usd: 2.0,
                wall_time_seconds: 300,
                max_agent_turns: 8,
            },
            15.0,
            1,
        ))
        .expect("registration admits");

    // The container-visible gateway endpoint: the configured sandbox host
    // plus the facade's actual bound port.
    let config = load_config(&repo_root().join("config/plane-a.toml")).expect("config loads");
    let sandbox_host = config
        .gateway_sandbox_host()
        .expect("[gateway].sandbox_host configured")
        .to_owned();
    let facade_port = facade.local_addr().port();
    let endpoint =
        GatewayEndpoint::new(&sandbox_host, facade_port).expect("gateway endpoint is valid");

    // Minimal real repository + provisioned workspace for the sandbox.
    let temp = tempfile::tempdir().expect("tempdir");
    let repo = temp.path().join("source");
    fs::create_dir(&repo).expect("create repo dir");
    git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
    fs::write(repo.join("base.txt"), "base\n").expect("write base file");
    git_in(&repo, &["add", "."]);
    git_in(
        &repo,
        &[
            "-c",
            "user.name=mambo-live",
            "-c",
            "user.email=mambo-live@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "base commit",
        ],
    );
    let head = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .expect("git rev-parse");
    let pinned_base = String::from_utf8_lossy(&head.stdout).trim().to_owned();
    let workspace = provision_workspace(
        &temp.path().join("workspaces"),
        &repo,
        &pinned_base,
        &request_id,
        &stage_id,
    )
    .expect("workspace provisions");

    // REAL sandbox launch with the adapter's env-only Claude transport:
    // the lease-shaped `/v1` URL goes in, the runtime sees the origin.
    let lease_base_url = format!("http://{sandbox_host}:{facade_port}/v1");
    let environment = claude_facade_environment(
        &lease_base_url,
        &registration.token,
        &StageIdentityValues {
            request_id: request_id.clone(),
            stage_id: stage_id.clone(),
            stage_name: "code".to_owned(),
        },
        // MAMBO-3-56: the registration carries the pinned route model so
        // the runtime never assumes its built-in default.
        &registration.pinned_model,
    );
    let handle = sandbox::launch(
        &config,
        workspace,
        &request_id,
        &stage_id,
        "code",
        Duration::from_secs(120),
        &environment,
        Some(&endpoint),
    )
    .expect("sandbox launches with the gateway endpoint");

    let argv = claude_exec_argv(
        handle.container_name(),
        Some(1),
        "Reply with exactly the words hi from the messages stub and nothing else.",
    );
    // The invocation carries no credentials (transport is env-only), so
    // argv is safe to log verbatim.
    println!("live probe invocation: {}", argv.join(" "));

    let output = Command::new(&argv[0])
        .args(&argv[1..])
        .output()
        .expect("spawn docker exec");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    println!("live probe status: {:?}", output.status);
    println!("live probe stdout:\n{stdout}");
    println!("live probe stderr:\n{stderr}");

    // Tear the sandbox down before asserting so a failure never leaks
    // containers or networks.
    let destroy_result = sandbox::destroy(&handle);

    assert!(
        output.status.success(),
        "claude exec must exit successfully; stderr:\n{stderr}"
    );
    assert!(
        stdout.contains(STUB_TEXT) || stderr.contains(STUB_TEXT),
        "the agent must print the stubbed assistant text"
    );

    // The turn went through the admitted session: usage from the stub's
    // message_start/message_delta events was attributed under this stage
    // identity.
    let rows = store.0.lock().expect("rows").clone();
    assert!(!rows.is_empty(), "at least one attributed model call");
    assert_eq!(rows[0].invocation.input_tokens, 64);
    assert_eq!(rows[0].invocation.output_tokens, 5);

    let report = runtime
        .block_on(facade.revoke(&registration.registration_id))
        .expect("revocation report");
    assert!(report.requests_served >= 1);

    runtime.block_on(facade.shutdown());
    destroy_result.expect("sandbox teardown succeeds");
}
