//! Hermetic facade conformance tests (SALSA-2-10-02, N7).
//!
//! Everything here runs on loopback sockets owned by the test process: the
//! facade listener and a scripted mock provider. No Docker, no network, no
//! credentials — these tests are deliberately ungated so the fail-closed
//! facade paths are exercised on every `cargo test` run.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use model_gateway::{
    AnthropicMessagesClient, AttributionRow, AttributionStore, DailySpendLedger, FacadeError,
    FacadeEvent, FacadeHandle, FacadeIdentity, Gateway, GatewayError, InMemoryDailySpendLedger,
    LedgerFuture, NoopSpanSink, OpenAiCompatibleClient, ReserveOutcome, RoutingTable, StageBudget,
    StoreFuture, wire_profile,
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

/// Routing for the Claude-relay tests. MAMBO-8-03 repointed every ACTIVE
/// route at the OpenAI platform, so the shipped table no longer pins any
/// stage to the Anthropic Messages relay — which stays supported, not
/// active. These tests pin `code` to the relay with the pre-swap card
/// (and keep `review` OpenAI-pinned for the cross-surface case) so the
/// surface keeps its full coverage.
fn claude_routing() -> RoutingTable {
    "version = \"routing.v2\"\n\
     safety_factor = 2.0\n\
     [daily_ceiling]\n\
     usd = 200.0\n\
     [request_budget_defaults]\n\
     planning_usd = 5.0\n\
     execution_usd = 30.0\n\
     [routes.code]\n\
     provider = \"anthropic-messages\"\n\
     model = \"claude-sonnet-5\"\n\
     min_useful_output_tokens = 256\n\
     input_usd_per_token = 0.000003\n\
     cached_input_usd_per_token = 0.0000003\n\
     output_usd_per_token = 0.000015\n\
     expected_case_usd = 1.00\n\
     [routes.review]\n\
     provider = \"openai-compatible\"\n\
     model = \"review-test-model\"\n\
     min_useful_output_tokens = 128\n\
     input_usd_per_token = 0.000002\n\
     cached_input_usd_per_token = 0.0000001\n\
     output_usd_per_token = 0.00001\n\
     expected_case_usd = 0.30\n"
        .parse()
        .expect("claude test routing table")
}

/// Scripted per-connection provider behavior.
#[derive(Clone, Copy)]
enum Behavior {
    /// Serve a well-formed completion.
    Respond,
    /// Serve a canned responses-API SSE stream (SALSA-2-20).
    RespondResponsesSse,
    /// Serve a canned Anthropic Messages SSE stream (SALSA-3-31 Phase B).
    RespondMessagesSse,
    /// Accept, then close without writing — a transport-class failure.
    DropConnection,
    /// Serve HTTP 500 — a non-retryable server failure.
    ServerError,
    /// Serve a successful completion with a caller-specified metered usage.
    RespondWithUsage {
        input_tokens: u64,
        output_tokens: u64,
    },
}

const PROVIDER_BODY: &str = "{\"choices\":[{\"message\":{\"content\":\"agent reply\"},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":120,\"completion_tokens\":30,\"prompt_tokens_details\":{\"cached_tokens\":20}}}";

/// The responses-API SSE sequence the feasibility probe observed upstream
/// (abridged); `response.completed` carries the authoritative usage.
const RESPONSES_SSE_BODY: &str = "event: response.created\n\
data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_stub\"}}\n\n\
event: response.output_item.added\n\
data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[]}}\n\n\
event: response.output_text.delta\n\
data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"stub says hi\"}\n\n\
event: response.output_item.done\n\
data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"stub says hi\"}]}}\n\n\
event: response.completed\n\
data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_stub\",\"usage\":{\"input_tokens\":200,\"input_tokens_details\":{\"cached_tokens\":50},\"output_tokens\":40,\"output_tokens_details\":{\"reasoning_tokens\":0},\"total_tokens\":240}}}\n\n";

/// The Anthropic Messages SSE sequence a conformant reply carries (the
/// exact event order the SALSA-3-31 capture listener hand-authored):
/// `message_start` holds the authoritative input/cache usage, the final
/// `message_delta` the authoritative cumulative output usage.
const MESSAGES_SSE_BODY: &str = "event: message_start\n\
data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_stub\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"stub-model\",\"content\":[],\"stop_reason\":null,\"usage\":{\"input_tokens\":150,\"cache_creation_input_tokens\":10,\"cache_read_input_tokens\":40,\"output_tokens\":1}}}\n\n\
event: content_block_start\n\
data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
event: ping\n\
data: {\"type\":\"ping\"}\n\n\
event: content_block_delta\n\
data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"stub says hi\"}}\n\n\
event: content_block_stop\n\
data: {\"type\":\"content_block_stop\",\"index\":0}\n\n\
event: message_delta\n\
data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":40}}\n\n\
event: message_stop\n\
data: {\"type\":\"message_stop\"}\n\n";

struct MockProvider {
    base_url: String,
    hits: Arc<AtomicUsize>,
    bodies: Arc<Mutex<Vec<String>>>,
}

/// A loopback mock provider serving one scripted behavior per connection,
/// recording every received request body. When the script is exhausted the
/// listener closes (subsequent connections are refused).
async fn mock_provider(behaviors: Vec<Behavior>) -> MockProvider {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock provider");
    let address = listener.local_addr().expect("mock address");
    let hits = Arc::new(AtomicUsize::new(0));
    let bodies = Arc::new(Mutex::new(Vec::new()));
    let (task_hits, task_bodies) = (Arc::clone(&hits), Arc::clone(&bodies));
    tokio::spawn(async move {
        for behavior in behaviors {
            let (mut stream, _) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(_) => return,
            };
            task_hits.fetch_add(1, Ordering::SeqCst);
            if matches!(behavior, Behavior::DropConnection) {
                drop(stream);
                continue;
            }
            let mut request_bytes = Vec::new();
            let mut buffer = [0_u8; 4096];
            let body_start = loop {
                let read = stream.read(&mut buffer).await.expect("read request");
                if read == 0 {
                    break None;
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
                        break Some(headers_end + 4);
                    }
                }
            };
            if let Some(body_start) = body_start {
                task_bodies.lock().expect("bodies mutex").push(
                    String::from_utf8(request_bytes[body_start..].to_vec())
                        .expect("UTF-8 provider request body"),
                );
            }
            let response = match behavior {
                Behavior::Respond => format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{PROVIDER_BODY}",
                    PROVIDER_BODY.len()
                ),
                Behavior::RespondWithUsage {
                    input_tokens,
                    output_tokens,
                } => {
                    let body = format!(
                        "{{\"choices\":[{{\"message\":{{\"content\":\"agent reply\"}},\"finish_reason\":\"stop\"}}],\"usage\":{{\"prompt_tokens\":{input_tokens},\"completion_tokens\":{output_tokens}}}}}"
                    );
                    format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                },
                Behavior::RespondResponsesSse => format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{RESPONSES_SSE_BODY}",
                    RESPONSES_SSE_BODY.len()
                ),
                Behavior::RespondMessagesSse => format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{MESSAGES_SSE_BODY}",
                    MESSAGES_SSE_BODY.len()
                ),
                Behavior::ServerError => {
                    "HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        .to_owned()
                }
                Behavior::DropConnection => unreachable!(),
            };
            stream
                .write_all(response.as_bytes())
                .await
                .expect("write provider response");
        }
    });
    MockProvider {
        base_url: format!("http://{address}"),
        hits,
        bodies,
    }
}

struct Harness {
    facade: FacadeHandle,
    store: Arc<MemoryStore>,
    provider: MockProvider,
    client: reqwest::Client,
}

async fn harness(behaviors: Vec<Behavior>) -> Harness {
    let provider = mock_provider(behaviors).await;
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new(provider.base_url.clone(), "internal-key", TIMEOUT)
            .expect("provider client"),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds loopback");
    Harness {
        facade,
        store,
        provider,
        client: reqwest::Client::new(),
    }
}

/// Like [`harness`], with the mock provider ALSO wired as the Anthropic
/// Messages upstream (SALSA-3-31 Phase B). A distinct credential stands in
/// for the separate `MAMBO_ANTHROPIC_*` resource/key pair.
async fn claude_harness(behaviors: Vec<Behavior>) -> Harness {
    let provider = mock_provider(behaviors).await;
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        claude_routing(),
        OpenAiCompatibleClient::new(provider.base_url.clone(), "internal-key", TIMEOUT)
            .expect("provider client"),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    )
    .with_anthropic_provider(
        AnthropicMessagesClient::new(provider.base_url.clone(), "anthropic-key", TIMEOUT)
            .expect("anthropic client"),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds loopback");
    Harness {
        facade,
        store,
        provider,
        client: reqwest::Client::new(),
    }
}

const TIMEOUT: Duration = Duration::from_secs(5);

fn identity() -> FacadeIdentity {
    FacadeIdentity {
        request_id: "req-1".to_owned(),
        stage_id: "stage-1".to_owned(),
        stage_name: "code".to_owned(),
    }
}

/// A stage pinned to an OpenAI-compatible route (`review` in the loaded
/// routing config) for the responses/chat surfaces: MAMBO-3-53 pins each
/// stage token to the relay surface its route's provider serves, and
/// `code` is Anthropic-pinned.
fn codex_identity() -> FacadeIdentity {
    FacadeIdentity {
        request_id: "req-1".to_owned(),
        stage_id: "stage-1".to_owned(),
        stage_name: "review".to_owned(),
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

/// A conforming frozen responses-profile body (SALSA-2-20). The model is a
/// placeholder the facade must ignore and replace; real model names exist
/// only under `config/`.
fn responses_body() -> String {
    "{\"model\":\"agent-asserted-model\",\"stream\":true,\"input\":[{\"type\":\"additional_tools\",\"tools\":[{\"type\":\"custom\",\"name\":\"exec\"}]},{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"say hi\"}]}],\"tool_choice\":\"auto\",\"parallel_tool_calls\":false,\"reasoning\":{\"effort\":\"low\"},\"store\":false,\"include\":[],\"prompt_cache_key\":\"k\",\"text\":{\"verbosity\":\"low\"},\"client_metadata\":{}}"
        .to_owned()
}

fn responses_url(facade: &FacadeHandle) -> String {
    format!("http://{}/v1/responses", facade.local_addr())
}

/// The committed operator capture (Claude Code 2.1.331), used VERBATIM as
/// the conforming Messages request body (SALSA-3-31 AC5).
fn messages_body() -> String {
    include_str!("fixtures/claude-2.1.331-req-001.body.json").to_owned()
}

/// The frozen endpoint enumeration: the pinned runtime POSTs
/// `/v1/messages?beta=true` (the exact captured form).
fn messages_url(facade: &FacadeHandle) -> String {
    format!("http://{}/v1/messages?beta=true", facade.local_addr())
}

/// A fully conforming Messages-route request for the given registration,
/// carrying the pinned runtime's protocol-selector header.
fn conforming_messages(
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
        .header("anthropic-version", "2023-06-01")
        .body(messages_body())
}

/// A fully conforming responses-route request for the given registration.
fn conforming_responses(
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
        .body(responses_body())
}

/// A fully conforming request for the given registration.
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

#[tokio::test]
async fn facade_refuses_non_loopback_binding_and_proves_loopback_local_addr() {
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "internal-key", TIMEOUT)
            .expect("provider client"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    );
    let refused =
        FacadeHandle::bind(gateway.clone(), "0.0.0.0:0".parse().expect("routable addr")).await;
    assert!(matches!(refused, Err(FacadeError::NotLoopback(_))));

    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("loopback bind");
    // E-SALSA-2-10-03 proof obligation (a): the actually-bound address is
    // loopback — no routable interface accepts connections.
    assert!(facade.local_addr().ip().is_loopback());
    facade.shutdown().await;
}

#[tokio::test]
async fn fail_closed_paths_reject_before_any_provider_or_session_invocation() {
    let harness = harness(Vec::new()).await;
    let registration = harness
        .facade
        .register(codex_identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = completions_url(&harness.facade);
    let identity = codex_identity();

    // Missing bearer token.
    let response = harness
        .client
        .post(&url)
        .body(chat_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 401);

    // A token that was never minted.
    let response = conforming(&harness.client, &url, &"0".repeat(64), &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 401);

    // Identity header mismatch, duplication, and absence.
    let response = harness
        .client
        .post(&url)
        .bearer_auth(&registration.token)
        .header("x-mambo-request-id", &identity.request_id)
        .header("x-mambo-stage-id", "someone-else")
        .header("x-mambo-stage-name", &identity.stage_name)
        .body(chat_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);
    // A duplicated identity header is ambiguous and fails closed.
    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .header("x-mambo-stage-id", "someone-else")
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);
    let response = harness
        .client
        .post(&url)
        .bearer_auth(&registration.token)
        .body(chat_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);

    // Frozen-profile violations: non-streaming and tool shapes.
    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .body(chat_body().replace("\"stream\":true", "\"stream\":false"))
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 400);
    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .body(chat_body().replace(
            "\"stream\":true",
            "\"stream\":true,\"tools\":[{\"type\":\"function\"}]",
        ))
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 400);

    // Revocation ends the registration window: the token is dead.
    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("active registration revokes");
    assert_eq!(report.requests_served, 0);
    assert_eq!(report.budget_stop, None);
    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 401);
    // Revocation is not repeatable-successful: the window is gone.
    assert!(
        harness
            .facade
            .revoke(&registration.registration_id)
            .await
            .is_none()
    );

    // The provider was never contacted and no attribution row exists.
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 0);
    assert!(harness.store.0.lock().expect("rows").is_empty());
    harness.facade.shutdown().await;
}

#[tokio::test]
async fn happy_path_streams_sse_reuses_the_token_and_attributes_the_stage_identity() {
    let harness = harness(vec![Behavior::Respond, Behavior::Respond]).await;
    let registration = harness
        .facade
        .register(codex_identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = completions_url(&harness.facade);
    let identity = codex_identity();

    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );
    let body = response.text().await.expect("sse body");
    assert!(body.contains("\"content\":\"agent reply\""));
    assert!(body.contains("\"finish_reason\":\"stop\""));
    assert!(body.contains("\"prompt_tokens\":120"));
    assert!(body.contains("\"completion_tokens\":30"));
    assert!(body.contains("\"cached_tokens\":20"));
    assert!(body.trim_end().ends_with("data: [DONE]"));

    // Same token again: multi-turn reuse is normal operation, not replay.
    let second = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(second.status(), 200);

    // Attribution rows carry the frozen stage identity and gateway-metered
    // accounting — the facade delegated through the admitted session.
    let rows = harness.store.0.lock().expect("rows").clone();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.request_id, "req-1");
        assert_eq!(row.stage_id, "stage-1");
        assert_eq!(row.invocation.input_tokens, 120);
        assert_eq!(
            row.invocation.accounting,
            contracts::Accounting::GatewayMetered
        );
    }

    // E2-15: tokenizer events report len().div_ceil(4) over the EXACT
    // provider-bound serialized request bytes the provider received.
    let bodies = harness.provider.bodies.lock().expect("bodies").clone();
    assert_eq!(bodies.len(), 2);
    let expected = u64::try_from(bodies[0].len().div_ceil(4)).expect("token fit");
    let events = harness.facade.events();
    let counted: Vec<u64> = events
        .iter()
        .filter_map(|event| match event {
            FacadeEvent::TokenizerCounted {
                actual_input_tokens,
                ..
            } => Some(*actual_input_tokens),
            _ => None,
        })
        .collect();
    assert_eq!(counted, vec![expected, expected]);
    assert!(events.iter().any(|event| matches!(
        event,
        FacadeEvent::WireProfileSelected { profile, .. }
            if *profile == wire_profile::RESPONSES_PROFILE_ID
    )));

    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 2);
    assert_eq!(report.budget_stop, None);

    // SALSA-2-21: the runner drains the buffered events exactly once at
    // revocation; a second drain observes an empty buffer.
    let drained = harness.facade.take_events();
    assert_eq!(drained, events);
    assert!(harness.facade.take_events().is_empty());
    assert!(harness.facade.events().is_empty());
    harness.facade.shutdown().await;
}

#[tokio::test]
async fn mid_stage_turn_cap_refusal_is_429_and_surfaces_in_the_revocation_report() {
    let harness = harness(vec![Behavior::Respond]).await;
    let registration = harness
        .facade
        .register(codex_identity(), budget(1), 15.0, 1)
        .await
        .expect("registration admits");
    let url = completions_url(&harness.facade);
    let identity = codex_identity();

    let first = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(first.status(), 200);

    // The one admitted session preserved turn accounting across requests:
    // the second call is a mid-stage budget refusal, not a fresh session.
    let second = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(second.status(), 429);
    assert!(
        second
            .text()
            .await
            .expect("refusal body")
            .contains("TurnCapExceeded")
    );
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 1);

    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 1);
    assert_eq!(
        report.budget_stop,
        Some(model_gateway::BudgetStop::TurnCapExceeded)
    );
    harness.facade.shutdown().await;
}

#[tokio::test]
async fn transport_failures_retry_within_one_turn_and_server_errors_do_not() {
    // First connection drops (transport failure), the retry succeeds.
    let harness = harness(vec![Behavior::DropConnection, Behavior::Respond]).await;
    let registration = harness
        .facade
        .register(codex_identity(), budget(1), 15.0, 2)
        .await
        .expect("registration admits");
    let url = completions_url(&harness.facade);
    let identity = codex_identity();

    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 2);
    assert!(
        harness
            .facade
            .events()
            .iter()
            .any(|event| matches!(event, FacadeEvent::TransportRetry { attempt: 2, .. }))
    );

    // Exactly ONE turn was consumed for the retried call: with
    // max_agent_turns = 1 the next request is the turn-cap refusal.
    let next = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(next.status(), 429);
    harness.facade.shutdown().await;

    // A provider 5xx is not transport-class: no retry, surfaced as 502.
    let harness = self::harness(vec![Behavior::ServerError, Behavior::Respond]).await;
    let registration = harness
        .facade
        .register(self::codex_identity(), budget(2), 15.0, 3)
        .await
        .expect("registration admits");
    let url = completions_url(&harness.facade);
    let response = conforming(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 502);
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 1);
    assert!(
        !harness
            .facade
            .events()
            .iter()
            .any(|event| matches!(event, FacadeEvent::TransportRetry { .. }))
    );
    harness.facade.shutdown().await;
}

/// SALSA-2-20 AC4: the responses route applies the same fail-closed gate
/// order as the chat route — 401 (missing/unknown token), 403
/// (absent/duplicated/mismatched identity), 400 (frozen wire parse) — all
/// before any provider or session invocation.
#[tokio::test]
async fn responses_route_gates_mirror_the_chat_route_and_fail_closed() {
    let harness = harness(Vec::new()).await;
    let registration = harness
        .facade
        .register(codex_identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = responses_url(&harness.facade);
    let identity = codex_identity();

    // Missing bearer token.
    let response = harness
        .client
        .post(&url)
        .body(responses_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 401);

    // A token that was never minted.
    let response = conforming_responses(&harness.client, &url, &"0".repeat(64), &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 401);

    // Identity header mismatch, duplication, and absence.
    let response = harness
        .client
        .post(&url)
        .bearer_auth(&registration.token)
        .header("x-mambo-request-id", &identity.request_id)
        .header("x-mambo-stage-id", "someone-else")
        .header("x-mambo-stage-name", &identity.stage_name)
        .body(responses_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);
    let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .header("x-mambo-stage-id", "someone-else")
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);
    let response = harness
        .client
        .post(&url)
        .bearer_auth(&registration.token)
        .body(responses_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);

    // Frozen-profile violations (AC2 shapes over the wire): non-streaming,
    // storing, unknown top-level key, empty input, malformed body.
    for bad in [
        responses_body().replace("\"stream\":true", "\"stream\":false"),
        responses_body().replace("\"store\":false", "\"store\":true"),
        responses_body().replace(
            "\"store\":false",
            "\"store\":false,\"max_output_tokens\":64",
        ),
        "{\"model\":\"m\",\"stream\":true,\"store\":false,\"input\":[]}".to_owned(),
        "not json".to_owned(),
    ] {
        let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
            .body(bad)
            .send()
            .await
            .expect("send");
        assert_eq!(response.status(), 400);
    }

    // The provider was never contacted and no attribution row exists.
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 0);
    assert!(harness.store.0.lock().expect("rows").is_empty());
    harness.facade.shutdown().await;
}

/// SALSA-2-20 AC1 (hermetic leg) + AC3: the responses route relays the
/// upstream SSE bytes verbatim, splices ONLY the routed model into the
/// provider-bound body, estimates input tokens over those exact bytes, and
/// records actual usage from `response.completed`.
#[tokio::test]
async fn responses_route_relays_upstream_sse_verbatim_and_accounts_completed_usage() {
    let harness = harness(vec![Behavior::RespondResponsesSse]).await;
    let registration = harness
        .facade
        .register(codex_identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = responses_url(&harness.facade);
    let identity = codex_identity();

    let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );
    // Verbatim relay: the agent receives exactly the upstream SSE bytes.
    let body = response.text().await.expect("sse body");
    assert_eq!(body, RESPONSES_SSE_BODY);

    // The provider-bound body is the agent request with ONLY the model
    // swapped: the agent-asserted model never reaches the provider, and
    // everything after it (including the in-input tool declarations) is
    // byte-identical.
    let bodies = harness.provider.bodies.lock().expect("bodies").clone();
    assert_eq!(bodies.len(), 1);
    assert!(!bodies[0].contains("agent-asserted-model"));
    let sent_tail = responses_body()
        .split_once(",\"stream\":true,")
        .expect("conforming body carries stream")
        .1
        .to_owned();
    assert!(bodies[0].ends_with(&format!(",\"stream\":true,{sent_tail}")));
    assert!(bodies[0].contains("\"type\":\"additional_tools\""));

    // E2-15: the tokenizer event is len().div_ceil(4) over the EXACT
    // provider-bound serialized bytes the provider received.
    let expected = u64::try_from(bodies[0].len().div_ceil(4)).expect("token fit");
    assert!(harness.facade.events().iter().any(|event| matches!(
        event,
        FacadeEvent::TokenizerCounted { actual_input_tokens, .. }
            if *actual_input_tokens == expected
    )));

    // AC3: actual usage comes from the response.completed event.
    let rows = harness.store.0.lock().expect("rows").clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].request_id, "req-1");
    assert_eq!(rows[0].stage_id, "stage-1");
    assert_eq!(rows[0].invocation.input_tokens, 200);
    assert_eq!(rows[0].invocation.cached_input_tokens, Some(50));
    assert_eq!(rows[0].invocation.output_tokens, 40);
    assert_eq!(
        rows[0].invocation.accounting,
        contracts::Accounting::GatewayMetered
    );

    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 1);
    assert_eq!(report.budget_stop, None);
    harness.facade.shutdown().await;
}

/// SALSA-2-20 AC3: when the input estimate over the provider-bound bytes
/// exceeds the remaining budget, the responses route refuses with 429
/// BEFORE any upstream call, and the stop surfaces in the revocation report.
#[tokio::test]
async fn responses_route_budget_stop_is_429_before_any_upstream_call() {
    let harness = harness(Vec::new()).await;
    let route = routing().route("review").expect("review route").clone();
    // The tightest admissible stage budget for the route; an input estimate
    // whose cost exceeds it must be refused before any spend.
    let stage_budget = StageBudget {
        cost_usd: route.expected_case_usd,
        wall_time_seconds: 60,
        max_agent_turns: 8,
    };
    let registration = harness
        .facade
        .register(codex_identity(), stage_budget, 15.0, 1)
        .await
        .expect("registration admits");
    let url = responses_url(&harness.facade);
    let identity = codex_identity();

    // Pad the user text until the deterministic estimate over the
    // provider-bound bytes costs more than the whole stage budget.
    let oversized_tokens =
        (route.expected_case_usd / route.price.input_usd_per_token).ceil() as usize + 1024;
    let padding = "x".repeat(oversized_tokens * 4);
    let body = responses_body().replace("say hi", &padding);

    let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .body(body)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 429);
    assert!(
        response
            .text()
            .await
            .expect("refusal body")
            .contains("FirstCallInputCostExceedsRemaining")
    );
    // No upstream call, no attribution row: the refusal happened first.
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 0);
    assert!(harness.store.0.lock().expect("rows").is_empty());

    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 0);
    assert_eq!(
        report.budget_stop,
        Some(model_gateway::BudgetStop::FirstCallInputCostExceedsRemaining)
    );
    harness.facade.shutdown().await;
}

/// SALSA-2-20: transport-class failures on the responses route retry within
/// the single admitted budget decision — and because the upstream stream is
/// fully buffered before relay, every retry happens before the first relayed
/// byte. Non-transport upstream errors surface as 502 without retry.
#[tokio::test]
async fn responses_route_transport_retries_reuse_one_turn_and_server_errors_are_502() {
    let harness = harness(vec![
        Behavior::DropConnection,
        Behavior::RespondResponsesSse,
    ])
    .await;
    let registration = harness
        .facade
        .register(codex_identity(), budget(1), 15.0, 2)
        .await
        .expect("registration admits");
    let url = responses_url(&harness.facade);
    let identity = codex_identity();

    let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 2);
    assert!(
        harness
            .facade
            .events()
            .iter()
            .any(|event| matches!(event, FacadeEvent::TransportRetry { attempt: 2, .. }))
    );

    // Exactly ONE turn was consumed for the retried call: with
    // max_agent_turns = 1 the next request is the turn-cap refusal, again
    // before any upstream call.
    let next = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(next.status(), 429);
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 2);
    harness.facade.shutdown().await;

    // A provider 5xx is not transport-class: no retry, surfaced as 502.
    let harness = self::harness(vec![Behavior::ServerError, Behavior::RespondResponsesSse]).await;
    let registration = harness
        .facade
        .register(self::codex_identity(), budget(2), 15.0, 3)
        .await
        .expect("registration admits");
    let url = responses_url(&harness.facade);
    let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 502);
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 1);
    drop(registration);
    harness.facade.shutdown().await;
}

// SALSA-3-28: settlement releases an admitted session's unconsumed daily reservation.
#[tokio::test]
async fn revoke_releases_remaining_daily_reservation_once() {
    let ledger = Arc::new(InMemoryDailySpendLedger::default());
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "internal-key", TIMEOUT)
            .expect("provider client"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds");
    let registration = facade
        .register(identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    assert!(ledger.today().0 > 0.0);

    facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(ledger.today().0, 0.0);
    assert!(facade.revoke(&registration.registration_id).await.is_none());
    facade.shutdown().await;
}

#[tokio::test]
async fn shutdown_settles_every_remaining_daily_reservation() {
    let ledger = Arc::new(InMemoryDailySpendLedger::default());
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "internal-key", TIMEOUT)
            .expect("provider client"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds");
    facade
        .register(identity(), budget(8), 15.0, 1)
        .await
        .expect("first registration");
    let mut second = identity();
    second.stage_id = "stage-2".to_owned();
    facade
        .register(second, budget(8), 15.0, 1)
        .await
        .expect("second registration");
    assert!(ledger.today().0 > 0.0);

    facade.shutdown().await;
    assert_eq!(ledger.today().0, 0.0);
}

struct RecordingSettlementLedger {
    inner: InMemoryDailySpendLedger,
    reconciliations: Mutex<Vec<(f64, f64)>>,
    settlements: Mutex<Vec<f64>>,
}

impl RecordingSettlementLedger {
    fn successful() -> Self {
        Self {
            inner: InMemoryDailySpendLedger::default(),
            reconciliations: Mutex::new(Vec::new()),
            settlements: Mutex::new(Vec::new()),
        }
    }

    fn today(&self) -> (f64, f64) {
        self.inner.today()
    }

    fn reconciliations(&self) -> Vec<(f64, f64)> {
        self.reconciliations
            .lock()
            .expect("reconciliations")
            .clone()
    }

    fn settlements(&self) -> Vec<f64> {
        self.settlements.lock().expect("settlements").clone()
    }
}

impl DailySpendLedger for RecordingSettlementLedger {
    fn reserve<'a>(
        &'a self,
        reservation_id: &'a str,
        request_id: &'a str,
        charge_usd: f64,
        ceiling_usd: f64,
    ) -> LedgerFuture<'a, ReserveOutcome> {
        self.inner
            .reserve(reservation_id, request_id, charge_usd, ceiling_usd)
    }

    fn reconcile<'a>(
        &'a self,
        reservation_id: &'a str,
        attributed_usd: f64,
        release_usd: f64,
    ) -> LedgerFuture<'a, ()> {
        self.reconciliations
            .lock()
            .expect("reconciliations")
            .push((attributed_usd, release_usd));
        self.inner
            .reconcile(reservation_id, attributed_usd, release_usd)
    }

    fn settle<'a>(&'a self, reservation_id: &'a str) -> LedgerFuture<'a, f64> {
        Box::pin(async move {
            let released = self.inner.settle(reservation_id).await?;
            self.settlements.lock().expect("settlements").push(released);
            Ok(released)
        })
    }

    fn settle_request<'a>(&'a self, request_id: &'a str) -> LedgerFuture<'a, f64> {
        self.inner.settle_request(request_id)
    }
}

struct FailingSettlementLedger {
    settle_calls: AtomicUsize,
}

impl DailySpendLedger for FailingSettlementLedger {
    fn reserve<'a>(
        &'a self,
        _reservation_id: &'a str,
        _request_id: &'a str,
        _charge_usd: f64,
        _ceiling_usd: f64,
    ) -> LedgerFuture<'a, ReserveOutcome> {
        Box::pin(async {
            Ok(ReserveOutcome::Admitted {
                utc_day: "2026-01-01".to_owned(),
            })
        })
    }

    fn reconcile<'a>(
        &'a self,
        _reservation_id: &'a str,
        _attributed_usd: f64,
        _release_usd: f64,
    ) -> LedgerFuture<'a, ()> {
        Box::pin(async { Err(GatewayError::Ledger("offline".to_owned())) })
    }

    fn settle<'a>(&'a self, _reservation_id: &'a str) -> LedgerFuture<'a, f64> {
        self.settle_calls.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Err(GatewayError::Ledger("offline".to_owned())) })
    }

    fn settle_request<'a>(&'a self, _request_id: &'a str) -> LedgerFuture<'a, f64> {
        Box::pin(async { Err(GatewayError::Ledger("offline".to_owned())) })
    }
}

#[tokio::test]
async fn revoke_settles_only_the_remaining_reservation_after_attribution() {
    let provider = mock_provider(vec![Behavior::Respond]).await;
    let ledger = Arc::new(RecordingSettlementLedger::successful());
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new(provider.base_url.clone(), "internal-key", TIMEOUT)
            .expect("provider client"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds");
    let registration = facade
        .register(codex_identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let response = conforming(
        &reqwest::Client::new(),
        &completions_url(&facade),
        &registration.token,
        &codex_identity(),
    )
    .send()
    .await
    .expect("send");
    assert_eq!(response.status(), 200);

    let (remaining_before_revoke, attributed_before_revoke) = ledger.today();
    assert!(remaining_before_revoke > 0.0);
    assert!(attributed_before_revoke > 0.0);
    assert_eq!(ledger.reconciliations().len(), 1);

    facade
        .revoke(&registration.registration_id)
        .await
        .expect("revoke completes");
    assert_eq!(ledger.today(), (0.0, attributed_before_revoke));
    // MAMBO-5-07: settlement closes the reservation row by id and releases
    // exactly the durable remainder — the invoke-time reconcile stays the
    // only reconciliation.
    assert_eq!(ledger.reconciliations().len(), 1);
    let settlements = ledger.settlements();
    assert_eq!(settlements.len(), 1);
    assert!((settlements[0] - remaining_before_revoke).abs() < 1e-9);
    let _ = facade.shutdown().await;
}

#[tokio::test]
async fn revoke_after_complete_attribution_skips_settlement_reconciliation() {
    let provider = mock_provider(vec![Behavior::RespondWithUsage {
        input_tokens: 120,
        output_tokens: 200_000,
    }])
    .await;
    let ledger = Arc::new(RecordingSettlementLedger::successful());
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new(provider.base_url.clone(), "internal-key", TIMEOUT)
            .expect("provider client"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds");
    let registration = facade
        .register(codex_identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let response = conforming(
        &reqwest::Client::new(),
        &completions_url(&facade),
        &registration.token,
        &codex_identity(),
    )
    .send()
    .await
    .expect("send");
    assert_eq!(response.status(), 200);
    assert_eq!(ledger.today().0, 0.0);
    let reconciliations_before_revoke = ledger.reconciliations();
    assert_eq!(reconciliations_before_revoke.len(), 1);

    facade
        .revoke(&registration.registration_id)
        .await
        .expect("revoke completes");
    assert_eq!(ledger.reconciliations(), reconciliations_before_revoke);
    // A fully attributed session has nothing left to close: no settlement.
    assert!(ledger.settlements().is_empty());
    let _ = facade.shutdown().await;
}

#[tokio::test]
async fn settlement_failures_are_drained_after_revoke_and_shutdown() {
    let ledger = Arc::new(FailingSettlementLedger {
        settle_calls: AtomicUsize::new(0),
    });
    let gateway = Gateway::new(
        routing(),
        OpenAiCompatibleClient::new("http://127.0.0.1:1", "internal-key", TIMEOUT)
            .expect("provider client"),
        Arc::new(MemoryStore::default()),
        Arc::new(NoopSpanSink),
        ledger.clone(),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds");
    let first = facade
        .register(identity(), budget(8), 15.0, 1)
        .await
        .expect("first registration");
    facade
        .revoke(&first.registration_id)
        .await
        .expect("revoke completes");
    let revoke_events = facade.take_events();
    assert!(revoke_events.iter().any(|event| matches!(event, FacadeEvent::SettlementFailed { registration_id } if registration_id == &first.registration_id)));

    let mut second_identity = identity();
    second_identity.stage_id = "stage-2".to_owned();
    let second = facade
        .register(second_identity, budget(8), 15.0, 1)
        .await
        .expect("second registration");
    let mut third_identity = identity();
    third_identity.stage_id = "stage-3".to_owned();
    let third = facade
        .register(third_identity, budget(8), 15.0, 1)
        .await
        .expect("third registration");

    let shutdown_events = facade.shutdown().await;
    assert_eq!(ledger.settle_calls.load(Ordering::SeqCst), 3);
    for registration_id in [&second.registration_id, &third.registration_id] {
        assert!(shutdown_events.iter().any(|event| matches!(event, FacadeEvent::SettlementFailed { registration_id: failed_registration_id } if failed_registration_id == registration_id)));
    }
}

/// SALSA-3-31 AC4/AC5/AC7 (hermetic leg): the Messages route serves the
/// COMMITTED capture fixture verbatim — relaying the upstream Messages SSE
/// bytes untouched, splicing ONLY the routed model into the provider-bound
/// body, estimating input tokens over those exact bytes, and recording a
/// Codex-schema attribution row from the `message_start`/`message_delta`
/// usage events.
#[tokio::test]
async fn messages_route_serves_the_committed_fixture_and_accounts_sse_usage() {
    let harness = claude_harness(vec![Behavior::RespondMessagesSse]).await;
    let registration = harness
        .facade
        .register(identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = messages_url(&harness.facade);
    let identity = identity();

    let response = conforming_messages(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok()),
        Some("text/event-stream")
    );
    // Verbatim relay: the agent receives exactly the upstream SSE bytes.
    let body = response.text().await.expect("sse body");
    assert_eq!(body, MESSAGES_SSE_BODY);

    // The provider-bound body is the captured request with ONLY the model
    // swapped: the runtime-asserted model never reaches the provider, and
    // every other captured byte is forwarded verbatim.
    let bodies = harness.provider.bodies.lock().expect("bodies").clone();
    assert_eq!(bodies.len(), 1);
    assert!(!bodies[0].contains("claude-sonnet-4-6"));
    let captured_tail = messages_body()
        .split_once(",\"messages\":")
        .expect("fixture carries messages")
        .1
        .to_owned();
    assert!(bodies[0].ends_with(&captured_tail));

    // E2-15 parity: the tokenizer event is len().div_ceil(4) over the EXACT
    // provider-bound serialized bytes the provider received, and the frozen
    // Claude profile id was recorded for the served request.
    let expected = u64::try_from(bodies[0].len().div_ceil(4)).expect("token fit");
    let events = harness.facade.events();
    assert!(events.iter().any(|event| matches!(
        event,
        FacadeEvent::TokenizerCounted { actual_input_tokens, .. }
            if *actual_input_tokens == expected
    )));
    assert!(events.iter().any(|event| matches!(
        event,
        FacadeEvent::WireProfileSelected { profile, .. }
            if *profile == "claude-2.1.331-messages-sse-v1"
    )));

    // AC7: authoritative usage comes from the Messages usage events —
    // total input folds the cache fields in, the cache-read portion is the
    // cached share, and the row is schema-identical to Codex-served rows.
    let rows = harness.store.0.lock().expect("rows").clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].request_id, "req-1");
    assert_eq!(rows[0].stage_id, "stage-1");
    assert_eq!(rows[0].invocation.input_tokens, 200);
    assert_eq!(rows[0].invocation.cached_input_tokens, Some(40));
    assert_eq!(rows[0].invocation.output_tokens, 40);
    assert_eq!(
        rows[0].invocation.accounting,
        contracts::Accounting::GatewayMetered
    );
    assert!(rows[0].invocation.cost_usd.expect("metered cost") > 0.0);

    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 1);
    assert_eq!(report.budget_stop, None);
    harness.facade.shutdown().await;
}

/// SALSA-3-31 AC4/AC5: the Messages route fails closed — bad bearer (401),
/// bad identity (403), perturbed fixture variants and a non-enumerated
/// endpoint query (400) — all strictly before any upstream or session
/// invocation.
#[tokio::test]
async fn messages_route_gates_fail_closed_before_any_upstream_call() {
    let harness = claude_harness(Vec::new()).await;
    let registration = harness
        .facade
        .register(identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = messages_url(&harness.facade);
    let identity = identity();

    // Missing bearer token, then a token that was never minted.
    let response = harness
        .client
        .post(&url)
        .body(messages_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 401);
    let response = conforming_messages(&harness.client, &url, &"0".repeat(64), &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 401);

    // Identity header mismatch and absence.
    let response = conforming_messages(&harness.client, &url, &registration.token, &identity)
        .header("x-mambo-stage-id", "someone-else")
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);
    let response = harness
        .client
        .post(&url)
        .bearer_auth(&registration.token)
        .body(messages_body())
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 403);

    // AC5 over the wire: deliberately perturbed variants of the committed
    // fixture — extra top-level key, wrong role, non-streaming — plus
    // malformed JSON are refused.
    for bad in [
        messages_body().replacen("{\"model\":", "{\"logit_bias\":{},\"model\":", 1),
        messages_body().replacen(
            "\"messages\":[{\"role\":\"user\"",
            "\"messages\":[{\"role\":\"tool\"",
            1,
        ),
        messages_body().replacen("\"stream\":true", "\"stream\":false", 1),
        "not json".to_owned(),
    ] {
        let response = conforming_messages(&harness.client, &url, &registration.token, &identity)
            .body(bad)
            .send()
            .await
            .expect("send");
        assert_eq!(response.status(), 400);
    }

    // The endpoint enumeration admits only the captured query shape.
    let bad_query = format!(
        "http://{}/v1/messages?beta=false",
        harness.facade.local_addr()
    );
    let response = conforming_messages(&harness.client, &bad_query, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 400);
    let no_query = format!("http://{}/v1/messages", harness.facade.local_addr());
    let response = conforming_messages(&harness.client, &no_query, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    // No scripted behaviors: a request passing all gates would 502, proving
    // the bare-path form is admitted by the enumeration.
    assert_eq!(response.status(), 502);

    // The provider was never contacted and no attribution row exists.
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 0);
    assert!(harness.store.0.lock().expect("rows").is_empty());
    harness.facade.shutdown().await;
}

/// A gateway WITHOUT the Anthropic upstream fails the Messages route closed
/// (502) — the Codex-only wiring is unchanged and cannot accidentally serve
/// the Claude profile.
#[tokio::test]
async fn messages_route_without_anthropic_upstream_is_502() {
    // An Anthropic-pinned stage (claude_routing) on the Codex-only wiring:
    // the route pin admits the Messages surface, but no upstream exists.
    let provider = mock_provider(Vec::new()).await;
    let store = Arc::new(MemoryStore::default());
    let gateway = Gateway::new(
        claude_routing(),
        OpenAiCompatibleClient::new(provider.base_url.clone(), "internal-key", TIMEOUT)
            .expect("provider client"),
        store.clone(),
        Arc::new(NoopSpanSink),
        Arc::new(InMemoryDailySpendLedger::default()),
    );
    let facade = FacadeHandle::bind(gateway, "127.0.0.1:0".parse().expect("loopback addr"))
        .await
        .expect("facade binds loopback");
    let harness = Harness {
        facade,
        store,
        provider,
        client: reqwest::Client::new(),
    };
    let registration = harness
        .facade
        .register(identity(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = messages_url(&harness.facade);
    let identity = identity();

    let response = conforming_messages(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 502);
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 0);
    assert!(harness.store.0.lock().expect("rows").is_empty());
    harness.facade.shutdown().await;
}

/// SALSA-3-31 item 6: budget admission parity — when the deterministic
/// estimate over the provider-bound bytes exceeds the remaining stage
/// budget, the Messages route refuses with 429 BEFORE any upstream call,
/// and the stop surfaces in the revocation report.
#[tokio::test]
async fn messages_route_budget_stop_is_429_before_any_upstream_call() {
    let harness = claude_harness(Vec::new()).await;
    let route = claude_routing().route("code").expect("code route").clone();
    let stage_budget = StageBudget {
        cost_usd: route.expected_case_usd,
        wall_time_seconds: 60,
        max_agent_turns: 8,
    };
    let registration = harness
        .facade
        .register(identity(), stage_budget, 15.0, 1)
        .await
        .expect("registration admits");
    let url = messages_url(&harness.facade);
    let identity = identity();

    // Pad the captured user text until the deterministic estimate over the
    // provider-bound bytes costs more than the whole stage budget.
    let oversized_tokens =
        (route.expected_case_usd / route.price.input_usd_per_token).ceil() as usize + 1024;
    let padding = "x".repeat(oversized_tokens * 4);
    let body = messages_body().replacen(
        "\"text\":\"Reply with exactly the words CAPTURE OK and nothing else.\"",
        &format!("\"text\":\"{padding}\""),
        1,
    );

    let response = conforming_messages(&harness.client, &url, &registration.token, &identity)
        .body(body)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 429);
    assert!(
        response
            .text()
            .await
            .expect("refusal body")
            .contains("FirstCallInputCostExceedsRemaining")
    );
    // No upstream call, no attribution row: the refusal happened first.
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 0);
    assert!(harness.store.0.lock().expect("rows").is_empty());

    let report = harness
        .facade
        .revoke(&registration.registration_id)
        .await
        .expect("revocation report");
    assert_eq!(report.requests_served, 0);
    assert_eq!(
        report.budget_stop,
        Some(model_gateway::BudgetStop::FirstCallInputCostExceedsRemaining)
    );
    harness.facade.shutdown().await;
}

/// MAMBO-3-53 AC2: a registered stage token can only address the relay
/// surface its pinned route's provider serves. Cross-surface addressing is
/// rejected with a structured 403 naming the pinned route, the requested
/// target, and the stage id — before any provider or session invocation.
#[tokio::test]
async fn cross_surface_requests_are_rejected_with_a_structured_route_pin_error() {
    let harness = claude_harness(Vec::new()).await;

    // An Anthropic-pinned stage must not reach either OpenAI-compatible
    // surface.
    let claude_identity = identity();
    let claude_registration = harness
        .facade
        .register(claude_identity.clone(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    for (request, target) in [
        (
            conforming_responses(
                &harness.client,
                &responses_url(&harness.facade),
                &claude_registration.token,
                &claude_identity,
            ),
            "/v1/responses",
        ),
        (
            conforming(
                &harness.client,
                &completions_url(&harness.facade),
                &claude_registration.token,
                &claude_identity,
            ),
            "/v1/chat/completions",
        ),
    ] {
        let response = request.send().await.expect("send");
        assert_eq!(response.status(), 403);
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        let body = response.text().await.expect("rejection body");
        assert!(body.contains("\"error\":\"route_pin_violation\""));
        assert!(body.contains(&format!(
            "\"pinned_route\":\"{}\"",
            claude_identity.stage_name
        )));
        assert!(body.contains("\"pinned_provider\":\"anthropic-messages\""));
        assert!(body.contains(&format!("\"requested_target\":\"{target}\"")));
        assert!(body.contains(&format!("\"stage_id\":\"{}\"", claude_identity.stage_id)));
    }

    // An OpenAI-pinned stage must not reach the Messages surface.
    let mut review_identity = codex_identity();
    review_identity.stage_id = "stage-2".to_owned();
    let review_registration = harness
        .facade
        .register(review_identity.clone(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let response = conforming_messages(
        &harness.client,
        &messages_url(&harness.facade),
        &review_registration.token,
        &review_identity,
    )
    .send()
    .await
    .expect("send");
    assert_eq!(response.status(), 403);
    let body = response.text().await.expect("rejection body");
    assert!(body.contains("\"error\":\"route_pin_violation\""));
    assert!(body.contains(&format!(
        "\"pinned_route\":\"{}\"",
        review_identity.stage_name
    )));
    assert!(body.contains("\"pinned_provider\":\"openai-compatible\""));
    assert!(body.contains("\"requested_target\":\"/v1/messages\""));
    assert!(body.contains(&format!("\"stage_id\":\"{}\"", review_identity.stage_id)));

    // The provider was never contacted and no attribution row exists: both
    // rejections happened before any session or provider work, and no
    // mismatch event fired (the request never reached the splice).
    assert_eq!(harness.provider.hits.load(Ordering::SeqCst), 0);
    assert!(harness.store.0.lock().expect("rows").is_empty());
    assert!(
        !harness
            .facade
            .events()
            .iter()
            .any(|event| matches!(event, FacadeEvent::ModelPinMismatch { .. }))
    );
    harness.facade.shutdown().await;
}

/// MAMBO-3-53 AC3 + AC4 (Messages surface): a conforming body asserting a
/// model other than the pin is still served with the pinned model enforced
/// on the provider-bound bytes, the mismatch is recorded as a structured
/// event, and the attribution row carries the enforced model — never the
/// client string. A body asserting the pinned model emits no event.
#[tokio::test]
async fn messages_model_mismatch_is_evidenced_and_attribution_uses_the_pinned_model() {
    let harness = claude_harness(vec![
        Behavior::RespondMessagesSse,
        Behavior::RespondMessagesSse,
    ])
    .await;
    let identity = identity();
    let registration = harness
        .facade
        .register(identity.clone(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = messages_url(&harness.facade);
    let pinned_model = claude_routing()
        .route(&identity.stage_name)
        .expect("pinned route")
        .model
        .clone();
    // The committed capture fixture asserts its own capture-time model,
    // which differs from the pinned route model.
    let fixture = messages_body();
    let client_model = fixture
        .split_once("\"model\":\"")
        .expect("fixture asserts a model")
        .1
        .split_once('"')
        .expect("fixture model is terminated")
        .0
        .to_owned();
    assert_ne!(client_model, pinned_model);

    let response = conforming_messages(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);

    // AC3: the provider-bound bytes carry the pinned model, never the
    // client-asserted one, and the mismatch event is emitted.
    let bodies = harness.provider.bodies.lock().expect("bodies").clone();
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains(&pinned_model));
    assert!(!bodies[0].contains(&client_model));
    let mismatches: Vec<FacadeEvent> = harness
        .facade
        .events()
        .into_iter()
        .filter(|event| matches!(event, FacadeEvent::ModelPinMismatch { .. }))
        .collect();
    assert_eq!(
        mismatches,
        vec![FacadeEvent::ModelPinMismatch {
            registration_id: registration.registration_id.clone(),
            route_class: identity.stage_name.clone(),
            requested_model: client_model.clone(),
            pinned_model: pinned_model.clone(),
        }]
    );

    // AC4: spend attribution uses the enforced model, not the client string.
    let rows = harness.store.0.lock().expect("rows").clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].invocation.model, pinned_model);
    assert_eq!(rows[0].invocation.provider, "anthropic-messages");

    // A body asserting the pinned model is served without a mismatch event.
    let aligned = fixture.replace(
        &format!("\"model\":\"{client_model}\""),
        &format!("\"model\":\"{pinned_model}\""),
    );
    let response = conforming_messages(&harness.client, &url, &registration.token, &identity)
        .body(aligned)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    let mismatch_count = harness
        .facade
        .events()
        .iter()
        .filter(|event| matches!(event, FacadeEvent::ModelPinMismatch { .. }))
        .count();
    assert_eq!(mismatch_count, 1);
    harness.facade.shutdown().await;
}

/// MAMBO-3-56 AC2: a harness launched with the registration's pinned model
/// — the exact identity the runner now injects at launch — produces zero
/// `ModelPinMismatch` events through the facade path. The registration
/// surfaces the same identifier enforcement resolves from the routing
/// table (config-loaded; never a literal in source), so the MAMBO-3-53
/// evidence stays a backstop that approximately never fires.
#[tokio::test]
async fn launch_supplied_with_the_registration_pinned_model_emits_no_mismatch() {
    let harness = claude_harness(vec![Behavior::RespondMessagesSse]).await;
    let identity = identity();
    let registration = harness
        .facade
        .register(identity.clone(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    // The lease value IS the enforced route model: one source of truth.
    let enforced = claude_routing()
        .route(&identity.stage_name)
        .expect("pinned route")
        .model
        .clone();
    assert_eq!(registration.pinned_model, enforced);

    // A correctly launched harness asserts the model its launch supplied.
    let fixture = messages_body();
    let client_model = fixture
        .split_once("\"model\":\"")
        .expect("fixture asserts a model")
        .1
        .split_once('"')
        .expect("fixture model is terminated")
        .0
        .to_owned();
    let aligned = fixture.replace(
        &format!("\"model\":\"{client_model}\""),
        &format!("\"model\":\"{}\"", registration.pinned_model),
    );
    let response = conforming_messages(
        &harness.client,
        &messages_url(&harness.facade),
        &registration.token,
        &identity,
    )
    .body(aligned)
    .send()
    .await
    .expect("send");
    assert_eq!(response.status(), 200);
    assert!(
        !harness
            .facade
            .events()
            .iter()
            .any(|event| matches!(event, FacadeEvent::ModelPinMismatch { .. })),
        "a launch supplied with the pinned model must produce no mismatch evidence"
    );
    harness.facade.shutdown().await;
}

/// MAMBO-3-53 AC3 + AC4 (responses surface): same contract as the Messages
/// leg — pinned model enforced on the provider-bound bytes, structured
/// mismatch evidence, attribution carries the enforced model.
#[tokio::test]
async fn responses_model_mismatch_is_evidenced_and_attribution_uses_the_pinned_model() {
    let harness = harness(vec![
        Behavior::RespondResponsesSse,
        Behavior::RespondResponsesSse,
    ])
    .await;
    let identity = codex_identity();
    let registration = harness
        .facade
        .register(identity.clone(), budget(8), 15.0, 1)
        .await
        .expect("registration admits");
    let url = responses_url(&harness.facade);
    let pinned_model = routing()
        .route(&identity.stage_name)
        .expect("pinned route")
        .model
        .clone();
    assert_ne!(pinned_model, "agent-asserted-model");

    let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);

    // AC3: pinned model on the wire, client assertion never forwarded, and
    // the structured mismatch event emitted.
    let bodies = harness.provider.bodies.lock().expect("bodies").clone();
    assert_eq!(bodies.len(), 1);
    assert!(bodies[0].contains(&pinned_model));
    assert!(!bodies[0].contains("agent-asserted-model"));
    assert!(harness.facade.events().iter().any(|event| matches!(
        event,
        FacadeEvent::ModelPinMismatch {
            route_class,
            requested_model,
            pinned_model: event_pinned,
            ..
        } if route_class == &identity.stage_name
            && requested_model == "agent-asserted-model"
            && event_pinned == &pinned_model
    )));

    // AC4: spend attribution uses the enforced model, not the client string.
    let rows = harness.store.0.lock().expect("rows").clone();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].invocation.model, pinned_model);

    // A body asserting the pinned model is served without a mismatch event.
    let aligned = responses_body().replace("agent-asserted-model", &pinned_model);
    let response = conforming_responses(&harness.client, &url, &registration.token, &identity)
        .body(aligned)
        .send()
        .await
        .expect("send");
    assert_eq!(response.status(), 200);
    let mismatch_count = harness
        .facade
        .events()
        .iter()
        .filter(|event| matches!(event, FacadeEvent::ModelPinMismatch { .. }))
        .count();
    assert_eq!(mismatch_count, 1);
    harness.facade.shutdown().await;
}
