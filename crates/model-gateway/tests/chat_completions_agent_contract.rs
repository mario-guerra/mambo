//! `/v1/chat/completions` agent-contract conformance tests
//! (MAMBO-40175-03-F2).
//!
//! These tests exercise the real facade route over loopback sockets and
//! prove the three verified gateway behaviors the `mambo-agent` harness
//! depends on:
//!
//! 1. lease verification rejects absent, invalid, and revoked (expired)
//!    tokens with the existing facade 401 status and bodies;
//! 2. budget exhaustion emits the verified 429 budget-stop status and
//!    discriminator body shared with `crates/mambo-agent/tests/fixtures/
//!    budget-stop.json`;
//! 3. a successful call settles the provider-reported `usage.cost` (USD)
//!    through the existing attribution and daily-ledger path.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{Router, extract::State, http::header, routing::post};
use model_gateway::{
    AttributionRow, AttributionStore, BudgetStop, FacadeHandle, FacadeIdentity, Gateway,
    InMemoryDailySpendLedger, NoopSpanSink, OpenAiCompatibleClient, RoutingTable, StageBudget,
    StoreFuture, handler,
};
use tokio::net::TcpListener;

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

fn shipped_routing() -> RoutingTable {
    RoutingTable::load(workspace_root().join("config/routing.v2.toml"))
        .expect("routing table loads")
}

fn openrouter_routing() -> RoutingTable {
    // Test-local model name and prices (never a routed identifier).
    "version = \"chat-agent-contract-test\"\n\
     safety_factor = 2.0\n\
     [daily_ceiling]\n\
     usd = 200.0\n\
     [request_budget_defaults]\n\
     planning_usd = 5.0\n\
     execution_usd = 30.0\n\
     [routes.probe]\n\
     provider = \"openrouter\"\n\
     model = \"chat-agent-test-model\"\n\
     min_useful_output_tokens = 1\n\
     input_usd_per_token = 0.000001\n\
     cached_input_usd_per_token = 0.000001\n\
     output_usd_per_token = 0.000001\n\
     expected_case_usd = 0.01\n"
        .parse()
        .expect("openrouter test routing table")
}

const TIMEOUT: Duration = Duration::from_secs(5);

const CHAT_SSE_WITHOUT_COST: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"agent reply\"},\"finish_reason\":\"stop\"}]}\n\n\
data: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30,\"prompt_tokens_details\":{\"cached_tokens\":20}}}\n\n\
data: [DONE]\n\n";

const CHAT_SSE_WITH_REPORTED_COST: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"agent reply\"},\"finish_reason\":\"stop\"}]}\n\n\
data: {\"choices\":[],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30,\"prompt_tokens_details\":{\"cached_tokens\":20},\"cost\":0.00123}}\n\n\
data: [DONE]\n\n";

fn codex_identity() -> FacadeIdentity {
    FacadeIdentity {
        request_id: "req-1".to_owned(),
        stage_id: "stage-1".to_owned(),
        stage_name: "review".to_owned(),
    }
}

fn openrouter_identity() -> FacadeIdentity {
    FacadeIdentity {
        request_id: "req-1".to_owned(),
        stage_id: "stage-1".to_owned(),
        stage_name: "probe".to_owned(),
    }
}

fn budget(max_agent_turns: u64) -> StageBudget {
    StageBudget {
        cost_usd: 2.0,
        wall_time_seconds: 60,
        max_agent_turns,
    }
}

fn chat_body() -> String {
    "{\"model\":\"mambo\",\"stream\":true,\"messages\":[{\"role\":\"system\",\"content\":\"You are the code stage.\"},{\"role\":\"user\",\"content\":\"implement the ticket\"}],\"max_completion_tokens\":512}"
        .to_owned()
}

fn completions_url(facade: &FacadeHandle) -> String {
    format!("http://{}/v1/chat/completions", facade.local_addr())
}

fn conforming(
    client: &reqwest::Client,
    url: &str,
    token: &str,
    identity: &FacadeIdentity,
) -> reqwest::RequestBuilder {
    client
        .post(url)
        .bearer_auth(token)
        .header("x-mambo-request-id", &identity.request_id)
        .header("x-mambo-stage-id", &identity.stage_id)
        .header("x-mambo-stage-name", &identity.stage_name)
        .body(chat_body())
}

async fn spawn_provider(responses: Vec<&'static str>) -> (String, tokio::task::JoinHandle<()>) {
    let script = Arc::new(Mutex::new(VecDeque::from(responses)));
    let app = Router::new()
        .route(
            "/v1/chat/completions",
            post(
                |State(script): State<Arc<Mutex<VecDeque<&'static str>>>>| async move {
                    let body = script
                        .lock()
                        .expect("provider script lock")
                        .pop_front()
                        .expect("scripted provider response");
                    ([(header::CONTENT_TYPE, "text/event-stream")], body)
                },
            ),
        )
        .with_state(script);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("provider address");
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve provider");
    });
    (format!("http://{address}"), server)
}

struct Harness {
    facade: FacadeHandle,
    store: Arc<MemoryStore>,
    ledger: Arc<InMemoryDailySpendLedger>,
    client: reqwest::Client,
    provider: tokio::task::JoinHandle<()>,
}

async fn openai_harness(responses: Vec<&'static str>) -> Harness {
    let (base_url, provider) = spawn_provider(responses).await;
    let store = Arc::new(MemoryStore::default());
    let ledger = Arc::new(InMemoryDailySpendLedger::default());
    let gateway = Gateway::new(
        shipped_routing(),
        OpenAiCompatibleClient::new(base_url, "internal-key", TIMEOUT).expect("provider client"),
        store.clone(),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback"))
        .await
        .expect("facade binds loopback");
    Harness {
        facade,
        store,
        ledger,
        client: reqwest::Client::new(),
        provider,
    }
}

async fn openrouter_harness(responses: Vec<&'static str>) -> Harness {
    let (base_url, provider) = spawn_provider(responses).await;
    let store = Arc::new(MemoryStore::default());
    let ledger = Arc::new(InMemoryDailySpendLedger::default());
    let gateway = Gateway::new_without_default_provider(
        openrouter_routing(),
        store.clone(),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    )
    .with_openrouter_provider(
        OpenAiCompatibleClient::new(base_url, "test-key", TIMEOUT).expect("openrouter client"),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback"))
        .await
        .expect("facade binds loopback");
    Harness {
        facade,
        store,
        ledger,
        client: reqwest::Client::new(),
        provider,
    }
}

#[tokio::test]
async fn chat_route_rejects_absent_invalid_and_revoked_lease_tokens_with_existing_auth_rejection() {
    let harness = openai_harness(Vec::new()).await;
    let url = completions_url(&harness.facade);
    let identity = codex_identity();

    // Absent bearer token.
    let response = harness
        .client
        .post(&url)
        .body(chat_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status().as_u16(), handler::AUTH_REJECTION_STATUS);
    assert_eq!(
        response.text().await.expect("body"),
        handler::MISSING_BEARER_BODY
    );

    // Invalid (never minted) bearer token.
    let response = conforming(&harness.client, &url, &"0".repeat(64), &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status().as_u16(), handler::AUTH_REJECTION_STATUS);
    assert_eq!(
        response.text().await.expect("body"),
        handler::UNKNOWN_TOKEN_BODY
    );

    // A revoked lease token is dead (the registration window is the token
    // lifetime): rejected with the same auth-rejection status and body.
    let registration = harness
        .facade
        .register(identity.clone(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 0);
    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status().as_u16(), handler::AUTH_REJECTION_STATUS);
    assert_eq!(
        response.text().await.expect("body"),
        handler::UNKNOWN_TOKEN_BODY
    );

    assert!(harness.store.0.lock().expect("rows").is_empty());
    harness.facade.shutdown().await;
    harness.provider.abort();
}

#[tokio::test]
async fn chat_route_budget_exhaustion_emits_the_verified_status_and_body_discriminator() {
    let harness = openai_harness(vec![CHAT_SSE_WITHOUT_COST]).await;
    let url = completions_url(&harness.facade);
    let identity = codex_identity();
    let registration = harness
        .facade
        .register(identity.clone(), budget(1), 15.0, 1)
        .await
        .expect("registration admits");

    let first = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(first.status(), 200);

    let second = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(second.status().as_u16(), handler::BUDGET_STOP_STATUS);
    assert_eq!(
        second
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some(handler::BUDGET_STOP_CONTENT_TYPE)
    );
    let body = second.text().await.expect("refusal body");
    assert_eq!(
        body,
        handler::budget_stop_body(&BudgetStop::TurnCapExceeded)
    );
    assert!(body.starts_with(handler::BUDGET_STOP_BODY_PREFIX));

    // The shared fixture pins the same verified shape across the emitter
    // and the mambo-agent mapper.
    let fixture = include_str!("../../mambo-agent/tests/fixtures/budget-stop.json");
    assert!(
        fixture.contains("budget enforcement stopped invocation: TurnCapExceeded"),
        "shared fixture must pin the emitted body: {fixture}"
    );

    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 1);
    assert_eq!(report.budget_stop, Some(BudgetStop::TurnCapExceeded));
    harness.facade.shutdown().await;
    harness.provider.abort();
}

#[tokio::test]
async fn chat_route_settles_reported_usage_cost_in_usd_through_the_ledger() {
    let harness = openrouter_harness(vec![CHAT_SSE_WITH_REPORTED_COST]).await;
    let url = completions_url(&harness.facade);
    let identity = openrouter_identity();
    let registration = harness
        .facade
        .register(identity.clone(), budget(2), 15.0, 1)
        .await
        .expect("registration admits");

    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    let sse = response.text().await.expect("sse body");
    assert!(sse.contains("\"prompt_tokens\":120"));

    let rows = harness.store.0.lock().expect("rows").clone();
    assert_eq!(rows.len(), 1);
    let invocation = &rows[0].invocation;
    assert_eq!(invocation.provider, "openrouter");
    assert_eq!(invocation.model, "chat-agent-test-model");
    assert_eq!(invocation.input_tokens, 120);
    assert_eq!(invocation.cached_input_tokens, Some(20));
    assert_eq!(invocation.output_tokens, 30);
    // The reported usage.cost is recorded in USD at its exact scale — not
    // derived from the price card (which would yield 0.00015 here).
    assert_eq!(invocation.cost_usd, Some(0.00123));
    assert_eq!(invocation.accounting, contracts::Accounting::GatewayMetered);

    // The matching slice of the admission reservation was released and the
    // cost settled into the daily ledger's attributed spend in USD.
    let (reserved_before_rollover, attributed) = harness.ledger.today();
    assert!((attributed - 0.00123).abs() < 1e-12);
    assert!((reserved_before_rollover - (0.02 - 0.00123)).abs() < 1e-12);

    harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    let (reserved, attributed) = harness.ledger.today();
    assert_eq!(reserved, 0.0);
    assert!((attributed - 0.00123).abs() < 1e-12);
    harness.facade.shutdown().await;
    harness.provider.abort();
}
