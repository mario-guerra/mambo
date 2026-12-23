use std::{
    env,
    sync::{Arc, Mutex},
    time::Duration,
};

use model_gateway::{
    AttributionRow, AttributionStore, ContextSegment, DynamicSegment, FacadeHandle, FacadeIdentity,
    Gateway, GatewayError, GatewayRequest, InMemoryDailySpendLedger, NoopSpanSink,
    OpenAiCompatibleClient, PromptAssembly, RoutingTable, SchemaSegment, StageBudget,
    StaticSegment, StoreFuture,
};

const DEFAULT_MODEL: &str = "deepseek/deepseek-v4.1-flash-1214";
const OPENROUTER_BASE: &str = "https://openrouter.ai/api";

#[derive(Default)]
struct MemoryStore(Mutex<Vec<AttributionRow>>);

impl AttributionStore for MemoryStore {
    fn write<'a>(&'a self, row: &'a AttributionRow) -> StoreFuture<'a> {
        Box::pin(async move {
            self.0.lock().expect("attribution lock").push(row.clone());
            Ok(())
        })
    }
}

fn routing(model: &str) -> RoutingTable {
    // These prices are test-only budget inputs, not an OpenRouter price card.
    format!(
        r#"
version = "openrouter-test"
safety_factor = 2.0
[daily_ceiling]
usd = 1.0
[request_budget_defaults]
planning_usd = 1.0
execution_usd = 1.0
[routes.probe]
provider = "openrouter"
model = {}
min_useful_output_tokens = 1
input_usd_per_token = 0.000001
cached_input_usd_per_token = 0.000001
output_usd_per_token = 0.000001
expected_case_usd = 0.01
"#,
        toml::Value::String(model.to_owned())
    )
    .parse()
    .expect("test routing")
}

async fn probe(base: &str, api_key: &str, model: &str) -> Result<f64, GatewayError> {
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        routing(model),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "unused", Duration::from_secs(120))?,
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    )
    .with_openrouter_provider(OpenAiCompatibleClient::new(
        base,
        api_key,
        Duration::from_secs(120),
    )?);
    let result = gateway.invoke(request()).await?;

    assert!(
        !result.response().content.trim().is_empty(),
        "provider returned no text"
    );
    assert!(
        result.response().usage.input_tokens > 0 && result.response().usage.output_tokens > 0,
        "provider returned empty usage"
    );
    assert_eq!(result.attribution().invocation.model, model);
    assert_eq!(store.0.lock().expect("attribution lock").len(), 1);
    println!(
        "Requested model: {model}; response: {:?}; input tokens: {}; output tokens: {}",
        result.response().content,
        result.response().usage.input_tokens,
        result.response().usage.output_tokens
    );
    Ok(result
        .attribution()
        .invocation
        .cost_usd
        .expect("attributed cost"))
}

fn request() -> GatewayRequest {
    GatewayRequest {
        request_id: "openrouter-probe".to_owned(),
        stage_id: "openrouter-probe".to_owned(),
        route_class: "probe".to_owned(),
        stage_budget: StageBudget {
            cost_usd: 1.0,
            wall_time_seconds: 120,
            max_agent_turns: 1,
        },
        remaining_request_usd: 1.0,
        prompt: PromptAssembly::new(
            StaticSegment::new("You are a helpful assistant."),
            SchemaSegment::new("Answer briefly."),
            ContextSegment::new("This is a connectivity test."),
            DynamicSegment::new("Reply with the single word OK."),
        ),
        actual_input_tokens: 100,
        max_output_tokens: 128,
        input_artifacts: vec![],
    }
}

#[tokio::test]
async fn missing_openrouter_provider_does_not_fall_back_to_default() {
    let store = Arc::new(MemoryStore::default());
    let ledger = Arc::new(InMemoryDailySpendLedger::default());
    let gateway = Gateway::new(
        routing(DEFAULT_MODEL),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "unused", Duration::from_secs(5))
            .expect("default provider"),
        store.clone(),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    );
    let error = gateway
        .invoke(request())
        .await
        .expect_err("missing provider");
    assert!(
        error
            .to_string()
            .contains("OpenRouter provider is not configured")
    );
    assert!(store.0.lock().expect("store lock").is_empty());
    assert_eq!(ledger.today(), (0.0, 0.0));
}

#[tokio::test]
async fn openrouter_transport_failure_is_not_retried_by_gateway() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("accept");
        drop(stream);
    });
    let gateway = Gateway::new(
        routing(DEFAULT_MODEL),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "unused", Duration::from_secs(5))
            .expect("default provider"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    )
    .with_openrouter_provider(
        OpenAiCompatibleClient::new(
            format!("http://{address}"),
            "test-key",
            Duration::from_secs(5),
        )
        .expect("OpenRouter provider"),
    );
    let request = request();
    let session = gateway
        .start_session(
            &request.route_class,
            request.stage_budget,
            request.remaining_request_usd,
            &request.request_id,
            &request.stage_id,
        )
        .await
        .expect("session");
    let mut retries = 0;
    let result = session
        .invoke_with_transport_retry(request, 3, |_| retries += 1)
        .await;
    server.await.expect("server");
    assert!(matches!(
        result,
        Err(GatewayError::Provider(
            model_gateway::ProviderError::Transport(_)
        ))
    ));
    assert_eq!(retries, 0);
}

#[tokio::test]
#[ignore = "makes a billable request to OpenRouter; requires OPENROUTER_API_KEY"]
async fn openrouter_model_is_accessible_through_gateway() {
    let key = env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY must be set");
    assert!(
        !key.trim().is_empty(),
        "OPENROUTER_API_KEY must not be empty"
    );
    let model = env::var("OPENROUTER_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_owned());
    assert!(
        !model.trim().is_empty(),
        "OPENROUTER_MODEL must not be empty"
    );
    let cost = probe(OPENROUTER_BASE, &key, &model)
        .await
        .unwrap_or_else(|error| panic!("OpenRouter gateway probe failed: {error}"));
    println!("OpenRouter model {model}: nonempty response and usage received; cost ${cost:.8}");
}

#[tokio::test]
async fn gateway_probe_uses_chat_stream_and_records_usage() {
    use axum::{Router, http::HeaderMap, routing::post};
    use tokio::net::TcpListener;

    let app = Router::new().route(
        "/v1/chat/completions",
        post(|headers: HeaderMap, body: String| async move {
            assert_eq!(headers["authorization"], "Bearer test-key");
            assert!(body.contains(&format!(r#""model":"{DEFAULT_MODEL}""#)));
            assert!(body.contains(r#""stream":true"#));
            assert!(body.contains(r#""include_usage":true"#));
            concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},",
                "\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,",
                "\"completion_tokens\":1,\"cost\":0.006}}\n\n",
                "data: [DONE]\n\n"
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let result = probe(&format!("http://{address}"), "test-key", DEFAULT_MODEL).await;
    server.abort();
    assert_eq!(result.expect("mock gateway probe"), 0.006);
}

#[tokio::test]
async fn gateway_refuses_openrouter_usage_without_reported_cost() {
    use axum::{Router, routing::post};
    use tokio::net::TcpListener;

    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},",
                "\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,",
                "\"completion_tokens\":1}}\n\n",
                "data: [DONE]\n\n"
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let result = probe(&format!("http://{address}"), "test-key", DEFAULT_MODEL).await;
    server.abort();
    assert!(
        result
            .expect_err("missing cost must fail")
            .to_string()
            .contains("OpenRouter response must report its cost")
    );
}

async fn bind_openrouter_facade(
    base: &str,
    api_key: &str,
    model: &str,
    stage_budget: StageBudget,
    timeout: Duration,
) -> (
    FacadeHandle,
    FacadeIdentity,
    model_gateway::FacadeRegistration,
    Arc<MemoryStore>,
) {
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new_without_default_provider(
        routing(model),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    )
    .with_openrouter_provider(
        OpenAiCompatibleClient::new(base, api_key, timeout).expect("OpenRouter provider"),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback"))
        .await
        .expect("facade");
    let identity = FacadeIdentity {
        request_id: "request".to_owned(),
        stage_id: "stage".to_owned(),
        stage_name: "probe".to_owned(),
    };
    let registration = facade
        .register(identity.clone(), stage_budget, 1.0, 1)
        .await
        .expect("registration");
    (facade, identity, registration, store)
}

#[tokio::test]
async fn responses_facade_relays_tool_turns_and_attributes_reported_cost() {
    use axum::{Router, extract::State, http::HeaderMap, routing::post};
    use tokio::net::TcpListener;

    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let app = Router::new()
        .route(
            "/v1/responses",
            post(
                |State(requests): State<Arc<Mutex<Vec<String>>>>,
                 headers: HeaderMap,
                 body: String| async move {
                    assert_eq!(headers["authorization"], "Bearer test-key");
                    requests.lock().expect("requests lock").push(body);
                    concat!(
                        "event: response.output_item.done\n",
                        "data: {\"type\":\"response.output_item.done\",\"item\":",
                        "{\"type\":\"function_call\",\"name\":\"read_file\",",
                        "\"call_id\":\"call-1\",\"arguments\":\"{}\"}}\n\n",
                        "event: response.completed\n",
                        "data: {\"type\":\"response.completed\",\"response\":",
                        "{\"usage\":{\"input_tokens\":20,\"output_tokens\":5,",
                        "\"cost\":0.002}}}\n\n"
                    )
                },
            ),
        )
        .with_state(requests.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let (facade, identity, registration, store) = bind_openrouter_facade(
        &format!("http://{address}"),
        "test-key",
        DEFAULT_MODEL,
        StageBudget {
            cost_usd: 1.0,
            wall_time_seconds: 60,
            max_agent_turns: 2,
        },
        Duration::from_secs(5),
    )
    .await;
    let client = reqwest::Client::new();
    for input in [
        r#"[{"type":"message","role":"user","content":[{"type":"input_text","text":"read the fixture"}]}]"#,
        r#"[{"type":"function_call_output","call_id":"call-1","output":"synthetic"}]"#,
    ] {
        let body =
            format!(r#"{{"model":"placeholder","stream":true,"store":false,"input":{input}}}"#);
        let response = client
            .post(format!("http://{}/v1/responses", facade.local_addr()))
            .bearer_auth(&registration.token)
            .header("x-mambo-request-id", &identity.request_id)
            .header("x-mambo-stage-id", &identity.stage_id)
            .header("x-mambo-stage-name", &identity.stage_name)
            .body(body)
            .send()
            .await
            .expect("facade request");
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert!(response.text().await.expect("body").contains("call-1"));
    }
    let rows = store.0.lock().expect("store lock").clone();
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert_eq!(row.invocation.provider, "openrouter");
        assert_eq!(row.invocation.model, DEFAULT_MODEL);
        assert_eq!(row.invocation.cost_usd, Some(0.002));
    }
    let recorded = requests.lock().expect("requests lock").clone();
    assert_eq!(recorded.len(), 2);
    assert!(recorded.iter().all(|body| body.contains(DEFAULT_MODEL)));
    assert!(recorded[1].contains("function_call_output"));
    facade.shutdown().await;
    server.abort();
}

#[tokio::test]
async fn messages_facade_relays_claude_turns_and_attributes_reported_cost() {
    use axum::{Router, extract::State, http::HeaderMap, routing::post};
    use tokio::net::TcpListener;

    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let app = Router::new()
        .route(
            "/v1/messages",
            post(
                |State(requests): State<Arc<Mutex<Vec<String>>>>,
                 headers: HeaderMap,
                 body: String| async move {
                    assert_eq!(headers["authorization"], "Bearer test-key");
                    assert_eq!(headers["anthropic-version"], "2023-06-01");
                    requests.lock().expect("requests lock").push(body);
                    concat!(
                        "event: message_start\n",
                        "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",",
                        "\"role\":\"assistant\",\"usage\":{\"input_tokens\":0,\"output_tokens\":0,",
                        "\"cache_creation_input_tokens\":null,\"cache_read_input_tokens\":null}}}\n\n",
                        "event: content_block_start\n",
                        "data: {\"type\":\"content_block_start\",\"index\":0,",
                        "\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_1\",",
                        "\"name\":\"Bash\",\"input\":{}}}\n\n",
                        "event: message_delta\n",
                        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},",
                        "\"usage\":{\"input_tokens\":178,\"output_tokens\":71,",
                        "\"cache_creation_input_tokens\":null,\"cache_read_input_tokens\":1024,",
                        "\"cost\":0.00002291}}\n\n",
                        "event: message_stop\n",
                        "data: {\"type\":\"message_stop\"}\n\n"
                    )
                },
            ),
        )
        .with_state(requests.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let (facade, identity, registration, store) = bind_openrouter_facade(
        &format!("http://{address}"),
        "test-key",
        DEFAULT_MODEL,
        StageBudget {
            cost_usd: 1.0,
            wall_time_seconds: 60,
            max_agent_turns: 2,
        },
        Duration::from_secs(5),
    )
    .await;

    let captured_fixture = include_str!("fixtures/claude-2.1.331-req-001.body.json");
    let client = reqwest::Client::new();
    let response = client
        .post(format!(
            "http://{}/v1/messages?beta=true",
            facade.local_addr()
        ))
        .bearer_auth(&registration.token)
        .header("anthropic-version", "2023-06-01")
        .header("x-mambo-request-id", &identity.request_id)
        .header("x-mambo-stage-id", &identity.stage_id)
        .header("x-mambo-stage-name", &identity.stage_name)
        .body(captured_fixture)
        .send()
        .await
        .expect("facade request");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert!(response.text().await.expect("body").contains("toolu_1"));

    let rows = store.0.lock().expect("store lock").clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].invocation.provider, "openrouter");
    assert_eq!(rows[0].invocation.model, DEFAULT_MODEL);
    assert_eq!(rows[0].invocation.input_tokens, 1202);
    assert_eq!(rows[0].invocation.cached_input_tokens, Some(1024));
    assert_eq!(rows[0].invocation.output_tokens, 71);
    assert_eq!(rows[0].invocation.cost_usd, Some(0.00002291));

    let recorded = requests.lock().expect("requests lock").clone();
    assert_eq!(recorded.len(), 1);
    assert!(recorded[0].contains(DEFAULT_MODEL));
    assert!(!recorded[0].contains("claude-sonnet-4-6"));

    facade.shutdown().await;
    server.abort();
}

#[tokio::test]
async fn messages_facade_refuses_openrouter_stream_without_reported_cost() {
    use axum::{Router, routing::post};
    use tokio::net::TcpListener;

    let app = Router::new().route(
        "/v1/messages",
        post(|| async {
            concat!(
                "event: message_start\n",
                "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",",
                "\"role\":\"assistant\",\"usage\":{\"input_tokens\":0,\"output_tokens\":0,",
                "\"cache_creation_input_tokens\":null,\"cache_read_input_tokens\":null}}}\n\n",
                "event: message_delta\n",
                "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},",
                "\"usage\":{\"input_tokens\":100,\"output_tokens\":10}}\n\n",
                "event: message_stop\n",
                "data: {\"type\":\"message_stop\"}\n\n"
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let (facade, identity, registration, store) = bind_openrouter_facade(
        &format!("http://{address}"),
        "test-key",
        DEFAULT_MODEL,
        StageBudget {
            cost_usd: 1.0,
            wall_time_seconds: 60,
            max_agent_turns: 2,
        },
        Duration::from_secs(5),
    )
    .await;

    let captured_fixture = include_str!("fixtures/claude-2.1.331-req-001.body.json");
    let client = reqwest::Client::new();
    let response = client
        .post(format!(
            "http://{}/v1/messages?beta=true",
            facade.local_addr()
        ))
        .bearer_auth(&registration.token)
        .header("anthropic-version", "2023-06-01")
        .header("x-mambo-request-id", &identity.request_id)
        .header("x-mambo-stage-id", &identity.stage_id)
        .header("x-mambo-stage-name", &identity.stage_name)
        .body(captured_fixture)
        .send()
        .await
        .expect("facade request");
    assert_eq!(response.status(), reqwest::StatusCode::BAD_GATEWAY);
    assert!(store.0.lock().expect("store lock").is_empty());

    facade.shutdown().await;
    server.abort();
}

#[test]
fn shipped_openrouter_routing_table_covers_pipeline_and_enforces_disjointness() {
    let table: RoutingTable = include_str!("../../../config/routing.openrouter.toml")
        .parse()
        .expect("config/routing.openrouter.toml must parse cleanly");

    let probabilistic_stages = [
        "critique",
        "happy-gate",
        "product",
        "architect",
        "revise",
        "tickets",
        "pm",
        "code",
        "fix",
        "review",
    ];
    for stage in probabilistic_stages {
        let route = table
            .route(stage)
            .unwrap_or_else(|error| panic!("missing stage {stage}: {error}"));
        assert_eq!(
            route.provider, "openrouter",
            "stage {stage} must route to openrouter"
        );
    }

    assert!(table.uses_provider("openrouter"));
    assert!(!table.uses_provider("openai-compatible"));
    assert!(!table.uses_provider("anthropic-messages"));
    assert!(
        table.route("test").is_err(),
        "deterministic test stage must not declare a model route"
    );

    let architect = &table.route("architect").unwrap().model;
    let revise = &table.route("revise").unwrap().model;
    let critique = &table.route("critique").unwrap().model;
    let happy_gate = &table.route("happy-gate").unwrap().model;
    assert_ne!(architect, critique);
    assert_ne!(revise, critique);
    assert_ne!(architect, happy_gate);
    assert_ne!(revise, happy_gate);

    let code = &table.route("code").unwrap().model;
    let fix = &table.route("fix").unwrap().model;
    let review = &table.route("review").unwrap().model;
    assert_ne!(code, review);
    assert_ne!(fix, review);
}

#[tokio::test]
async fn gateway_without_default_provider_serves_openrouter_and_refuses_openai() {
    use axum::{Router, routing::post};
    use tokio::net::TcpListener;

    let app = Router::new().route(
        "/v1/chat/completions",
        post(|| async {
            concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"OK\"},",
                "\"finish_reason\":\"stop\"}]}\n\n",
                "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":10,",
                "\"completion_tokens\":2,\"cost\":0.001}}\n\n",
                "data: [DONE]\n\n"
            )
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    let mixed_routing: RoutingTable = r#"
version = "mixed-test"
safety_factor = 2.0
[daily_ceiling]
usd = 1.0
[request_budget_defaults]
planning_usd = 1.0
execution_usd = 1.0
[routes.probe]
provider = "openrouter"
model = "deepseek/deepseek-v4.1-flash-1214"
min_useful_output_tokens = 1
input_usd_per_token = 0.000001
cached_input_usd_per_token = 0.000001
output_usd_per_token = 0.000001
expected_case_usd = 0.01
[routes.legacy]
provider = "openai-compatible"
model = "gpt-5.6"
min_useful_output_tokens = 1
input_usd_per_token = 0.000001
cached_input_usd_per_token = 0.000001
output_usd_per_token = 0.000001
expected_case_usd = 0.01
"#
    .parse()
    .expect("mixed routing");

    let store = Arc::new(MemoryStore::default());
    let ledger = Arc::new(InMemoryDailySpendLedger::default());
    let gateway = Gateway::new_without_default_provider(
        mixed_routing,
        store.clone(),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    )
    .with_openrouter_provider(
        OpenAiCompatibleClient::new(
            format!("http://{address}"),
            "test-key",
            Duration::from_secs(5),
        )
        .expect("OpenRouter provider"),
    );

    let ok = gateway.invoke(request()).await.expect("openrouter works");
    assert_eq!(ok.attribution().invocation.cost_usd, Some(0.001));
    // One-shot Gateway::invoke settles its reservation remainder cleanly.
    let ledger_before_refusal = ledger.today();
    assert_eq!(ledger_before_refusal.0, 0.0);
    assert!((ledger_before_refusal.1 - 0.001).abs() < 1e-12);

    let mut legacy_req = request();
    legacy_req.route_class = "legacy".to_owned();
    let err = gateway
        .invoke(legacy_req)
        .await
        .expect_err("openai-compatible must fail closed when unconfigured");
    assert!(
        err.to_string()
            .contains("OpenAI-compatible provider is not configured"),
        "unexpected error: {err}"
    );
    assert_eq!(store.0.lock().expect("store lock").len(), 1);
    assert_eq!(ledger.today(), ledger_before_refusal);
    server.abort();
}

#[tokio::test]
async fn gateway_rejects_http_redirects_without_following_or_retrying() {
    use axum::{
        Router,
        http::{HeaderValue, StatusCode, header},
        routing::post,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::net::TcpListener;

    let trap_hit = Arc::new(AtomicBool::new(false));
    let trap_flag = trap_hit.clone();
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(|| async {
                (
                    StatusCode::FOUND,
                    [(header::LOCATION, HeaderValue::from_static("/trap"))],
                )
            }),
        )
        .route(
            "/trap",
            post(move || {
                let flag = trap_flag.clone();
                async move {
                    flag.store(true, Ordering::SeqCst);
                    StatusCode::OK
                }
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("local address");
    let server = tokio::spawn(async move { axum::serve(listener, app).await });

    let ledger = Arc::new(InMemoryDailySpendLedger::default());
    let gateway = Gateway::new_without_default_provider(
        routing(DEFAULT_MODEL),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    )
    .with_openrouter_provider(
        OpenAiCompatibleClient::new(
            format!("http://{address}"),
            "test-key",
            Duration::from_secs(5),
        )
        .expect("OpenRouter provider"),
    );
    let err = gateway
        .invoke(request())
        .await
        .expect_err("302 redirect must fail closed");
    assert!(
        matches!(
            err,
            GatewayError::Provider(model_gateway::ProviderError::InvalidResponse(_))
        ),
        "expected InvalidResponse error for 302 redirect, got: {err:?}"
    );
    assert_eq!(
        ledger.today(),
        (0.0, 0.0),
        "failed one-shot invoke must release its daily ledger reservation"
    );

    // Non-OpenRouter routes must also refuse 302 without transport retries.
    let openai_routing: RoutingTable = r#"
version = "redirect-test"
safety_factor = 2.0
[daily_ceiling]
usd = 1.0
[request_budget_defaults]
planning_usd = 1.0
execution_usd = 1.0
[routes.probe]
provider = "openai-compatible"
model = "test-model"
min_useful_output_tokens = 1
input_usd_per_token = 0.000001
cached_input_usd_per_token = 0.000001
output_usd_per_token = 0.000001
expected_case_usd = 0.01
"#
    .parse()
    .expect("openai routing");
    let openai_gateway = Gateway::new(
        openai_routing,
        OpenAiCompatibleClient::new(
            format!("http://{address}"),
            "test-key",
            Duration::from_secs(5),
        )
        .expect("default provider"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    );
    let req = request();
    let session = openai_gateway
        .start_session(
            &req.route_class,
            req.stage_budget,
            req.remaining_request_usd,
            &req.request_id,
            &req.stage_id,
        )
        .await
        .expect("session");
    let mut retries = 0;
    let err = session
        .invoke_with_transport_retry(req, 3, |_| retries += 1)
        .await
        .expect_err("302 must not retry");
    assert!(matches!(
        err,
        GatewayError::Provider(model_gateway::ProviderError::InvalidResponse(_))
    ));
    assert_eq!(retries, 0);
    server.abort();
    assert!(
        !trap_hit.load(Ordering::SeqCst),
        "HTTP client must never follow redirects"
    );
}

#[tokio::test]
#[ignore = "makes a billable /v1/messages request to OpenRouter; requires OPENROUTER_API_KEY"]
async fn openrouter_messages_facade_is_accessible_through_gateway() {
    let key = env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY must be set");
    assert!(
        !key.trim().is_empty(),
        "OPENROUTER_API_KEY must not be empty"
    );
    let model = env::var("OPENROUTER_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.to_owned());
    assert!(
        !model.trim().is_empty(),
        "OPENROUTER_MODEL must not be empty"
    );

    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new_without_default_provider(
        routing(&model),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    )
    .with_openrouter_provider(
        OpenAiCompatibleClient::new(OPENROUTER_BASE, &key, Duration::from_secs(120))
            .expect("OpenRouter client"),
    );

    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback"))
        .await
        .expect("facade");
    let identity = FacadeIdentity {
        request_id: "openrouter-messages-probe".to_owned(),
        stage_id: "openrouter-messages-probe".to_owned(),
        stage_name: "probe".to_owned(),
    };
    let registration = facade
        .register(
            identity.clone(),
            StageBudget {
                cost_usd: 1.0,
                wall_time_seconds: 120,
                max_agent_turns: 2,
            },
            1.0,
            1,
        )
        .await
        .expect("registration");

    // Exact captured Claude Code 2.1.331 wire payload, asking the model to
    // invoke the declared `Bash` tool. The facade splices the pinned
    // OpenRouter model over `claude-sonnet-4-6`.
    let body = include_str!("fixtures/claude-2.1.331-req-001.body.json").replace(
        "Reply with exactly the words CAPTURE OK and nothing else.",
        "Use the Bash tool to run: echo hello",
    );

    let client = reqwest::Client::new();
    let response = client
        .post(format!(
            "http://{}/v1/messages?beta=true",
            facade.local_addr()
        ))
        .bearer_auth(&registration.token)
        .header("anthropic-version", "2023-06-01")
        .header("x-mambo-request-id", &identity.request_id)
        .header("x-mambo-stage-id", &identity.stage_id)
        .header("x-mambo-stage-name", &identity.stage_name)
        .body(body)
        .send()
        .await
        .expect("facade request");
    let status = response.status();
    let sse = response.text().await.expect("response body");
    facade.shutdown().await;

    assert_eq!(
        status,
        reqwest::StatusCode::OK,
        "OpenRouter /v1/messages failed with HTTP {status}"
    );
    assert!(
        sse.contains("message_stop"),
        "expected message_stop event in SSE stream"
    );
    assert!(
        sse.contains("\"type\":\"tool_use\""),
        "expected tool_use block in Claude Messages SSE stream"
    );

    let rows = store.0.lock().expect("store lock").clone();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.invocation.provider, "openrouter");
    assert_eq!(row.invocation.model, model);
    assert!(row.invocation.input_tokens > 0);
    assert!(row.invocation.output_tokens > 0);
    let cost = row.invocation.cost_usd.expect("attributed cost");
    println!(
        "OpenRouter /v1/messages model {model}: input={} cached={:?} output={} cost=${cost:.8} tool_use=true",
        row.invocation.input_tokens,
        row.invocation.cached_input_tokens,
        row.invocation.output_tokens,
    );
}
