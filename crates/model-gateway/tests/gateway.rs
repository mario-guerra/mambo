#![cfg(feature = "mock-integration")]

use std::{
    fs,
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use model_gateway::{
    AttributionRow, AttributionStore, ContextArtifactUsage, ContextSegment, DynamicSegment,
    Gateway, GatewayError, GatewayRequest, GatewaySpanEvent, InputArtifactAttribution,
    InvocationSpan, OpenAiCompatibleClient, PromptAssembly, RoutingTable, SchemaSegment,
    SpanFuture, SpanSink, StaticSegment, StoreFuture,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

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

#[derive(Default)]
struct MemorySpans(Mutex<Vec<InvocationSpan>>);

impl SpanSink for MemorySpans {
    fn record<'a>(&'a self, span: &'a InvocationSpan) -> SpanFuture<'a> {
        Box::pin(async move {
            self.0.lock().expect("memory span mutex").push(span.clone());
            Ok(())
        })
    }
}

struct FailingStore;

impl AttributionStore for FailingStore {
    fn write<'a>(&'a self, _row: &'a AttributionRow) -> StoreFuture<'a> {
        Box::pin(async { Err(GatewayError::Attribution("test failure".to_owned())) })
    }
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn routing() -> RoutingTable {
    RoutingTable::load(workspace_root().join("config/routing.v2.toml"))
        .expect("routing table loads")
}

fn request() -> GatewayRequest {
    GatewayRequest {
        request_id: "request-1".to_owned(),
        stage_id: "stage-1".to_owned(),
        route_class: "critique".to_owned(),
        stage_budget: model_gateway::StageBudget {
            cost_usd: 1.0,
            wall_time_seconds: 60,
            max_agent_turns: 2,
        },
        remaining_request_usd: 1.0,
        prompt: PromptAssembly::new(
            StaticSegment::new("skill"),
            SchemaSegment::new("schema"),
            ContextSegment::new("context"),
            DynamicSegment::new("request metadata"),
        ),
        actual_input_tokens: 100,
        max_output_tokens: 100,
        input_artifacts: vec![ContextArtifactUsage {
            artifact_id: "artifact-1".to_owned(),
            input_tokens: 75,
        }],
    }
}

async fn mock_provider() -> (String, impl Future<Output = ()>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock provider");
    let address = listener.local_addr().expect("mock address");
    let server = async move {
        let (mut stream, _) = listener.accept().await.expect("accept request");
        let mut request_bytes = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            let read = stream.read(&mut buffer).await.expect("read request");
            if read == 0 {
                break;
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
                            .then(|| value.trim().parse::<usize>().expect("content length"))
                    })
                    .expect("content-length header");
                if request_bytes.len() >= headers_end + 4 + content_length {
                    break;
                }
            }
        }
        let request_text = String::from_utf8(request_bytes).expect("UTF-8 request");
        assert!(request_text.starts_with("POST /v1/chat/completions HTTP/1.1"));
        assert!(request_text.contains("authorization: Bearer test-key"));

        let body = include_str!("fixtures/provider-response.json");
        let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(response.as_bytes())
            .await
            .expect("write response");
    };
    (format!("http://{address}"), server)
}

#[tokio::test]
async fn full_call_records_consistent_attribution_and_span() {
    let (base_url, server) = mock_provider().await;
    let server_task = tokio::spawn(server);
    let store = Arc::new(MemoryStore::default());
    let spans = Arc::new(MemorySpans::default());
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new(base_url, "test-key", Duration::from_secs(2))
            .expect("provider client"),
        store.clone(),
        spans.clone(),
    );

    let result = gateway.invoke(request()).await.expect("gateway call");
    server_task.await.expect("mock server");

    assert_eq!(result.response().content, "fixture response");
    assert_eq!(result.response().usage.cached_input_tokens, Some(40));
    let rows = store.0.lock().expect("rows");
    let recorded = rows.first().expect("one attribution row");
    assert_eq!(rows.len(), 1);
    assert_eq!(recorded, result.attribution());
    assert_eq!(recorded.request_id, "request-1");
    assert_eq!(recorded.stage_id, "stage-1");
    assert_eq!(recorded.routing_table_version, "routing.v2");
    assert_eq!(
        recorded.input_artifacts,
        vec![InputArtifactAttribution {
            artifact_id: "artifact-1".to_owned(),
            input_tokens: 75,
        }]
    );

    let spans = spans.0.lock().expect("spans");
    let span = spans.first().expect("one span");
    assert_eq!(spans.len(), 1);
    assert_eq!(span.request_id, recorded.request_id);
    assert_eq!(span.stage_id, recorded.stage_id);
    assert_eq!(span.model, recorded.invocation.model);
    assert_eq!(span.cached_input_tokens, Some(40));
    assert!((span.cache_hit_rate - 0.4).abs() < f64::EPSILON);
}

#[tokio::test]
async fn clamp_truncation_records_a_span_event_and_returns_a_budget_stop() {
    let (base_url, server) = mock_provider().await;
    let server_task = tokio::spawn(server);
    let spans = Arc::new(MemorySpans::default());
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new(base_url, "test-key", Duration::from_secs(2))
            .expect("provider client"),
        Arc::new(MemoryStore::default()),
        spans.clone(),
    );
    let mut clamped = request();
    clamped.max_output_tokens = 1_000_000;
    clamped.stage_budget.cost_usd = 0.1;
    let remaining_request_usd = clamped.stage_budget.cost_usd * routing().safety_factor();
    let session = gateway
        .start_session("critique", clamped.stage_budget, remaining_request_usd)
        .expect("admitted session");
    let error = session
        .invoke(clamped)
        .await
        .expect_err("clamped length response must be a budget event");
    server_task.await.expect("mock server");
    assert!(matches!(
        error,
        GatewayError::Budget(model_gateway::BudgetStop::ClampTruncation)
    ));
    assert_eq!(
        spans.0.lock().expect("spans")[0].event,
        Some(GatewaySpanEvent::BudgetClampTruncation)
    );
}

#[tokio::test]
async fn attribution_failure_prevents_response_return() {
    let (base_url, server) = mock_provider().await;
    let server_task = tokio::spawn(server);
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new(base_url, "test-key", Duration::from_secs(2))
            .expect("provider client"),
        Arc::new(FailingStore),
        Arc::new(MemorySpans::default()),
    );

    let error = gateway
        .invoke(request())
        .await
        .expect_err("attribution failure must fail the invocation");
    server_task.await.expect("mock server");
    assert!(matches!(error, GatewayError::Attribution(_)));
}

#[test]
fn routing_models_do_not_leak_into_workspace_source() {
    let model_names: Vec<String> = routing().model_identifiers().map(str::to_owned).collect();
    let crates = workspace_root().join("crates");
    let mut files = Vec::new();
    collect_rust_files(&crates, &mut files);

    let mut leaks = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file).expect("read Rust source");
        for model in &model_names {
            if source.contains(model) {
                leaks.push(format!(
                    "{} contains routing model identifier",
                    file.display()
                ));
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "model identifier leaks:\n{}",
        leaks.join("\n")
    );
}

fn collect_rust_files(directory: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("read source directory") {
        let path = entry.expect("directory entry").path();
        if path.file_name().is_some_and(|name| name == "target") {
            continue;
        }
        if path.is_dir() {
            collect_rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}
