//! Live Plane-A gateway-reachability conformance (SALSA-2-21 AC1): the
//! pinned sandbox image's agent, launched through the REAL sandbox
//! lifecycle (internal-only network + rendered proxy policy with the new
//! gateway allow), with the facade bound on host loopback and a stub
//! upstream, completes one full request/response turn through the stage
//! proxy and exits without a network error. This is the defect class
//! E2-20 exists for: SALSA-2-20 proved the wire profile with
//! `docker run --add-host`, not through the sandbox crate's proxy path.
//!
//! Mirrors `crates/model-gateway/tests/live_codex_conformance.rs`, but the
//! agent runs inside a sandbox the sandbox crate launched; it reaches the
//! facade as `http://<sandbox_host>:<facade_port>/v1` via the injected
//! (crate-owned) proxy environment.
//!
//! `#[ignore]`d: requires Docker and the pinned Plane A images
//! (`config/plane-a.toml`) in the local daemon. Run with:
//! `cargo test -p stage-runner --test live_gateway_reachability -- --ignored --nocapture`
//!
//! Output never prints bearer tokens or environment values: the token
//! travels only in the explicit container environment, never in argv.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use model_gateway::{
    AttributionRow, AttributionStore, FacadeHandle, FacadeIdentity, Gateway,
    InMemoryDailySpendLedger, NoopSpanSink, OpenAiCompatibleClient, RoutingTable, StageBudget,
    StoreFuture,
};
use sandbox::{GatewayEndpoint, load_config, provision_workspace};
use stage_runner::adapters::{StageIdentityValues, codex_exec_argv, facade_environment};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

/// The stub assistant text the agent must print to prove the turn completed.
const STUB_TEXT: &str = "hi from the stub upstream";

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

/// The exact responses-API SSE sequence the SALSA-2-20 probe froze, served
/// by the stub for every request (same bytes as `live_codex_conformance`).
fn stub_sse_body() -> String {
    let item = format!(
        "{{\"id\":\"msg_stub\",\"type\":\"message\",\"status\":\"completed\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":\"{STUB_TEXT}\",\"annotations\":[]}}]}}"
    );
    [
        "event: response.created\ndata: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_stub\",\"object\":\"response\",\"status\":\"in_progress\",\"output\":[]}}\n\n".to_owned(),
        "event: response.in_progress\ndata: {\"type\":\"response.in_progress\",\"response\":{\"id\":\"resp_stub\",\"object\":\"response\",\"status\":\"in_progress\",\"output\":[]}}\n\n".to_owned(),
        "event: response.output_item.added\ndata: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"msg_stub\",\"type\":\"message\",\"status\":\"in_progress\",\"role\":\"assistant\",\"content\":[]}}\n\n".to_owned(),
        "event: response.content_part.added\ndata: {\"type\":\"response.content_part.added\",\"item_id\":\"msg_stub\",\"output_index\":0,\"content_index\":0,\"part\":{\"type\":\"output_text\",\"text\":\"\",\"annotations\":[]}}\n\n".to_owned(),
        format!("event: response.output_text.delta\ndata: {{\"type\":\"response.output_text.delta\",\"item_id\":\"msg_stub\",\"output_index\":0,\"content_index\":0,\"delta\":\"{STUB_TEXT}\"}}\n\n"),
        format!("event: response.output_text.done\ndata: {{\"type\":\"response.output_text.done\",\"item_id\":\"msg_stub\",\"output_index\":0,\"content_index\":0,\"text\":\"{STUB_TEXT}\"}}\n\n"),
        format!("event: response.content_part.done\ndata: {{\"type\":\"response.content_part.done\",\"item_id\":\"msg_stub\",\"output_index\":0,\"content_index\":0,\"part\":{{\"type\":\"output_text\",\"text\":\"{STUB_TEXT}\",\"annotations\":[]}}}}\n\n"),
        format!("event: response.output_item.done\ndata: {{\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{item}}}\n\n"),
        format!("event: response.completed\ndata: {{\"type\":\"response.completed\",\"response\":{{\"id\":\"resp_stub\",\"object\":\"response\",\"status\":\"completed\",\"output\":[{item}],\"usage\":{{\"input_tokens\":200,\"input_tokens_details\":{{\"cached_tokens\":0}},\"output_tokens\":12,\"output_tokens_details\":{{\"reasoning_tokens\":0}},\"total_tokens\":212}}}}}}\n\n"),
    ]
    .concat()
}

/// A loopback stub upstream serving the canned responses SSE stream for
/// every connection, for the facade's provider client to call.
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
        format!("liveg-{}", std::process::id()),
        format!("livegs-{nanos}"),
    )
}

/// AC1: one full live turn through the sandbox crate's launch path — the
/// rendered proxy policy's gateway allow, the crate-owned proxy
/// environment, the facade's loopback bind, the frozen wire profile, and
/// the stub upstream — and the pinned agent prints the stubbed assistant
/// text and exits without a network error.
#[test]
#[ignore = "requires a local Docker daemon and the pinned Plane A images (config/plane-a.toml)"]
fn pinned_agent_reaches_the_facade_through_the_sandbox_proxy() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");

    // Host-loopback facade over a stub upstream — no external LLM traffic.
    let upstream_base_url = runtime.block_on(stub_upstream());
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        RoutingTable::load(repo_root().join("config/routing.v2.toml"))
            .expect("routing table loads"),
        OpenAiCompatibleClient::new(upstream_base_url, "stub-key", Duration::from_secs(60))
            .expect("provider client"),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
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

    // The container-visible gateway endpoint (SALSA-2-21): the configured
    // sandbox host plus the facade's actual bound port.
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

    // REAL sandbox launch: internal-only network, stage proxy, rendered
    // policy with the gateway allow, crate-owned proxy environment, and
    // the frozen facade credential environment.
    let environment = facade_environment(
        &registration.token,
        &StageIdentityValues {
            request_id: request_id.clone(),
            stage_id: stage_id.clone(),
            stage_name: "code".to_owned(),
        },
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

    // The agent-facing lease URL (SALSA-2-21): sandbox_host + facade port.
    let base_url = format!("http://{sandbox_host}:{facade_port}/v1");
    // MAMBO-3-56: the registration carries the pinned route model so the
    // runtime never assumes its built-in default.
    let argv = codex_exec_argv(
        handle.container_name(),
        &base_url,
        &registration.pinned_model,
        "say hi",
    );
    // The invocation carries no credentials (the token travels only in the
    // container environment), so argv is safe to log verbatim.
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
        "codex exec must exit successfully; stderr:\n{stderr}"
    );
    assert!(
        stdout.contains(STUB_TEXT) || stderr.contains(STUB_TEXT),
        "the agent must print the stubbed assistant text"
    );

    // The turn went through the admitted session: usage from the stub's
    // response.completed event was attributed under this stage identity.
    let rows = store.0.lock().expect("rows").clone();
    assert!(!rows.is_empty(), "at least one attributed model call");
    assert_eq!(rows[0].invocation.input_tokens, 200);
    assert_eq!(rows[0].invocation.output_tokens, 12);

    let report = runtime
        .block_on(facade.revoke(&registration.registration_id))
        .expect("revocation report");
    assert!(report.requests_served >= 1);

    runtime.block_on(facade.shutdown());
    destroy_result.expect("sandbox teardown succeeds");
}
