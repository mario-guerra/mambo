use std::{
    env,
    sync::{Arc, Mutex},
    time::Duration,
};

use model_gateway::{
    AttributionRow, AttributionStore, ContextSegment, DynamicSegment, Gateway, GatewayError,
    GatewayRequest, InMemoryDailySpendLedger, NoopSpanSink, OpenAiCompatibleClient, PromptAssembly,
    RoutingTable, SchemaSegment, StageBudget, StaticSegment, StoreFuture,
};

const DEFAULT_MODEL: &str = "deepseek/deepseek-v4-flash";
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

async fn probe(base: &str, api_key: &str, model: &str) -> Result<(), GatewayError> {
    // These prices are test-only budget inputs, not an OpenRouter price card.
    let routing: RoutingTable = format!(
        r#"
version = "openrouter-test"
safety_factor = 2.0
[daily_ceiling]
usd = 1.0
[request_budget_defaults]
planning_usd = 1.0
execution_usd = 1.0
[routes.probe]
provider = "openai-compatible"
model = {}
min_useful_output_tokens = 1
input_usd_per_token = 0.000001
cached_input_usd_per_token = 0.000001
output_usd_per_token = 0.000001
expected_case_usd = 0.01
"#,
        toml::Value::String(model.to_owned())
    )
    .parse()?;
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        routing,
        OpenAiCompatibleClient::new(base, api_key, Duration::from_secs(120))?,
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    );
    let result = gateway
        .invoke(GatewayRequest {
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
        })
        .await?;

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
    Ok(())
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
    probe(OPENROUTER_BASE, &key, &model)
        .await
        .unwrap_or_else(|error| panic!("OpenRouter gateway probe failed: {error}"));
}

#[tokio::test]
async fn gateway_probe_uses_chat_stream_and_records_usage() {
    use axum::{Router, http::HeaderMap, routing::post};
    use tokio::net::TcpListener;

    let app = Router::new().route(
        "/v1/chat/completions",
        post(|headers: HeaderMap, body: String| async move {
            assert_eq!(headers["authorization"], "Bearer test-key");
            assert!(body.contains(r#""model":"deepseek/deepseek-v4-flash""#));
            assert!(body.contains(r#""stream":true"#));
            assert!(body.contains(r#""include_usage":true"#));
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
    result.expect("mock gateway probe");
}
