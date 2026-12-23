//! Loopback-only HTTP facade over the in-process gateway (SALSA-2-10-02).
//!
//! The facade makes `model_gateway::Gateway` reachable from inside a stage
//! sandbox (container → stage proxy → `host.docker.internal` → loopback
//! listener) speaking exactly the frozen Codex wire profiles
//! (`wire_profile`). The SERVING route is `POST /v1/responses` — the frozen
//! responses profile (SALSA-2-20), a validating, budgeting pass-through.
//! The chat route `POST /v1/chat/completions` is SUPERSEDED (E2-19: the
//! pinned runtime hard-rejects `wire_api = "chat"`) and remains in the tree
//! per the SALSA-2-20 ticket. The facade is structurally incapable of
//! bypassing attribution: the only model path is the admitted
//! `GatewaySession` owned by a registration — `Gateway::invoke` is never
//! used.
//!
//! Registration model (E-SALSA-2-10-03 adjunct, E-SALSA-2-10-05):
//! - `register` admits exactly ONE `GatewaySession` for the frozen
//!   `{request_id, stage_id, stage_name}` and mints one opaque bearer
//!   token whose lifetime is exactly the registration window. No rotation,
//!   no TTL: the replay boundary is registration.
//! - Every request bearing the token is serialized through that single
//!   session, preserving cumulative spend and turn accounting.
//! - `revoke` ends the window: subsequent requests fail closed (401).
//!
//! Fail-closed request gate, all before any session/provider invocation:
//! missing/unknown/revoked bearer token → 401; absent or mismatching
//! identity headers → 403; any deviation from the frozen wire profile →
//! 400; budget refusals → 429 (recorded for the runner's revocation
//! report); provider failures → 502.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use uuid::Uuid;

use crate::budget::{BudgetStop, StageBudget};
use crate::provider;
use crate::routing::{
    ANTHROPIC_MESSAGES_PROVIDER, OPENAI_COMPATIBLE_PROVIDER, OPENROUTER_PROVIDER,
};
use crate::wire_profile::{
    self, CLAUDE_ANTHROPIC_VERSION, CLAUDE_MESSAGES_PATH, CLAUDE_MESSAGES_PROFILE_ID,
    CLAUDE_MESSAGES_QUERY, REQUEST_ID_HEADER, RESPONSES_PROFILE_ID, STAGE_ID_HEADER,
    STAGE_NAME_HEADER,
};
use crate::{
    Gateway, GatewayError, GatewayRequest, GatewaySession, MessagesPassthrough,
    ResponsesPassthrough,
};

/// Pinned default facade port (loopback only; containers reach it as
/// `host.docker.internal:<port>` via Docker Desktop host-loopback
/// forwarding, per E-SALSA-2-10-03).
pub const DEFAULT_FACADE_PORT: u16 = 43117;

/// Frozen stage identity a registration binds its token to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacadeIdentity {
    pub request_id: String,
    pub stage_id: String,
    pub stage_name: String,
}

/// Successful registration: the minted bearer token (environment-only
/// transport; never log, never place in argv), the loopback base URL, and
/// the pinned route model (MAMBO-3-56): the exact identifier the gateway
/// enforces on every provider-bound request for this stage, surfaced so
/// the runner can launch the harness already knowing its model instead of
/// letting it assume a built-in default (gap #103).
#[derive(Debug, Clone)]
pub struct FacadeRegistration {
    pub registration_id: String,
    pub token: String,
    pub base_url: String,
    pub pinned_model: String,
}

/// Terminal accounting surfaced to the runner at revocation.
#[derive(Debug, Clone, PartialEq)]
pub struct RevocationReport {
    pub requests_served: u64,
    pub budget_stop: Option<BudgetStop>,
}

/// Non-sensitive observability events (ids, counts, and routing-config
/// identifiers only — no tokens, no authorization material, no prompt
/// content).
#[derive(Debug, Clone, PartialEq)]
pub enum FacadeEvent {
    /// `codex_wire_profile_selected`
    WireProfileSelected {
        registration_id: String,
        profile: &'static str,
    },
    /// `tokenizer_counted` — the deterministic `len().div_ceil(4)` estimate
    /// over the exact provider-bound serialized request bytes (E2-15).
    TokenizerCounted {
        registration_id: String,
        actual_input_tokens: u64,
    },
    /// `provider_transport_retry`
    TransportRetry {
        registration_id: String,
        attempt: u32,
    },
    SettlementFailed {
        registration_id: String,
    },
    /// `model_pin_mismatch` (MAMBO-3-53) — the agent-asserted `model`
    /// named a model other than the pinned route's. The pinned model was
    /// enforced on the provider-bound request and in attribution; this
    /// event is the structured evidence that the client believed
    /// otherwise. Both model values are routing-config identifiers
    /// (configuration, never prompt content).
    ModelPinMismatch {
        registration_id: String,
        route_class: String,
        requested_model: String,
        pinned_model: String,
    },
}

#[derive(Debug)]
pub enum FacadeError {
    /// The requested bind address is not loopback — refused before bind.
    NotLoopback(IpAddr),
    Io(String),
}

impl std::fmt::Display for FacadeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotLoopback(ip) => {
                write!(f, "facade must bind a loopback interface, got {ip}")
            }
            Self::Io(reason) => write!(f, "facade bind failed: {reason}"),
        }
    }
}

impl std::error::Error for FacadeError {}

struct Registration {
    token_digest: [u8; 32],
    identity: FacadeIdentity,
    session: GatewaySession,
    stage_budget: StageBudget,
    remaining_request_usd: f64,
    transport_retry_max_attempts: u32,
    requests_served: u64,
    budget_stop: Option<BudgetStop>,
}

struct FacadeState {
    gateway: Gateway,
    registrations: Mutex<HashMap<String, Registration>>,
    events: Mutex<Vec<FacadeEvent>>,
}

impl FacadeState {
    fn record(&self, event: FacadeEvent) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }
}

/// A running facade listener. Lifetime is runner-owned: started before
/// `sandbox` launch, shut down after `destroy`; registrations are revoked
/// on every terminal path by the runner.
pub struct FacadeHandle {
    local_addr: SocketAddr,
    state: Arc<FacadeState>,
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    served: tokio::task::JoinHandle<()>,
}

impl FacadeHandle {
    /// Bind the facade. Non-loopback addresses are refused before binding,
    /// and the actually-bound `local_addr` is re-verified as loopback — the
    /// constructive proof obligation of E-SALSA-2-10-03.
    pub async fn bind(gateway: Gateway, addr: SocketAddr) -> Result<Self, FacadeError> {
        if !addr.ip().is_loopback() {
            return Err(FacadeError::NotLoopback(addr.ip()));
        }
        let listener = tokio::net::TcpListener::bind(addr)
            .await
            .map_err(|error| FacadeError::Io(error.to_string()))?;
        let local_addr = listener
            .local_addr()
            .map_err(|error| FacadeError::Io(error.to_string()))?;
        if !local_addr.ip().is_loopback() {
            return Err(FacadeError::NotLoopback(local_addr.ip()));
        }
        let state = Arc::new(FacadeState {
            gateway,
            registrations: Mutex::new(HashMap::new()),
            events: Mutex::new(Vec::new()),
        });
        let router = Router::new()
            // Serving route: the frozen responses profile (SALSA-2-20); the
            // pinned runtime derives `{base_url}/responses` from its
            // configured base URL.
            .route("/v1/responses", post(responses))
            // Serving route: the frozen Claude Messages profile
            // (SALSA-3-31 Phase B); the pinned Claude runtime derives
            // `{ANTHROPIC_BASE_URL}/v1/messages?beta=true` from its base
            // URL.
            .route(CLAUDE_MESSAGES_PATH, post(messages))
            // SUPERSEDED chat route (E2-19), kept per the SALSA-2-20 ticket.
            .route("/v1/chat/completions", post(chat_completions))
            .with_state(Arc::clone(&state));
        let (shutdown, signal) = tokio::sync::oneshot::channel::<()>();
        let served = tokio::spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async {
                let _ = signal.await;
            });
            let _ = server.await;
        });
        Ok(Self {
            local_addr,
            state,
            shutdown: Some(shutdown),
            served,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Register a stage: admits exactly one `GatewaySession` (admission
    /// errors surface unchanged, including the SALSA-3-04 daily ceiling
    /// refusal) and mints the per-launch bearer token.
    pub async fn register(
        &self,
        identity: FacadeIdentity,
        stage_budget: StageBudget,
        remaining_request_usd: f64,
        transport_retry_max_attempts: u32,
    ) -> Result<FacadeRegistration, GatewayError> {
        // MAMBO-3-56: the pinned route model travels back to the runner so
        // the harness launches knowing its actual model. Resolved from the
        // same routing table enforcement uses — one source of truth.
        let pinned_model = self
            .state
            .gateway
            .routing
            .route(&identity.stage_name)?
            .model
            .clone();
        let session = self
            .state
            .gateway
            .start_session(
                identity.stage_name.clone(),
                stage_budget,
                remaining_request_usd,
                &identity.request_id,
                &identity.stage_id,
            )
            .await?;
        let token = mint_token();
        let registration_id = Uuid::new_v4().to_string();
        let registration = Registration {
            token_digest: Sha256::digest(token.as_bytes()).into(),
            identity,
            session,
            stage_budget,
            remaining_request_usd,
            transport_retry_max_attempts,
            requests_served: 0,
            budget_stop: None,
        };
        self.state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(registration_id.clone(), registration);
        self.state.record(FacadeEvent::WireProfileSelected {
            registration_id: registration_id.clone(),
            profile: RESPONSES_PROFILE_ID,
        });
        Ok(FacadeRegistration {
            registration_id,
            token,
            base_url: format!("http://{}/v1", self.local_addr),
            pinned_model,
        })
    }

    /// End the registration window. The token is dead from this point on;
    /// terminal accounting is returned for the runner's failure taxonomy.
    pub async fn revoke(&self, registration_id: &str) -> Option<RevocationReport> {
        let registration = self
            .state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(registration_id)?;
        let report = RevocationReport {
            requests_served: registration.requests_served,
            budget_stop: registration.budget_stop,
        };
        if registration.session.settle().await.is_err() {
            self.state.record(FacadeEvent::SettlementFailed {
                registration_id: registration_id.to_owned(),
            });
        }
        Some(report)
    }

    /// Snapshot of recorded non-sensitive events.
    pub fn events(&self) -> Vec<FacadeEvent> {
        self.state
            .events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Drain the recorded non-sensitive events (SALSA-2-21): the runner
    /// pulls them exactly once at facade revocation to surface them as
    /// agent-lifecycle execution events; the buffer is left empty.
    pub fn take_events(&self) -> Vec<FacadeEvent> {
        std::mem::take(
            &mut *self
                .state
                .events
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    /// Graceful shutdown of the listener.
    pub async fn shutdown(mut self) -> Vec<FacadeEvent> {
        let registrations = std::mem::take(
            &mut *self
                .state
                .registrations
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for (registration_id, registration) in registrations {
            if registration.session.settle().await.is_err() {
                self.state
                    .record(FacadeEvent::SettlementFailed { registration_id });
            }
        }
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        let _ = (&mut self.served).await;
        self.take_events()
    }
}

/// 32 random bytes, hex-encoded: an opaque session-binding secret (not a
/// platform credential; E-SALSA-2-10-05).
fn mint_token() -> String {
    let (first, second) = (Uuid::new_v4(), Uuid::new_v4());
    let mut token = String::with_capacity(64);
    for byte in first.as_bytes().iter().chain(second.as_bytes()) {
        use std::fmt::Write;
        let _ = write!(token, "{byte:02x}");
    }
    token
}

fn plain(status: StatusCode, reason: &str) -> Response {
    (status, reason.to_owned()).into_response()
}

/// MAMBO-3-53 route-pin gate: a registered stage token may only invoke
/// the relay surface whose provider serves its pinned route. Cross-surface
/// addressing (e.g. an Anthropic-pinned stage POSTing `/v1/responses`)
/// would splice the pinned model into a request bound for a DIFFERENT
/// upstream — rejected fail-closed with a structured 403 naming the pinned
/// route, the requested target, and the stage id, before any budget or
/// provider work. Returns `Some(rejection)` on violation.
fn route_pin_violation(
    state: &FacadeState,
    identity: &FacadeIdentity,
    requested_target: &str,
    surface_provider: &str,
) -> Option<Response> {
    let pinned_provider = match state.gateway.routing.route(&identity.stage_name) {
        Ok(route) => route.provider.clone(),
        Err(error) => return Some(plain(StatusCode::BAD_GATEWAY, &error.to_string())),
    };
    if pinned_provider == surface_provider
        || (pinned_provider == OPENROUTER_PROVIDER
            && matches!(
                surface_provider,
                OPENAI_COMPATIBLE_PROVIDER | ANTHROPIC_MESSAGES_PROVIDER
            ))
    {
        return None;
    }
    eprintln!(
        "model-gateway facade: route_pin_violation stage_id={} pinned_route={} pinned_provider={} requested_target={}",
        identity.stage_id, identity.stage_name, pinned_provider, requested_target
    );
    let body = format!(
        "{{\"error\":\"route_pin_violation\",\"pinned_route\":{},\"pinned_provider\":{},\"requested_target\":{},\"stage_id\":{}}}",
        provider::encode_json_string(&identity.stage_name),
        provider::encode_json_string(&pinned_provider),
        provider::encode_json_string(requested_target),
        provider::encode_json_string(&identity.stage_id),
    );
    Some(
        (
            StatusCode::FORBIDDEN,
            [
                (header::CONTENT_TYPE, "application/json"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            body,
        )
            .into_response(),
    )
}

/// MAMBO-3-53 mismatch evidence: when the agent-asserted `model` names a
/// model other than the pinned route's, record a structured
/// `model_pin_mismatch` event and an operator log line. The pinned model
/// has already been enforced on the provider-bound request (the splice is
/// unconditional); this records that the client believed otherwise, so an
/// operator can distinguish a client-side misattribution from a real
/// gateway leak (the 2026-12-08 incident).
fn record_model_pin_mismatch(
    state: &FacadeState,
    registration_id: &str,
    identity: &FacadeIdentity,
    client_model: Option<&str>,
    pinned_model: &str,
) {
    let Some(requested_model) = client_model else {
        return;
    };
    if requested_model == pinned_model {
        return;
    }
    eprintln!(
        "model-gateway facade: model_pin_mismatch stage_id={} route_class={} requested_model={} pinned_model={} (pinned model enforced on the provider-bound request)",
        identity.stage_id, identity.stage_name, requested_model, pinned_model
    );
    state.record(FacadeEvent::ModelPinMismatch {
        registration_id: registration_id.to_owned(),
        route_class: identity.stage_name.clone(),
        requested_model: requested_model.to_owned(),
        pinned_model: pinned_model.to_owned(),
    });
}

/// `POST /v1/responses` — the frozen responses profile (SALSA-2-20): a
/// validating, budgeting pass-through. Gate order is identical to the chat
/// route: bearer token (401) → identity headers (403) → frozen wire parse
/// (400) → budget admission (429) → upstream invocation (errors map to
/// 502). The validated agent body is forwarded with ONLY the routed model
/// spliced in, and the upstream SSE bytes are relayed back verbatim; actual
/// usage comes from the `response.completed` event. The pinned runtime's
/// extra metadata headers (`x-codex-*`, `session-id`, …) are ignored, not
/// rejected.
async fn responses(
    State(state): State<Arc<FacadeState>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    // 1. Bearer token gate (401): unknown and revoked tokens are the same
    // fail-closed outcome. Digest comparison is constant-time per entry.
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty())
    else {
        return plain(StatusCode::UNAUTHORIZED, "missing bearer token");
    };
    let presented: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let matched = {
        let registrations = state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut matched: Option<String> = None;
        for (registration_id, registration) in registrations.iter() {
            if bool::from(registration.token_digest.ct_eq(&presented)) {
                matched = Some(registration_id.clone());
            }
        }
        matched
    };
    let Some(registration_id) = matched else {
        return plain(StatusCode::UNAUTHORIZED, "token is not registered");
    };

    // 2. Identity gate (403): all three headers must be present and exactly
    // equal to the frozen registration identity.
    let (identity, session, retry_attempts) = {
        let registrations = state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(registration) = registrations.get(&registration_id) else {
            return plain(StatusCode::UNAUTHORIZED, "token is not registered");
        };
        (
            registration.identity.clone(),
            registration.session.clone(),
            registration.transport_retry_max_attempts,
        )
    };
    for (name, expected) in [
        (REQUEST_ID_HEADER, &identity.request_id),
        (STAGE_ID_HEADER, &identity.stage_id),
        (STAGE_NAME_HEADER, &identity.stage_name),
    ] {
        // Exactly one value, exactly equal: duplicated identity headers are
        // an ambiguous shape and fail closed like a mismatch.
        let mut values = headers.get_all(name).iter();
        match (
            values.next().and_then(|value| value.to_str().ok()),
            values.next(),
        ) {
            (Some(value), None) if value == expected => {}
            _ => {
                return plain(
                    StatusCode::FORBIDDEN,
                    "stage identity is absent, duplicated, or does not match the registration",
                );
            }
        }
    }

    // 3. Route-pin gate (403, MAMBO-3-53): this surface relays over the
    // OpenAI-compatible upstream; a stage pinned to any other provider may
    // not address it.
    if let Some(rejection) = route_pin_violation(
        &state,
        &identity,
        "/v1/responses",
        OPENAI_COMPATIBLE_PROVIDER,
    ) {
        return rejection;
    }

    // 4. Frozen wire profile gate (400): fail-closed responses parse. The
    // reason never contains message content.
    let parsed = match wire_profile::parse_responses_request(&body) {
        Ok(parsed) => parsed,
        Err(reason) => return plain(StatusCode::BAD_REQUEST, &reason),
    };

    // 5. Model splice (the agent never chooses the model) and token
    // accounting over the EXACT provider-bound serialized request bytes
    // with the deterministic in-process estimation rule (E2-15). A
    // client-asserted model other than the pin is overwritten AND recorded
    // as structured mismatch evidence (MAMBO-3-53).
    let route = match state.gateway.routing.route(&identity.stage_name) {
        Ok(route) => route,
        Err(error) => return plain(StatusCode::BAD_GATEWAY, &error.to_string()),
    };
    record_model_pin_mismatch(
        &state,
        &registration_id,
        &identity,
        Some(&parsed.client_model),
        &route.model,
    );
    let provider_bound_body = parsed.provider_bound_body(&body, &route.model);
    let actual_input_tokens =
        u64::try_from(provider_bound_body.len().div_ceil(4)).unwrap_or(u64::MAX);
    state.record(FacadeEvent::TokenizerCounted {
        registration_id: registration_id.clone(),
        actual_input_tokens,
    });

    // 6. The one admitted session: one budget decision per facade request;
    // transport-class retries reuse it, strictly before the first relayed
    // byte (the upstream stream is fully buffered before relay).
    let passthrough = ResponsesPassthrough {
        request_id: identity.request_id.clone(),
        stage_id: identity.stage_id.clone(),
        route_class: identity.stage_name.clone(),
        provider_bound_body,
        actual_input_tokens,
        max_output_tokens: wire_profile::DEFAULT_MAX_OUTPUT_TOKENS,
    };
    let retry_state = Arc::clone(&state);
    let retry_registration_id = registration_id.clone();
    let outcome = session
        .relay_responses_with_transport_retry(passthrough, retry_attempts, move |attempt| {
            retry_state.record(FacadeEvent::TransportRetry {
                registration_id: retry_registration_id.clone(),
                attempt,
            });
        })
        .await;

    match outcome {
        Ok(relay) => {
            {
                let mut registrations = state
                    .registrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(registration) = registrations.get_mut(&registration_id) {
                    registration.requests_served += 1;
                }
            }
            relay_sse(relay.sse_body)
        }
        Err(GatewayError::Budget(stop)) => {
            {
                let mut registrations = state
                    .registrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(registration) = registrations.get_mut(&registration_id) {
                    registration.budget_stop = Some(stop.clone());
                }
            }
            plain(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("budget enforcement stopped invocation: {stop:?}"),
            )
        }
        Err(GatewayError::InvalidRequest(reason)) => plain(StatusCode::BAD_REQUEST, &reason),
        Err(error) => plain(StatusCode::BAD_GATEWAY, &error.to_string()),
    }
}

/// `POST /v1/messages` — the frozen Claude Messages profile (SALSA-3-31
/// Phase B): a validating, budgeting pass-through mirroring [`responses`].
/// Gate order: bearer token (401) → identity headers (403) → frozen wire
/// parse, including the endpoint-enumeration query (400) → budget
/// admission (429) → upstream invocation (errors map to 502, including an
/// unconfigured Anthropic upstream). The validated agent body is forwarded
/// with ONLY the routed model spliced in, and the upstream SSE bytes are
/// relayed back verbatim; actual usage comes from the
/// `message_start`/`message_delta` usage events. The pinned runtime's
/// extra metadata headers (`x-app`, `x-stainless-*`, `anthropic-beta`, …)
/// are ignored or forwarded, never rejected.
async fn messages(
    State(state): State<Arc<FacadeState>>,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Response {
    // 1. Bearer token gate (401): unknown and revoked tokens are the same
    // fail-closed outcome. Digest comparison is constant-time per entry.
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty())
    else {
        return plain(StatusCode::UNAUTHORIZED, "missing bearer token");
    };
    let presented: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let matched = {
        let registrations = state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut matched: Option<String> = None;
        for (registration_id, registration) in registrations.iter() {
            if bool::from(registration.token_digest.ct_eq(&presented)) {
                matched = Some(registration_id.clone());
            }
        }
        matched
    };
    let Some(registration_id) = matched else {
        return plain(StatusCode::UNAUTHORIZED, "token is not registered");
    };

    // 2. Identity gate (403): all three headers must be present and exactly
    // equal to the frozen registration identity.
    let (identity, session, retry_attempts) = {
        let registrations = state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(registration) = registrations.get(&registration_id) else {
            return plain(StatusCode::UNAUTHORIZED, "token is not registered");
        };
        (
            registration.identity.clone(),
            registration.session.clone(),
            registration.transport_retry_max_attempts,
        )
    };
    for (name, expected) in [
        (REQUEST_ID_HEADER, &identity.request_id),
        (STAGE_ID_HEADER, &identity.stage_id),
        (STAGE_NAME_HEADER, &identity.stage_name),
    ] {
        // Exactly one value, exactly equal: duplicated identity headers are
        // an ambiguous shape and fail closed like a mismatch.
        let mut values = headers.get_all(name).iter();
        match (
            values.next().and_then(|value| value.to_str().ok()),
            values.next(),
        ) {
            (Some(value), None) if value == expected => {}
            _ => {
                return plain(
                    StatusCode::FORBIDDEN,
                    "stage identity is absent, duplicated, or does not match the registration",
                );
            }
        }
    }

    // 3. Route-pin gate (403, MAMBO-3-53): this surface relays over the
    // Anthropic Messages upstream; a stage pinned to any other provider
    // may not address it.
    if let Some(rejection) = route_pin_violation(
        &state,
        &identity,
        "/v1/messages",
        ANTHROPIC_MESSAGES_PROVIDER,
    ) {
        return rejection;
    }

    // 4. Frozen wire profile gate (400): the endpoint enumeration admits
    // only the captured query shape (`?beta=true`, or none), then the
    // fail-closed Messages parse. Reasons never contain message content.
    match uri.query() {
        None => {}
        Some(query) if query == CLAUDE_MESSAGES_QUERY => {}
        Some(_) => {
            return plain(
                StatusCode::BAD_REQUEST,
                "unsupported endpoint query: the frozen profile enumerates only beta=true",
            );
        }
    }
    let parsed = match wire_profile::parse_messages_request(&body) {
        Ok(parsed) => parsed,
        Err(reason) => return plain(StatusCode::BAD_REQUEST, &reason),
    };
    state.record(FacadeEvent::WireProfileSelected {
        registration_id: registration_id.clone(),
        profile: CLAUDE_MESSAGES_PROFILE_ID,
    });

    // The `anthropic-version`/`anthropic-beta` protocol selectors are
    // forwarded verbatim upstream (they are not credentials or identity);
    // the captured pin's version is the fallback.
    let anthropic_version = headers
        .get("anthropic-version")
        .and_then(|value| value.to_str().ok())
        .unwrap_or(CLAUDE_ANTHROPIC_VERSION)
        .to_owned();
    let anthropic_beta = headers
        .get("anthropic-beta")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    // 5. Upstream capability gate (502): a gateway without the Anthropic
    // Messages provider cannot serve an Anthropic-pinned route — fail before
    // the budget decision rather than retry a permanent condition. (Unconfigured
    // OpenRouter routes are already refused at `start_session` / `register`.)
    let route = match state.gateway.routing.route(&identity.stage_name) {
        Ok(route) => route,
        Err(error) => return plain(StatusCode::BAD_GATEWAY, &error.to_string()),
    };
    if route.provider == ANTHROPIC_MESSAGES_PROVIDER && state.gateway.anthropic.is_none() {
        return plain(
            StatusCode::BAD_GATEWAY,
            "anthropic messages provider is not configured",
        );
    }

    // 6. Model splice (the agent never chooses the model) and token
    // accounting over the EXACT provider-bound serialized request bytes
    // with the deterministic in-process estimation rule (E2-15). A
    // client-asserted model other than the pin is overwritten AND recorded
    // as structured mismatch evidence (MAMBO-3-53).
    record_model_pin_mismatch(
        &state,
        &registration_id,
        &identity,
        Some(&parsed.client_model),
        &route.model,
    );
    let provider_bound_body = parsed.provider_bound_body(&body, &route.model);
    let actual_input_tokens =
        u64::try_from(provider_bound_body.len().div_ceil(4)).unwrap_or(u64::MAX);
    state.record(FacadeEvent::TokenizerCounted {
        registration_id: registration_id.clone(),
        actual_input_tokens,
    });

    // 7. The one admitted session: one budget decision per facade request;
    // transport-class retries reuse it, strictly before the first relayed
    // byte (the upstream stream is fully buffered before relay).
    let passthrough = MessagesPassthrough {
        request_id: identity.request_id.clone(),
        stage_id: identity.stage_id.clone(),
        route_class: identity.stage_name.clone(),
        provider_bound_body,
        actual_input_tokens,
        max_output_tokens: parsed.max_output_tokens,
        anthropic_version,
        anthropic_beta,
    };
    let retry_state = Arc::clone(&state);
    let retry_registration_id = registration_id.clone();
    let outcome = session
        .relay_messages_with_transport_retry(passthrough, retry_attempts, move |attempt| {
            retry_state.record(FacadeEvent::TransportRetry {
                registration_id: retry_registration_id.clone(),
                attempt,
            });
        })
        .await;

    match outcome {
        Ok(relay) => {
            {
                let mut registrations = state
                    .registrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(registration) = registrations.get_mut(&registration_id) {
                    registration.requests_served += 1;
                }
            }
            relay_sse(relay.sse_body)
        }
        Err(GatewayError::Budget(stop)) => {
            {
                let mut registrations = state
                    .registrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(registration) = registrations.get_mut(&registration_id) {
                    registration.budget_stop = Some(stop.clone());
                }
            }
            plain(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("budget enforcement stopped invocation: {stop:?}"),
            )
        }
        Err(GatewayError::InvalidRequest(reason)) => plain(StatusCode::BAD_REQUEST, &reason),
        Err(error) => plain(StatusCode::BAD_GATEWAY, &error.to_string()),
    }
}

/// Verbatim relay of the upstream responses-API SSE bytes.
fn relay_sse(sse_body: String) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        sse_body,
    )
        .into_response()
}

/// SUPERSEDED (E2-19): `POST /v1/chat/completions` — the frozen chat
/// profile route, unservable by the pinned runtime (it hard-rejects
/// `wire_api = "chat"` at config load). Kept in the tree per the SALSA-2-20
/// ticket; the serving route is [`responses`].
async fn chat_completions(
    State(state): State<Arc<FacadeState>>,
    headers: HeaderMap,
    body: String,
) -> Response {
    // 1. Bearer token gate (401): unknown and revoked tokens are the same
    // fail-closed outcome. Digest comparison is constant-time per entry.
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| !token.is_empty())
    else {
        return plain(StatusCode::UNAUTHORIZED, "missing bearer token");
    };
    let presented: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    let matched = {
        let registrations = state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut matched: Option<String> = None;
        for (registration_id, registration) in registrations.iter() {
            if bool::from(registration.token_digest.ct_eq(&presented)) {
                matched = Some(registration_id.clone());
            }
        }
        matched
    };
    let Some(registration_id) = matched else {
        return plain(StatusCode::UNAUTHORIZED, "token is not registered");
    };

    // 2. Identity gate (403): all three headers must be present and exactly
    // equal to the frozen registration identity.
    let (identity, session, stage_budget, remaining_request_usd, retry_attempts) = {
        let registrations = state
            .registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(registration) = registrations.get(&registration_id) else {
            return plain(StatusCode::UNAUTHORIZED, "token is not registered");
        };
        (
            registration.identity.clone(),
            registration.session.clone(),
            registration.stage_budget,
            registration.remaining_request_usd,
            registration.transport_retry_max_attempts,
        )
    };
    for (name, expected) in [
        (REQUEST_ID_HEADER, &identity.request_id),
        (STAGE_ID_HEADER, &identity.stage_id),
        (STAGE_NAME_HEADER, &identity.stage_name),
    ] {
        // Exactly one value, exactly equal: duplicated identity headers are
        // an ambiguous shape and fail closed like a mismatch.
        let mut values = headers.get_all(name).iter();
        match (
            values.next().and_then(|value| value.to_str().ok()),
            values.next(),
        ) {
            (Some(value), None) if value == expected => {}
            _ => {
                return plain(
                    StatusCode::FORBIDDEN,
                    "stage identity is absent, duplicated, or does not match the registration",
                );
            }
        }
    }

    // 3. Route-pin gate (403, MAMBO-3-53): this surface relays over the
    // OpenAI-compatible upstream; a stage pinned to any other provider may
    // not address it.
    if let Some(rejection) = route_pin_violation(
        &state,
        &identity,
        "/v1/chat/completions",
        OPENAI_COMPATIBLE_PROVIDER,
    ) {
        return rejection;
    }

    // 4. Frozen wire profile gate (400).
    let parsed = match wire_profile::parse_chat_request(&body) {
        Ok(parsed) => parsed,
        Err(reason) => return plain(StatusCode::BAD_REQUEST, &reason),
    };

    // 5. Token accounting over the EXACT provider-bound serialized request
    // bytes with the deterministic in-process estimation rule (E2-15). A
    // client-asserted model other than the pin is overwritten AND recorded
    // as structured mismatch evidence (MAMBO-3-53).
    let route = match state.gateway.routing.route(&identity.stage_name) {
        Ok(route) => route,
        Err(error) => return plain(StatusCode::BAD_GATEWAY, &error.to_string()),
    };
    record_model_pin_mismatch(
        &state,
        &registration_id,
        &identity,
        parsed.client_model.as_deref(),
        &route.model,
    );
    let provider_bound = provider::build_request_body(
        &route.model,
        &parsed.prompt,
        parsed.max_output_tokens,
        &route.reasoning_effort,
    );
    let actual_input_tokens = u64::try_from(provider_bound.len().div_ceil(4)).unwrap_or(u64::MAX);
    state.record(FacadeEvent::TokenizerCounted {
        registration_id: registration_id.clone(),
        actual_input_tokens,
    });
    let model = route.model.clone();

    // 6. The one admitted session; transport-class retries reuse the single
    // approved budget decision (one turn).
    let request = GatewayRequest {
        request_id: identity.request_id.clone(),
        stage_id: identity.stage_id.clone(),
        route_class: identity.stage_name.clone(),
        stage_budget,
        remaining_request_usd,
        prompt: parsed.prompt,
        actual_input_tokens,
        max_output_tokens: parsed.max_output_tokens,
        input_artifacts: Vec::new(),
    };
    let retry_state = Arc::clone(&state);
    let retry_registration_id = registration_id.clone();
    let outcome = session
        .invoke_with_transport_retry(request, retry_attempts, move |attempt| {
            retry_state.record(FacadeEvent::TransportRetry {
                registration_id: retry_registration_id.clone(),
                attempt,
            });
        })
        .await;

    match outcome {
        Ok(response) => {
            {
                let mut registrations = state
                    .registrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(registration) = registrations.get_mut(&registration_id) {
                    registration.requests_served += 1;
                }
            }
            sse_response(&model, response.response())
        }
        Err(GatewayError::Budget(stop)) => {
            {
                let mut registrations = state
                    .registrations
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(registration) = registrations.get_mut(&registration_id) {
                    registration.budget_stop = Some(stop.clone());
                }
            }
            plain(
                StatusCode::TOO_MANY_REQUESTS,
                &format!("budget enforcement stopped invocation: {stop:?}"),
            )
        }
        Err(GatewayError::InvalidRequest(reason)) => plain(StatusCode::BAD_REQUEST, &reason),
        Err(error) => plain(StatusCode::BAD_GATEWAY, &error.to_string()),
    }
}

/// OpenAI-compatible SSE framing: a content chunk, a finish chunk, a
/// terminal usage-bearing event, then `data: [DONE]`.
fn sse_response(model: &str, response: &crate::ProviderResponse) -> Response {
    let model = provider::encode_json_string(model);
    let content = provider::encode_json_string(&response.content);
    let finish = provider::encode_json_string(response.finish_reason.as_deref().unwrap_or("stop"));
    let usage = &response.usage;
    let total = usage.input_tokens.saturating_add(usage.output_tokens);
    let cached = usage.cached_input_tokens.unwrap_or(0);
    let body = format!(
        "data: {{\"id\":\"chatcmpl-mambo\",\"object\":\"chat.completion.chunk\",\"model\":{model},\"choices\":[{{\"index\":0,\"delta\":{{\"role\":\"assistant\",\"content\":{content}}},\"finish_reason\":null}}]}}\n\n\
         data: {{\"id\":\"chatcmpl-mambo\",\"object\":\"chat.completion.chunk\",\"model\":{model},\"choices\":[{{\"index\":0,\"delta\":{{}},\"finish_reason\":{finish}}}]}}\n\n\
         data: {{\"id\":\"chatcmpl-mambo\",\"object\":\"chat.completion.chunk\",\"model\":{model},\"choices\":[],\"usage\":{{\"prompt_tokens\":{input},\"completion_tokens\":{output},\"total_tokens\":{total},\"prompt_tokens_details\":{{\"cached_tokens\":{cached}}}}}}}\n\n\
         data: [DONE]\n\n",
        input = usage.input_tokens,
        output = usage.output_tokens,
    );
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::mint_token;

    #[test]
    fn minted_tokens_are_64_hex_chars_and_unique() {
        let first = mint_token();
        let second = mint_token();
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(first, second);
    }
}
