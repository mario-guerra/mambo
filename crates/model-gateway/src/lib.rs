//! In-process model gateway: immutable routing, prefix-stable prompts, and
//! mandatory durable attribution. A network service surface is intentionally
//! deferred for Phase 1.

mod attribution;
mod budget;
mod facade;
mod json;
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
pub use prompt::{ContextSegment, DynamicSegment, PromptAssembly, SchemaSegment, StaticSegment};
pub use provider::{OpenAiCompatibleClient, ProviderError, ProviderResponse, ProviderUsage};
pub use routing::{PriceCard, Route, RoutingError, RoutingTable};

use attribution::SharedStore;

pub type SpanFuture<'a> = Pin<Box<dyn Future<Output = Result<(), GatewayError>> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatewaySpanEvent {
    BudgetClampTruncation,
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
    store: SharedStore,
    spans: Arc<dyn SpanSink>,
}

impl Gateway {
    pub fn new(
        routing: RoutingTable,
        provider: OpenAiCompatibleClient,
        store: Arc<dyn AttributionStore>,
        spans: Arc<dyn SpanSink>,
    ) -> Self {
        Self {
            routing,
            provider,
            store: SharedStore(store),
            spans,
        }
    }

    pub fn start_session(
        &self,
        route_class: impl Into<String>,
        budget: StageBudget,
        remaining_request_usd: f64,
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
        Ok(GatewaySession {
            gateway: self.clone(),
            route_class,
            budget: Arc::new(tokio::sync::Mutex::new(budget)),
        })
    }

    pub async fn invoke(
        &self,
        request: GatewayRequest,
    ) -> Result<AttributedResponse, GatewayError> {
        let session = self.start_session(
            request.route_class.clone(),
            request.stage_budget,
            request.remaining_request_usd,
        )?;
        session.invoke(request).await
    }

    async fn invoke_permitted(
        &self,
        request: GatewayRequest,
        max_output_tokens: u64,
        was_clamped: bool,
    ) -> Result<(AttributedResponse, bool), GatewayError> {
        let route = self.routing.route(&request.route_class)?;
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
}

#[derive(Clone)]
pub struct GatewaySession {
    gateway: Gateway,
    route_class: String,
    budget: Arc<tokio::sync::Mutex<BudgetSession>>,
}

impl GatewaySession {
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
