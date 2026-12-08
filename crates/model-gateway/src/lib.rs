//! In-process model gateway: immutable routing, prefix-stable prompts, and
//! mandatory durable attribution. A network service surface is intentionally
//! deferred for Phase 1.

mod attribution;
mod budget;
mod facade;
mod json;
mod ledger;
mod prompt;
mod provider;
mod routing;
pub mod wire_profile;

use std::{
    fmt,
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Instant, SystemTime},
};

use contracts::{Accounting, ModelInvocation};

pub use attribution::{
    AttributionRow, AttributionStore, InputArtifactAttribution, PostgresAttributionStore,
    StoreFuture,
};
pub use budget::{BudgetDecision, BudgetSession, BudgetStop, StageBudget};
pub use facade::{
    DEFAULT_FACADE_PORT, FacadeError, FacadeEvent, FacadeHandle, FacadeIdentity,
    FacadeRegistration, RevocationReport,
};
pub use ledger::{
    DEFAULT_RESERVATION_LEASE_TTL, DailySpendLedger, InMemoryDailySpendLedger, LedgerFuture,
    PostgresDailySpendLedger, ReserveOutcome,
};
pub use prompt::{ContextSegment, DynamicSegment, PromptAssembly, SchemaSegment, StaticSegment};
pub use provider::{
    ANTHROPIC_API_KEY_ENV, ANTHROPIC_BASE_URL_ENV, AnthropicMessagesClient, OpenAiCompatibleClient,
    ProviderError, ProviderResponse, ProviderUsage,
};
pub use routing::{
    ANTHROPIC_MESSAGES_PROVIDER, OPENAI_COMPATIBLE_PROVIDER, PriceCard, Route, RoutingError,
    RoutingTable,
};

use attribution::SharedStore;

pub type SpanFuture<'a> = Pin<Box<dyn Future<Output = Result<(), GatewayError>> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewaySpanEvent {
    BudgetClampTruncation,
    /// SALSA-3-04: admission refused because the factory-wide daily spend
    /// ceiling for the named UTC day is exhausted.
    DailyCeilingRefusal {
        utc_day: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct InvocationSpan {
    pub request_id: String,
    pub stage_id: String,
    pub operation_name: &'static str,
    pub provider: String,
    pub model: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: Option<u64>,
    pub cache_hit_rate: f64,
    pub routing_table_version: String,
    pub event: Option<GatewaySpanEvent>,
}

pub trait SpanSink: Send + Sync {
    fn record<'a>(&'a self, span: &'a InvocationSpan) -> SpanFuture<'a>;
}

#[derive(Debug, Default)]
pub struct NoopSpanSink;

impl SpanSink for NoopSpanSink {
    fn record<'a>(&'a self, _span: &'a InvocationSpan) -> SpanFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextArtifactUsage {
    pub artifact_id: String,
    pub input_tokens: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GatewayRequest {
    pub request_id: String,
    pub stage_id: String,
    pub route_class: String,
    pub stage_budget: StageBudget,
    pub remaining_request_usd: f64,
    pub prompt: PromptAssembly,
    pub actual_input_tokens: u64,
    pub max_output_tokens: u64,
    pub input_artifacts: Vec<ContextArtifactUsage>,
}

/// A frozen responses-profile pass-through invocation (SALSA-2-20): the
/// provider-bound body is the agent's validated request with ONLY the
/// top-level `model` value replaced by the routed model, and
/// `actual_input_tokens` is the deterministic `len().div_ceil(4)` estimate
/// over exactly those bytes (E2-15).
#[derive(Debug, Clone)]
pub(crate) struct ResponsesPassthrough {
    pub request_id: String,
    pub stage_id: String,
    pub route_class: String,
    pub provider_bound_body: String,
    pub actual_input_tokens: u64,
    pub max_output_tokens: u64,
}

/// A frozen Claude Messages pass-through invocation (SALSA-3-31 Phase B),
/// mirroring [`ResponsesPassthrough`]: the provider-bound body is the
/// agent's validated request with ONLY the top-level `model` value replaced
/// by the routed model; `actual_input_tokens` is the deterministic
/// `len().div_ceil(4)` estimate over exactly those bytes;
/// `max_output_tokens` is the captured `max_tokens` value. The agent's
/// `anthropic-version`/`anthropic-beta` header values are forwarded
/// verbatim to the upstream (they are protocol selectors the captured
/// runtime requires, not credentials or identity).
#[derive(Debug, Clone)]
pub(crate) struct MessagesPassthrough {
    pub request_id: String,
    pub stage_id: String,
    pub route_class: String,
    pub provider_bound_body: String,
    pub actual_input_tokens: u64,
    pub max_output_tokens: u64,
    pub anthropic_version: String,
    pub anthropic_beta: Option<String>,
}

/// A response can only be constructed by `Gateway::invoke` after attribution
/// and span recording both succeed.
#[derive(Debug, Clone, PartialEq)]
pub struct AttributedResponse {
    response: ProviderResponse,
    attribution: AttributionRow,
}

impl AttributedResponse {
    pub fn response(&self) -> &ProviderResponse {
        &self.response
    }

    pub fn attribution(&self) -> &AttributionRow {
        &self.attribution
    }
}

#[derive(Debug)]
pub enum GatewayError {
    Routing(RoutingError),
    Provider(ProviderError),
    Attribution(String),
    Span(String),
    Budget(BudgetStop),
    /// Daily spend ledger persistence failed. Distinct from
    /// `Budget(BudgetStop::DailyCeilingReached)`: this is an infrastructure
    /// fault that still refuses admission (fail closed), not a capacity
    /// refusal.
    Ledger(String),
    InvalidRequest(String),
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Routing(error) => error.fmt(f),
            Self::Provider(error) => error.fmt(f),
            Self::Attribution(reason) => write!(f, "attribution write failed: {reason}"),
            Self::Span(reason) => write!(f, "span recording failed: {reason}"),
            Self::Budget(stop) => write!(f, "budget enforcement stopped invocation: {stop:?}"),
            Self::Ledger(reason) => write!(f, "daily spend ledger failed: {reason}"),
            Self::InvalidRequest(reason) => write!(f, "invalid gateway request: {reason}"),
        }
    }
}

impl std::error::Error for GatewayError {}

impl From<RoutingError> for GatewayError {
    fn from(value: RoutingError) -> Self {
        Self::Routing(value)
    }
}

impl From<ProviderError> for GatewayError {
    fn from(value: ProviderError) -> Self {
        Self::Provider(value)
    }
}

#[derive(Clone)]
pub struct Gateway {
    routing: RoutingTable,
    provider: OpenAiCompatibleClient,
    /// Optional Anthropic Messages upstream (SALSA-3-31 Phase B). Absent by
    /// default: the facade's `/v1/messages` route fails closed (502) until
    /// a runner wires this provider explicitly.
    anthropic: Option<AnthropicMessagesClient>,
    store: SharedStore,
    spans: Arc<dyn SpanSink>,
    ledger: Arc<dyn DailySpendLedger>,
}

impl Gateway {
    pub fn new(
        routing: RoutingTable,
        provider: OpenAiCompatibleClient,
        store: Arc<dyn AttributionStore>,
        spans: Arc<dyn SpanSink>,
        ledger: Arc<dyn DailySpendLedger>,
    ) -> Self {
        Self {
            routing,
            provider,
            anthropic: None,
            store: SharedStore(store),
            spans,
            ledger,
        }
    }

    /// Attach the Anthropic Messages upstream serving the frozen Claude
    /// profile (SALSA-3-31 Phase B). Separate from `new` so existing Codex
    /// wiring is byte-for-byte unchanged.
    #[must_use]
    pub fn with_anthropic_provider(mut self, anthropic: AnthropicMessagesClient) -> Self {
        self.anthropic = Some(anthropic);
        self
    }

    /// Admits one stage session: per-request budget admission first (no
    /// ledger capacity is consumed by a request-budget refusal), then the
    /// factory-wide daily ceiling reservation (SALSA-3-04). A ceiling
    /// refusal emits a correlated `daily_ceiling_refusal` span event and
    /// returns `Budget(DailyCeilingReached)` before any provider work; a
    /// ledger persistence failure refuses admission too (fail closed).
    pub async fn start_session(
        &self,
        route_class: impl Into<String>,
        budget: StageBudget,
        remaining_request_usd: f64,
        request_id: &str,
        stage_id: &str,
    ) -> Result<GatewaySession, GatewayError> {
        let route_class = route_class.into();
        let route = self.routing.route(&route_class)?;
        let budget = BudgetSession::admit(
            route,
            self.routing.safety_factor(),
            budget,
            remaining_request_usd,
            Instant::now(),
        )
        .map_err(GatewayError::Budget)?;
        let charge_usd = route.expected_case_usd * self.routing.safety_factor();
        // MAMBO-5-07: the reservation carries identity — a fresh id plus
        // the owning request id — so out-of-process terminations (kill,
        // crash) can settle or reap exactly this slice of the day
        // aggregate later.
        let reservation_id = uuid::Uuid::new_v4().to_string();
        let outcome = self
            .ledger
            .reserve(
                &reservation_id,
                request_id,
                charge_usd,
                self.routing.daily_ceiling_usd(),
            )
            .await?;
        if let ReserveOutcome::CeilingReached { utc_day } = outcome {
            self.spans
                .record(&InvocationSpan {
                    request_id: request_id.to_owned(),
                    stage_id: stage_id.to_owned(),
                    operation_name: "admission",
                    provider: route.provider.clone(),
                    model: route.model.clone(),
                    input_tokens: 0,
                    output_tokens: 0,
                    cached_input_tokens: None,
                    cache_hit_rate: 0.0,
                    routing_table_version: self.routing.version().to_owned(),
                    event: Some(GatewaySpanEvent::DailyCeilingRefusal { utc_day }),
                })
                .await?;
            return Err(GatewayError::Budget(BudgetStop::DailyCeilingReached));
        }
        Ok(GatewaySession {
            gateway: self.clone(),
            route_class,
            reservation_id,
            budget: Arc::new(tokio::sync::Mutex::new(budget)),
        })
    }

    pub async fn invoke(
        &self,
        request: GatewayRequest,
    ) -> Result<AttributedResponse, GatewayError> {
        let session = self
            .start_session(
                request.route_class.clone(),
                request.stage_budget,
                request.remaining_request_usd,
                &request.request_id,
                &request.stage_id,
            )
            .await?;
        session.invoke(request).await
    }

    async fn invoke_permitted(
        &self,
        request: GatewayRequest,
        max_output_tokens: u64,
        was_clamped: bool,
    ) -> Result<(AttributedResponse, bool), GatewayError> {
        let route = self.routing.route(&request.route_class)?;
        // MAMBO-3-53 backstop: the in-process chat path completes over the
        // OpenAI-compatible provider only. Fail closed before any upstream
        // byte rather than send a route pinned to a different provider's
        // model to this upstream.
        if route.provider != routing::OPENAI_COMPATIBLE_PROVIDER {
            return Err(GatewayError::InvalidRequest(format!(
                "route {:?} is pinned to provider {:?}; the in-process chat path serves only {:?}",
                request.route_class,
                route.provider,
                routing::OPENAI_COMPATIBLE_PROVIDER
            )));
        }
        let response = self
            .provider
            .complete(
                &route.model,
                &request.prompt,
                max_output_tokens,
                &route.reasoning_effort,
            )
            .await?;
        let cost_usd = calculate_cost(route.price, &response.usage)?;
        let attribution = AttributionRow {
            request_id: request.request_id.clone(),
            stage_id: request.stage_id.clone(),
            invocation: ModelInvocation {
                provider: route.provider.clone(),
                model: route.model.clone(),
                input_tokens: response.usage.input_tokens,
                cached_input_tokens: response.usage.cached_input_tokens,
                output_tokens: response.usage.output_tokens,
                cost_usd: Some(cost_usd),
                accounting: Accounting::GatewayMetered,
                imputation_method: None,
            },
            routing_table_version: self.routing.version().to_owned(),
            recorded_at: SystemTime::now(),
            input_artifacts: request
                .input_artifacts
                .into_iter()
                .map(|artifact| InputArtifactAttribution {
                    artifact_id: artifact.artifact_id,
                    input_tokens: artifact.input_tokens,
                })
                .collect(),
        };
        self.store.0.write(&attribution).await?;

        let cached = response.usage.cached_input_tokens.unwrap_or(0);
        let cache_hit_rate = if response.usage.input_tokens == 0 {
            0.0
        } else {
            cached as f64 / response.usage.input_tokens as f64
        };
        let truncation = was_clamped && response.finish_reason.as_deref() == Some("length");
        self.spans
            .record(&InvocationSpan {
                request_id: request.request_id,
                stage_id: request.stage_id,
                operation_name: "chat",
                provider: route.provider.clone(),
                model: route.model.clone(),
                input_tokens: response.usage.input_tokens,
                output_tokens: response.usage.output_tokens,
                cached_input_tokens: response.usage.cached_input_tokens,
                cache_hit_rate,
                routing_table_version: self.routing.version().to_owned(),
                event: truncation.then_some(GatewaySpanEvent::BudgetClampTruncation),
            })
            .await?;

        Ok((
            AttributedResponse {
                response,
                attribution,
            },
            truncation,
        ))
    }

    /// SALSA-2-20: one permitted responses pass-through call — upstream
    /// relay, cost calculation, durable attribution, and span recording.
    /// Returns only after attribution and span recording both succeed, like
    /// `invoke_permitted`.
    async fn relay_responses_permitted(
        &self,
        passthrough: &ResponsesPassthrough,
    ) -> Result<(provider::ResponsesRelay, AttributionRow), GatewayError> {
        let route = self.routing.route(&passthrough.route_class)?;
        // MAMBO-3-53 backstop behind the facade's route-pin gate: this
        // relay serves ONLY routes pinned to the OpenAI-compatible
        // provider. Fail closed before any upstream byte rather than
        // splice the pinned model into a different upstream's request.
        if route.provider != routing::OPENAI_COMPATIBLE_PROVIDER {
            return Err(GatewayError::InvalidRequest(format!(
                "route {:?} is pinned to provider {:?}; the responses relay serves only {:?}",
                passthrough.route_class,
                route.provider,
                routing::OPENAI_COMPATIBLE_PROVIDER
            )));
        }
        let relay = self
            .provider
            .relay_responses(&passthrough.provider_bound_body)
            .await?;
        let cost_usd = calculate_cost(route.price, &relay.usage)?;
        let attribution = AttributionRow {
            request_id: passthrough.request_id.clone(),
            stage_id: passthrough.stage_id.clone(),
            invocation: ModelInvocation {
                provider: route.provider.clone(),
                model: route.model.clone(),
                input_tokens: relay.usage.input_tokens,
                cached_input_tokens: relay.usage.cached_input_tokens,
                output_tokens: relay.usage.output_tokens,
                cost_usd: Some(cost_usd),
                accounting: Accounting::GatewayMetered,
                imputation_method: None,
            },
            routing_table_version: self.routing.version().to_owned(),
            recorded_at: SystemTime::now(),
            input_artifacts: Vec::new(),
        };
        self.store.0.write(&attribution).await?;

        let cached = relay.usage.cached_input_tokens.unwrap_or(0);
        let cache_hit_rate = if relay.usage.input_tokens == 0 {
            0.0
        } else {
            cached as f64 / relay.usage.input_tokens as f64
        };
        self.spans
            .record(&InvocationSpan {
                request_id: passthrough.request_id.clone(),
                stage_id: passthrough.stage_id.clone(),
                operation_name: "responses",
                provider: route.provider.clone(),
                model: route.model.clone(),
                input_tokens: relay.usage.input_tokens,
                output_tokens: relay.usage.output_tokens,
                cached_input_tokens: relay.usage.cached_input_tokens,
                cache_hit_rate,
                routing_table_version: self.routing.version().to_owned(),
                event: None,
            })
            .await?;

        Ok((relay, attribution))
    }

    /// SALSA-3-31 Phase B: one permitted Claude Messages pass-through call —
    /// upstream relay, cost calculation, durable attribution, and span
    /// recording — mirroring `relay_responses_permitted`. Returns only
    /// after attribution and span recording both succeed. The attribution
    /// row is schema-identical to Codex-served rows: gateway-metered usage
    /// against the routed provider/model with the stage identity.
    async fn relay_messages_permitted(
        &self,
        passthrough: &MessagesPassthrough,
    ) -> Result<(provider::MessagesRelay, AttributionRow), GatewayError> {
        let anthropic = self.anthropic.as_ref().ok_or_else(|| {
            GatewayError::Provider(ProviderError::Transport(
                "anthropic messages provider is not configured".to_owned(),
            ))
        })?;
        let route = self.routing.route(&passthrough.route_class)?;
        // MAMBO-3-53 backstop behind the facade's route-pin gate: this
        // relay serves ONLY routes pinned to the Anthropic Messages
        // provider. Fail closed before any upstream byte rather than
        // splice the pinned model into a different upstream's request.
        if route.provider != routing::ANTHROPIC_MESSAGES_PROVIDER {
            return Err(GatewayError::InvalidRequest(format!(
                "route {:?} is pinned to provider {:?}; the messages relay serves only {:?}",
                passthrough.route_class,
                route.provider,
                routing::ANTHROPIC_MESSAGES_PROVIDER
            )));
        }
        let relay = anthropic
            .relay_messages(
                &passthrough.provider_bound_body,
                &passthrough.anthropic_version,
                passthrough.anthropic_beta.as_deref(),
            )
            .await?;
        let cost_usd = calculate_cost(route.price, &relay.usage)?;
        let attribution = AttributionRow {
            request_id: passthrough.request_id.clone(),
            stage_id: passthrough.stage_id.clone(),
            invocation: ModelInvocation {
                provider: route.provider.clone(),
                model: route.model.clone(),
                input_tokens: relay.usage.input_tokens,
                cached_input_tokens: relay.usage.cached_input_tokens,
                output_tokens: relay.usage.output_tokens,
                cost_usd: Some(cost_usd),
                accounting: Accounting::GatewayMetered,
                imputation_method: None,
            },
            routing_table_version: self.routing.version().to_owned(),
            recorded_at: SystemTime::now(),
            input_artifacts: Vec::new(),
        };
        self.store.0.write(&attribution).await?;

        let cached = relay.usage.cached_input_tokens.unwrap_or(0);
        let cache_hit_rate = if relay.usage.input_tokens == 0 {
            0.0
        } else {
            cached as f64 / relay.usage.input_tokens as f64
        };
        self.spans
            .record(&InvocationSpan {
                request_id: passthrough.request_id.clone(),
                stage_id: passthrough.stage_id.clone(),
                operation_name: "messages",
                provider: route.provider.clone(),
                model: route.model.clone(),
                input_tokens: relay.usage.input_tokens,
                output_tokens: relay.usage.output_tokens,
                cached_input_tokens: relay.usage.cached_input_tokens,
                cache_hit_rate,
                routing_table_version: self.routing.version().to_owned(),
                event: None,
            })
            .await?;

        Ok((relay, attribution))
    }
}

#[derive(Clone)]
pub struct GatewaySession {
    gateway: Gateway,
    route_class: String,
    /// Identity of the session's standing daily-ledger reservation row
    /// (MAMBO-5-07); settlement and kill-path teardown close it by id.
    reservation_id: String,
    budget: Arc<tokio::sync::Mutex<BudgetSession>>,
}

impl GatewaySession {
    pub async fn settle(&self) -> Result<(), GatewayError> {
        let remainder = {
            let mut budget = self.budget.lock().await;
            budget.take_remaining_ledger_reserve()
        };
        if remainder == 0.0 {
            // Fully attributed (or already settled in-process): the row's
            // durable remainder was drained by the same reconcile calls
            // that drained the in-memory reserve — nothing left to close.
            return Ok(());
        }
        // The durable row's remainder is authoritative; `settle` closes it
        // and releases it through the GREATEST-guarded reconcile path.
        self.gateway.ledger.settle(&self.reservation_id).await?;
        Ok(())
    }

    pub async fn invoke(
        &self,
        request: GatewayRequest,
    ) -> Result<AttributedResponse, GatewayError> {
        validate_request(&request)?;
        if request.route_class != self.route_class {
            return Err(GatewayError::InvalidRequest(
                "request route_class does not match the admitted session".to_owned(),
            ));
        }
        let route = self.gateway.routing.route(&request.route_class)?;
        let mut budget = self.budget.lock().await;
        let decision = budget
            .check_call(
                route,
                request.actual_input_tokens,
                request.max_output_tokens,
                Instant::now(),
            )
            .map_err(GatewayError::Budget)?;
        let response = self
            .gateway
            .invoke_permitted(
                request.clone(),
                decision.max_output_tokens,
                decision.max_output_tokens < request.max_output_tokens,
            )
            .await;
        match response {
            Ok((response, truncation)) => {
                let cost = response
                    .attribution()
                    .invocation
                    .cost_usd
                    .expect("gateway-metered attribution has a cost");
                budget.record_attributed_spend(cost);
                let release = budget.take_ledger_release(cost);
                self.gateway
                    .ledger
                    .reconcile(&self.reservation_id, cost, release)
                    .await?;
                if truncation {
                    Err(GatewayError::Budget(BudgetStop::ClampTruncation))
                } else {
                    Ok(response)
                }
            }
            Err(error) => Err(error),
        }
    }

    /// SALSA-2-10 (facade, contract `retry.class: transport-only`): one
    /// approved budget decision (ONE turn), with provider invocation retried
    /// only for `Transport`/`Timeout` failures up to `max_attempts` total
    /// attempts. The retry reuses the single admitted decision — it never
    /// consumes another turn or budget check — and spend is recorded once,
    /// from the attempt that succeeded. All other failures surface
    /// unchanged on the first occurrence.
    pub async fn invoke_with_transport_retry(
        &self,
        request: GatewayRequest,
        max_attempts: u32,
        mut on_transport_retry: impl FnMut(u32) + Send,
    ) -> Result<AttributedResponse, GatewayError> {
        validate_request(&request)?;
        if request.route_class != self.route_class {
            return Err(GatewayError::InvalidRequest(
                "request route_class does not match the admitted session".to_owned(),
            ));
        }
        let route = self.gateway.routing.route(&request.route_class)?;
        let mut budget = self.budget.lock().await;
        let decision = budget
            .check_call(
                route,
                request.actual_input_tokens,
                request.max_output_tokens,
                Instant::now(),
            )
            .map_err(GatewayError::Budget)?;
        let max_attempts = max_attempts.max(1);
        let mut attempt: u32 = 1;
        loop {
            let response = self
                .gateway
                .invoke_permitted(
                    request.clone(),
                    decision.max_output_tokens,
                    decision.max_output_tokens < request.max_output_tokens,
                )
                .await;
            match response {
                Ok((response, truncation)) => {
                    let cost = response
                        .attribution()
                        .invocation
                        .cost_usd
                        .expect("gateway-metered attribution has a cost");
                    budget.record_attributed_spend(cost);
                    let release = budget.take_ledger_release(cost);
                    self.gateway
                        .ledger
                        .reconcile(&self.reservation_id, cost, release)
                        .await?;
                    return if truncation {
                        Err(GatewayError::Budget(BudgetStop::ClampTruncation))
                    } else {
                        Ok(response)
                    };
                }
                Err(GatewayError::Provider(error))
                    if attempt < max_attempts
                        && matches!(
                            error,
                            ProviderError::Transport(_) | ProviderError::Timeout
                        ) =>
                {
                    attempt += 1;
                    on_transport_retry(attempt);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// SALSA-2-20 (frozen responses profile): one admitted budget decision
    /// per facade request (ONE turn), with the input estimate taken over the
    /// exact provider-bound serialized bytes (E2-15). Transport-class
    /// failures (`Transport`/`Timeout`) are retried up to `max_attempts`
    /// total attempts reusing the single admitted decision; because the
    /// upstream stream is fully buffered before any byte is relayed to the
    /// agent, every retry happens strictly before the first relayed byte.
    /// The pass-through forwards the agent's body verbatim (model swapped),
    /// so the budget clamp cannot rewrite its output cap: authoritative
    /// control is the budget refusal before the call plus post-call
    /// gateway-metered spend recorded against subsequent calls.
    pub(crate) async fn relay_responses_with_transport_retry(
        &self,
        passthrough: ResponsesPassthrough,
        max_attempts: u32,
        mut on_transport_retry: impl FnMut(u32) + Send,
    ) -> Result<provider::ResponsesRelay, GatewayError> {
        for (name, value) in [
            ("request_id", passthrough.request_id.as_str()),
            ("stage_id", passthrough.stage_id.as_str()),
            ("route_class", passthrough.route_class.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(GatewayError::InvalidRequest(format!(
                    "{name} must not be empty"
                )));
            }
        }
        if passthrough.route_class != self.route_class {
            return Err(GatewayError::InvalidRequest(
                "request route_class does not match the admitted session".to_owned(),
            ));
        }
        let route = self.gateway.routing.route(&passthrough.route_class)?;
        let mut budget = self.budget.lock().await;
        // The decision's output clamp is not enforceable on a verbatim
        // pass-through; the refusal (429 before any upstream call) is.
        let _decision = budget
            .check_call(
                route,
                passthrough.actual_input_tokens,
                passthrough.max_output_tokens,
                Instant::now(),
            )
            .map_err(GatewayError::Budget)?;
        let max_attempts = max_attempts.max(1);
        let mut attempt: u32 = 1;
        loop {
            match self.gateway.relay_responses_permitted(&passthrough).await {
                Ok((relay, attribution)) => {
                    let cost = attribution
                        .invocation
                        .cost_usd
                        .expect("gateway-metered attribution has a cost");
                    budget.record_attributed_spend(cost);
                    let release = budget.take_ledger_release(cost);
                    self.gateway
                        .ledger
                        .reconcile(&self.reservation_id, cost, release)
                        .await?;
                    return Ok(relay);
                }
                Err(GatewayError::Provider(error))
                    if attempt < max_attempts
                        && matches!(
                            error,
                            ProviderError::Transport(_) | ProviderError::Timeout
                        ) =>
                {
                    attempt += 1;
                    on_transport_retry(attempt);
                }
                Err(error) => return Err(error),
            }
        }
    }

    /// SALSA-3-31 Phase B: budget-gated verbatim Claude Messages relay,
    /// mirroring `relay_responses_with_transport_retry` — exactly one
    /// budget admission decision per agent turn (429 before any upstream
    /// byte on refusal), with retries confined to transport-class failures
    /// of the single permitted call.
    pub(crate) async fn relay_messages_with_transport_retry(
        &self,
        passthrough: MessagesPassthrough,
        max_attempts: u32,
        mut on_transport_retry: impl FnMut(u32) + Send,
    ) -> Result<provider::MessagesRelay, GatewayError> {
        for (name, value) in [
            ("request_id", passthrough.request_id.as_str()),
            ("stage_id", passthrough.stage_id.as_str()),
            ("route_class", passthrough.route_class.as_str()),
        ] {
            if value.trim().is_empty() {
                return Err(GatewayError::InvalidRequest(format!(
                    "{name} must not be empty"
                )));
            }
        }
        if passthrough.route_class != self.route_class {
            return Err(GatewayError::InvalidRequest(
                "request route_class does not match the admitted session".to_owned(),
            ));
        }
        let route = self.gateway.routing.route(&passthrough.route_class)?;
        let mut budget = self.budget.lock().await;
        // The decision's output clamp is not enforceable on a verbatim
        // pass-through; the refusal (429 before any upstream call) is.
        let _decision = budget
            .check_call(
                route,
                passthrough.actual_input_tokens,
                passthrough.max_output_tokens,
                Instant::now(),
            )
            .map_err(GatewayError::Budget)?;
        let max_attempts = max_attempts.max(1);
        let mut attempt: u32 = 1;
        loop {
            match self.gateway.relay_messages_permitted(&passthrough).await {
                Ok((relay, attribution)) => {
                    let cost = attribution
                        .invocation
                        .cost_usd
                        .expect("gateway-metered attribution has a cost");
                    budget.record_attributed_spend(cost);
                    let release = budget.take_ledger_release(cost);
                    self.gateway
                        .ledger
                        .reconcile(&self.reservation_id, cost, release)
                        .await?;
                    return Ok(relay);
                }
                Err(GatewayError::Provider(error))
                    if attempt < max_attempts
                        && matches!(
                            error,
                            ProviderError::Transport(_) | ProviderError::Timeout
                        ) =>
                {
                    attempt += 1;
                    on_transport_retry(attempt);
                }
                Err(error) => return Err(error),
            }
        }
    }

    pub async fn remaining_usd(&self) -> f64 {
        self.budget.lock().await.remaining_usd()
    }

    pub async fn budget_utilization(&self) -> f64 {
        self.budget.lock().await.utilization()
    }
}

fn validate_request(request: &GatewayRequest) -> Result<(), GatewayError> {
    for (name, value) in [
        ("request_id", request.request_id.as_str()),
        ("stage_id", request.stage_id.as_str()),
        ("route_class", request.route_class.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(GatewayError::InvalidRequest(format!(
                "{name} must not be empty"
            )));
        }
    }
    let mut artifact_ids = std::collections::BTreeSet::new();
    for artifact in &request.input_artifacts {
        if artifact.artifact_id.trim().is_empty() {
            return Err(GatewayError::InvalidRequest(
                "artifact_id must not be empty".to_owned(),
            ));
        }
        if !artifact_ids.insert(&artifact.artifact_id) {
            return Err(GatewayError::InvalidRequest(format!(
                "duplicate artifact_id: {}",
                artifact.artifact_id
            )));
        }
    }
    Ok(())
}

pub fn calculate_cost(price: PriceCard, usage: &ProviderUsage) -> Result<f64, GatewayError> {
    let cached = usage.cached_input_tokens.unwrap_or(0);
    let uncached = usage.input_tokens.checked_sub(cached).ok_or_else(|| {
        GatewayError::InvalidRequest("cached input exceeds total input".to_owned())
    })?;
    let cost = uncached as f64 * price.input_usd_per_token
        + cached as f64 * price.cached_input_usd_per_token
        + usage.output_tokens as f64 * price.output_usd_per_token;
    if !cost.is_finite() || cost < 0.0 {
        return Err(GatewayError::InvalidRequest(
            "computed cost is not finite and non-negative".to_owned(),
        ));
    }
    Ok(cost)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn price_card_matches_hand_computed_fixture() {
        let cost = calculate_cost(
            PriceCard {
                input_usd_per_token: 0.01,
                cached_input_usd_per_token: 0.002,
                output_usd_per_token: 0.03,
            },
            &ProviderUsage {
                input_tokens: 100,
                cached_input_tokens: Some(40),
                output_tokens: 25,
            },
        )
        .expect("cost must calculate");
        // 60 × .01 + 40 × .002 + 25 × .03 = 1.43
        assert!((cost - 1.43).abs() < f64::EPSILON * 8.0);
    }
}
