//! Live-runtime conformance probe (SALSA-2-20 AC1): the pinned sandbox
//! image's agent (Codex CLI rust-v0.171.0), configured by the frozen
//! responses profile's `codex_config_overrides` and pointed at a locally
//! running facade, completes one full request/response turn against a stub
//! upstream. This is the defect class E2-19 exists for: the frozen chat
//! profile was never validated against the live binary.
//!
//! `#[ignore]`d: requires Docker and the pinned Plane A sandbox image
//! (`config/plane-a.toml` → `[sandbox_image].reference`) in the local
//! daemon. Run with:
//! `cargo test -p model-gateway --test live_codex_conformance -- --ignored --nocapture`

use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    time::Duration,
};

use model_gateway::{
    AttributionRow, AttributionStore, FacadeHandle, FacadeIdentity, Gateway,
    InMemoryDailySpendLedger, NoopSpanSink, OpenAiCompatibleClient, RoutingTable, StageBudget,
    StoreFuture, wire_profile,
};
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

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// The pinned sandbox image reference from `config/plane-a.toml`.
fn sandbox_image() -> String {
    let config = std::fs::read_to_string(workspace_root().join("config/plane-a.toml"))
        .expect("read config/plane-a.toml");
    let value: toml::Value = toml::from_str(&config).expect("parse plane-a.toml");
    value
        .get("sandbox_image")
        .and_then(|section| section.get("reference"))
        .and_then(|reference| reference.as_str())
        .expect("[sandbox_image].reference")
        .to_owned()
}

/// The exact responses-API SSE sequence the feasibility probe observed from
/// the upstream provider (ticket §2), served by the stub for every request.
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

/// AC1: one full live turn — facade gates + frozen responses parse + model
/// splice + budget admission + stub-upstream SSE relay — and the pinned
/// agent exits without a wire error, printing the stubbed assistant text.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires Docker and the pinned Plane A sandbox image"]
async fn pinned_codex_completes_a_turn_against_the_responses_facade() {
    let upstream_base_url = stub_upstream().await;
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        RoutingTable::load(workspace_root().join("config/routing.v2.toml"))
            .expect("routing table loads"),
        OpenAiCompatibleClient::new(upstream_base_url, "stub-key", Duration::from_secs(60))
            .expect("provider client"),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds loopback");
    let identity = FacadeIdentity {
        request_id: "live-conformance-req".to_owned(),
        stage_id: "live-conformance-stage".to_owned(),
        // MAMBO-3-53: the responses surface serves OpenAI-pinned routes
        // only; `review` is the OpenAI-compatible execution stage.
        stage_name: "review".to_owned(),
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

    // Containers reach the loopback facade as host.docker.internal:<port>
    // (Docker Desktop host-loopback forwarding, E-SALSA-2-10-03).
    let base_url = format!(
        "http://host.docker.internal:{}/v1",
        facade.local_addr().port()
    );
    let image = sandbox_image();
    let mut command = Command::new("docker");
    command
        .arg("run")
        .arg("--rm")
        .arg("--add-host")
        .arg("host.docker.internal:host-gateway")
        .arg("-e")
        .arg(format!(
            "{}={}",
            wire_profile::TOKEN_ENV,
            registration.token
        ))
        .arg("-e")
        .arg(format!(
            "{}={}",
            wire_profile::REQUEST_ID_ENV,
            identity.request_id
        ))
        .arg("-e")
        .arg(format!(
            "{}={}",
            wire_profile::STAGE_ID_ENV,
            identity.stage_id
        ))
        .arg("-e")
        .arg(format!(
            "{}={}",
            wire_profile::STAGE_NAME_ENV,
            identity.stage_name
        ))
        .arg("--entrypoint")
        .arg("codex")
        .arg(&image)
        .arg("exec")
        .arg("--cd")
        .arg("/tmp")
        .arg("--skip-git-repo-check");
    for override_value in
        wire_profile::codex_config_overrides(&base_url, &registration.pinned_model)
    {
        command.arg("-c").arg(override_value);
    }
    command.arg("--").arg("say hi");

    // Log the exact invocation (token value redacted) for the exit note.
    let redacted: Vec<String> = std::iter::once("docker".to_owned())
        .chain(command.get_args().map(|arg| {
            let arg = arg.to_string_lossy().into_owned();
            if arg.starts_with(wire_profile::TOKEN_ENV) {
                format!("{}=<redacted>", wire_profile::TOKEN_ENV)
            } else {
                arg
            }
        }))
        .collect();
    println!("live probe invocation: {}", redacted.join(" "));

    let output = tokio::task::spawn_blocking(move || command.output())
        .await
        .expect("join docker run")
        .expect("spawn docker run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    println!("live probe status: {:?}", output.status);
    println!("live probe stdout:\n{stdout}");
    println!("live probe stderr:\n{stderr}");

    assert!(
        output.status.success(),
        "codex exec must exit successfully; stderr:\n{stderr}"
    );
    assert!(
        stdout.contains(STUB_TEXT) || stderr.contains(STUB_TEXT),
        "the agent must print the stubbed assistant text"
    );

    // The turn went through the admitted session: usage from the stub's
    // response.completed event was attributed.
    let rows = store.0.lock().expect("rows").clone();
    assert!(!rows.is_empty(), "at least one attributed model call");
    assert_eq!(rows[0].invocation.input_tokens, 200);
    assert_eq!(rows[0].invocation.output_tokens, 12);

    let report = facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert!(report.requests_served >= 1);
    facade.shutdown().await;
}
