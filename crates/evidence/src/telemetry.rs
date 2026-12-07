//! OpenTelemetry span helpers for diagnostics.
//!
//! The exported attribute constants below are the single source of truth for
//! MAMBO correlation, reference, and GenAI attribute names. Helpers accept
//! typed identifiers, hashes, and metadata; their inputs have no prompt or
//! response body fields.
//!
//! [`Telemetry::init_otlp`] installs a tracing subscriber backed by the local
//! OTLP/HTTP collector. The typed span helpers create native OpenTelemetry
//! spans so attribute keys are always taken from the constants in this module.

use std::{error::Error, fmt};

use contracts::{RiskTier, StageName};
use opentelemetry::{
    Context, KeyValue,
    trace::{TraceContextExt, Tracer as _, TracerProvider as _},
};
use opentelemetry_otlp::WithExportConfig as _;
use opentelemetry_sdk::{Resource, trace::SdkTracerProvider};
use tracing_subscriber::prelude::*;

/// Request correlation attribute; value is the request UUID.
pub const REQUEST_ID_ATTRIBUTE: &str = "factory.request_id";
/// Stage correlation attribute; value is the stage UUID.
pub const STAGE_ID_ATTRIBUTE: &str = "factory.stage_id";
/// Contract stage name attribute.
pub const STAGE_NAME_ATTRIBUTE: &str = "factory.stage_name";
/// Evidence artifact identifier reference, never artifact content.
pub const ARTIFACT_ID_ATTRIBUTE: &str = "factory.artifact_id";
/// Lowercase hexadecimal SHA-256 reference, never artifact content.
pub const CONTENT_HASH_ATTRIBUTE: &str = "factory.content_hash";
/// Risk tier attached to the request and its spans.
pub const RISK_TIER_ATTRIBUTE: &str = "factory.risk_tier";
/// Skill content hash reference attached to a stage span.
pub const SKILL_HASH_ATTRIBUTE: &str = "factory.skill_hash";
/// Agent attempt number for subprocess spans.
pub const AGENT_ATTEMPT_ATTRIBUTE: &str = "factory.agent.attempt";
/// Agent subprocess identifier reference.
pub const AGENT_ID_ATTRIBUTE: &str = "factory.agent.id";
/// GitHub mutation identifier reference.
pub const MUTATION_ID_ATTRIBUTE: &str = "factory.mutation_id";
/// GenAI semantic convention: provider name.
pub const GEN_AI_PROVIDER_NAME_ATTRIBUTE: &str = "gen_ai.provider.name";
/// GenAI semantic convention: requested model.
pub const GEN_AI_REQUEST_MODEL_ATTRIBUTE: &str = "gen_ai.request.model";
/// GenAI semantic convention: input token count.
pub const GEN_AI_USAGE_INPUT_TOKENS_ATTRIBUTE: &str = "gen_ai.usage.input_tokens";
/// GenAI semantic convention: output token count.
pub const GEN_AI_USAGE_OUTPUT_TOKENS_ATTRIBUTE: &str = "gen_ai.usage.output_tokens";
/// GenAI semantic convention: cached input token count.
pub const GEN_AI_USAGE_CACHED_INPUT_TOKENS_ATTRIBUTE: &str = "gen_ai.usage.cached_input_tokens";

/// OpenTelemetry service name and instrumentation scope for MAMBO.
pub const SERVICE_NAME: &str = "software-mambo";
const WORKFLOW_SPAN_NAME: &str = "factory.workflow";
const STAGE_SPAN_NAME: &str = "factory.stage";
const AGENT_SPAN_NAME: &str = "factory.agent_subprocess";
const GITHUB_MUTATION_SPAN_NAME: &str = "factory.github_mutation";
const MODEL_CALL_SPAN_NAME: &str = "gen_ai.client.operation";

/// A UUIDv7 request identifier represented as bytes, not arbitrary text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RequestId([u8; 16]);

impl RequestId {
    /// Constructs an identifier only if the bytes encode a UUIDv7.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 16]) -> Option<Self> {
        is_uuid_v7(&bytes).then_some(Self(bytes))
    }

    #[must_use]
    pub fn as_uuid_string(self) -> String {
        uuid_string(&self.0)
    }
}

/// A UUIDv7 stage identifier represented as bytes, not arbitrary text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StageId([u8; 16]);

impl StageId {
    /// Constructs an identifier only if the bytes encode a UUIDv7.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 16]) -> Option<Self> {
        is_uuid_v7(&bytes).then_some(Self(bytes))
    }

    #[must_use]
    pub fn as_uuid_string(self) -> String {
        uuid_string(&self.0)
    }
}

/// A fixed-size SHA-256 digest reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentHash([u8; 32]);

impl ContentHash {
    #[must_use]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    fn as_hex(self) -> String {
        hex::encode(self.0)
    }
}

/// A fixed-size artifact identifier plus its content hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArtifactReference {
    artifact_id: [u8; 16],
    content_hash: ContentHash,
}

impl ArtifactReference {
    #[must_use]
    pub const fn new(artifact_id: [u8; 16], content_hash: ContentHash) -> Self {
        Self {
            artifact_id,
            content_hash,
        }
    }

    fn artifact_id_hex(self) -> String {
        hex::encode(self.artifact_id)
    }
}

/// Request identifiers and reference-only metadata shared by a trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestReference {
    request_id: RequestId,
    risk_tier: Option<RiskTier>,
}

impl RequestReference {
    #[must_use]
    pub const fn new(request_id: RequestId, risk_tier: Option<RiskTier>) -> Self {
        Self {
            request_id,
            risk_tier,
        }
    }
}

/// Stage identifier and reference-only metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageReference {
    stage_id: StageId,
    name: StageName,
    skill_hash: Option<ContentHash>,
    artifacts: Vec<ArtifactReference>,
}

impl StageReference {
    #[must_use]
    pub const fn new(stage_id: StageId, name: StageName) -> Self {
        Self {
            stage_id,
            name,
            skill_hash: None,
            artifacts: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_skill_hash(mut self, skill_hash: ContentHash) -> Self {
        self.skill_hash = Some(skill_hash);
        self
    }

    #[must_use]
    pub fn with_artifacts(mut self, artifacts: Vec<ArtifactReference>) -> Self {
        self.artifacts = artifacts;
        self
    }
}

/// Agent subprocess metadata for a child span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentReference {
    agent_id: [u8; 16],
    attempt: u32,
}

impl AgentReference {
    #[must_use]
    pub const fn new(agent_id: [u8; 16], attempt: u32) -> Self {
        Self { agent_id, attempt }
    }
}

/// GitHub mutation identifier reference for a child span.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MutationReference {
    mutation_id: [u8; 16],
}

impl MutationReference {
    #[must_use]
    pub const fn new(mutation_id: [u8; 16]) -> Self {
        Self { mutation_id }
    }
}

/// A validated provider or model identifier, not arbitrary span text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentName(String);

impl ComponentName {
    /// Creates a bounded identifier containing only name characters.
    ///
    /// The constructor consumes owned metadata, while span helpers never take
    /// body strings. Spaces, control characters, empty names, and long values
    /// are rejected.
    pub fn new(value: String) -> Result<Self, InvalidComponentName> {
        let valid = !value.is_empty()
            && value.len() <= 128
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._:/-".contains(&byte));
        if valid {
            Ok(Self(value))
        } else {
            Err(InvalidComponentName)
        }
    }
}

/// Invalid provider/model identifier metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidComponentName;

impl fmt::Display for InvalidComponentName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("component name must be 1-128 ASCII identifier characters")
    }
}

impl Error for InvalidComponentName {}

/// Provider, model, and usage metadata for a model-call span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCallReference {
    provider: ComponentName,
    model: ComponentName,
    input_tokens: i64,
    output_tokens: i64,
    cached_input_tokens: Option<i64>,
}

impl ModelCallReference {
    pub fn new(
        provider: ComponentName,
        model: ComponentName,
        input_tokens: u64,
        output_tokens: u64,
        cached_input_tokens: Option<u64>,
    ) -> Result<Self, TokenCountOutOfRange> {
        Ok(Self {
            provider,
            model,
            input_tokens: i64::try_from(input_tokens).map_err(|_| TokenCountOutOfRange)?,
            output_tokens: i64::try_from(output_tokens).map_err(|_| TokenCountOutOfRange)?,
            cached_input_tokens: cached_input_tokens
                .map(i64::try_from)
                .transpose()
                .map_err(|_| TokenCountOutOfRange)?,
        })
    }
}

/// Token count metadata exceeded the OpenTelemetry signed-integer range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenCountOutOfRange;

impl fmt::Display for TokenCountOutOfRange {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("token count exceeds the OpenTelemetry signed-integer range")
    }
}

impl Error for TokenCountOutOfRange {}

/// Configured OpenTelemetry provider used by MAMBO span helpers.
#[derive(Clone)]
pub struct Telemetry {
    provider: SdkTracerProvider,
}

impl Telemetry {
    /// Installs OTLP/HTTP export and bridges ordinary `tracing` spans to OTel.
    ///
    /// Pass the collector's OTLP/HTTP trace endpoint, for example
    /// `http://127.0.0.1:4318/v1/traces` for the SF-1-04 compose stack.
    pub fn init_otlp(endpoint: impl Into<String>) -> Result<Self, Box<dyn Error + Send + Sync>> {
        let exporter = opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .with_endpoint(endpoint.into())
            .build()?;
        let provider = SdkTracerProvider::builder()
            .with_batch_exporter(exporter)
            .with_resource(Resource::builder().with_service_name(SERVICE_NAME).build())
            .build();
        let layer = tracing_opentelemetry::layer().with_tracer(provider.tracer(SERVICE_NAME));
        tracing_subscriber::registry().with(layer).try_init()?;
        opentelemetry::global::set_tracer_provider(provider.clone());
        Ok(Self { provider })
    }

    /// Uses an explicitly configured provider, primarily for in-memory tests.
    #[must_use]
    pub const fn from_provider(provider: SdkTracerProvider) -> Self {
        Self { provider }
    }

    /// An in-process capturing telemetry pipeline for tests (SALSA-2-21):
    /// spans are exported synchronously into the returned [`SpanCapture`]
    /// instead of leaving the process. No global state is installed.
    #[must_use]
    pub fn capturing() -> (Self, SpanCapture) {
        let capture = SpanCapture::default();
        let exporter = CapturingExporter {
            spans: std::sync::Arc::clone(&capture.spans),
        };
        let provider = SdkTracerProvider::builder()
            .with_simple_exporter(exporter)
            .build();
        (Self { provider }, capture)
    }

    /// Flushes completed spans, returning exporter failures to the caller.
    pub fn flush(&self) -> opentelemetry_sdk::error::OTelSdkResult {
        self.provider.force_flush()
    }

    /// Shuts down the provider, returning exporter failures to the caller.
    pub fn shutdown(&self) -> opentelemetry_sdk::error::OTelSdkResult {
        self.provider.shutdown()
    }

    /// Starts the root workflow span for a request.
    #[must_use]
    pub fn workflow_span(&self, request: &RequestReference) -> SpanScope {
        let mut attributes = vec![KeyValue::new(
            REQUEST_ID_ATTRIBUTE,
            request.request_id.as_uuid_string(),
        )];
        if let Some(risk_tier) = request.risk_tier {
            attributes.push(KeyValue::new(RISK_TIER_ATTRIBUTE, risk_tier.as_str()));
        }
        self.start_span(WORKFLOW_SPAN_NAME, Context::new(), attributes)
    }

    /// Starts a stage span beneath its workflow span.
    #[must_use]
    pub fn stage_span(
        &self,
        parent: &SpanScope,
        request: &RequestReference,
        stage: &StageReference,
    ) -> SpanScope {
        let mut attributes = correlation_attributes(request, stage);
        attributes.push(KeyValue::new(STAGE_NAME_ATTRIBUTE, stage.name.as_str()));
        append_reference_attributes(&mut attributes, stage);
        self.start_span(STAGE_SPAN_NAME, parent.context.clone(), attributes)
    }

    /// Starts an agent-subprocess span beneath the stage span.
    #[must_use]
    pub fn agent_subprocess_span(
        &self,
        parent: &SpanScope,
        request: &RequestReference,
        stage: &StageReference,
        agent: AgentReference,
    ) -> SpanScope {
        let mut attributes = correlation_attributes(request, stage);
        append_reference_attributes(&mut attributes, stage);
        attributes.push(KeyValue::new(
            AGENT_ATTEMPT_ATTRIBUTE,
            i64::from(agent.attempt),
        ));
        attributes.push(KeyValue::new(
            AGENT_ID_ATTRIBUTE,
            hex::encode(agent.agent_id),
        ));
        self.start_span(AGENT_SPAN_NAME, parent.context.clone(), attributes)
    }

    /// Starts a GitHub mutation span beneath the stage span.
    #[must_use]
    pub fn github_mutation_span(
        &self,
        parent: &SpanScope,
        request: &RequestReference,
        stage: &StageReference,
        mutation: MutationReference,
    ) -> SpanScope {
        let mut attributes = correlation_attributes(request, stage);
        append_reference_attributes(&mut attributes, stage);
        attributes.push(KeyValue::new(
            MUTATION_ID_ATTRIBUTE,
            hex::encode(mutation.mutation_id),
        ));
        self.start_span(
            GITHUB_MUTATION_SPAN_NAME,
            parent.context.clone(),
            attributes,
        )
    }

    /// Starts a GenAI-semconv model-call span beneath the stage span.
    #[must_use]
    pub fn model_call_span(
        &self,
        parent: &SpanScope,
        request: &RequestReference,
        stage: &StageReference,
        model_call: &ModelCallReference,
    ) -> SpanScope {
        let mut attributes = correlation_attributes(request, stage);
        append_reference_attributes(&mut attributes, stage);
        attributes.push(KeyValue::new(
            GEN_AI_PROVIDER_NAME_ATTRIBUTE,
            model_call.provider.0.clone(),
        ));
        attributes.push(KeyValue::new(
            GEN_AI_REQUEST_MODEL_ATTRIBUTE,
            model_call.model.0.clone(),
        ));
        attributes.push(KeyValue::new(
            GEN_AI_USAGE_INPUT_TOKENS_ATTRIBUTE,
            model_call.input_tokens,
        ));
        attributes.push(KeyValue::new(
            GEN_AI_USAGE_OUTPUT_TOKENS_ATTRIBUTE,
            model_call.output_tokens,
        ));
        if let Some(cached_input_tokens) = model_call.cached_input_tokens {
            attributes.push(KeyValue::new(
                GEN_AI_USAGE_CACHED_INPUT_TOKENS_ATTRIBUTE,
                cached_input_tokens,
            ));
        }
        self.start_span(MODEL_CALL_SPAN_NAME, parent.context.clone(), attributes)
    }

    fn start_span(
        &self,
        name: &'static str,
        parent: Context,
        attributes: Vec<KeyValue>,
    ) -> SpanScope {
        let tracer = self.provider.tracer(SERVICE_NAME);
        let span = tracer
            .span_builder(name)
            .with_attributes(attributes)
            .start_with_context(&tracer, &parent);
        SpanScope {
            context: parent.with_span(span),
        }
    }
}

/// A typed, OpenTelemetry-free span-event attribute value (SALSA-2-21):
/// identifiers, counts, and statuses only — callers have no channel for
/// prompt or response content beyond what they deliberately stringify.
#[derive(Debug, Clone, PartialEq)]
pub enum AttributeValue {
    /// An identifier or status string.
    Text(String),
    /// A count or other integral measurement.
    Integer(i64),
    /// A boolean status.
    Flag(bool),
}

impl From<AttributeValue> for opentelemetry::Value {
    fn from(value: AttributeValue) -> Self {
        match value {
            AttributeValue::Text(text) => Self::from(text),
            AttributeValue::Integer(number) => Self::from(number),
            AttributeValue::Flag(flag) => Self::from(flag),
        }
    }
}

/// An active span; dropping it ends the span and makes it eligible for export.
pub struct SpanScope {
    context: Context,
}

impl SpanScope {
    /// Records a named point-in-time event on this span (SALSA-2-21):
    /// stable event names with identifier/count/status attributes only.
    pub fn add_event(&self, name: &'static str, attributes: Vec<(&'static str, AttributeValue)>) {
        let attributes = attributes
            .into_iter()
            .map(|(key, value)| KeyValue::new(key, opentelemetry::Value::from(value)))
            .collect();
        self.context.span().add_event(name, attributes);
    }
}

impl Drop for SpanScope {
    fn drop(&mut self) {
        self.context.span().end();
    }
}

/// A captured span event: name plus stringified attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedSpanEvent {
    pub name: String,
    pub attributes: Vec<(String, String)>,
}

/// A captured span: name, stringified attributes, and events, in export
/// order. Values are stringified so capture consumers need no OpenTelemetry
/// dependency of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedSpan {
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub events: Vec<CapturedSpanEvent>,
}

/// Read side of [`Telemetry::capturing`]: the spans exported so far.
#[derive(Debug, Clone, Default)]
pub struct SpanCapture {
    spans: std::sync::Arc<std::sync::Mutex<Vec<CapturedSpan>>>,
}

impl SpanCapture {
    /// Snapshot of every span exported so far.
    #[must_use]
    pub fn spans(&self) -> Vec<CapturedSpan> {
        self.spans
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

#[derive(Debug, Default)]
struct CapturingExporter {
    spans: std::sync::Arc<std::sync::Mutex<Vec<CapturedSpan>>>,
}

impl opentelemetry_sdk::trace::SpanExporter for CapturingExporter {
    fn export(
        &self,
        batch: Vec<opentelemetry_sdk::trace::SpanData>,
    ) -> impl std::future::Future<Output = opentelemetry_sdk::error::OTelSdkResult> + Send {
        let captured: Vec<CapturedSpan> = batch
            .into_iter()
            .map(|span| CapturedSpan {
                name: span.name.into_owned(),
                attributes: span
                    .attributes
                    .iter()
                    .map(|kv| (kv.key.to_string(), kv.value.to_string()))
                    .collect(),
                events: span
                    .events
                    .events
                    .into_iter()
                    .map(|event| CapturedSpanEvent {
                        name: event.name.into_owned(),
                        attributes: event
                            .attributes
                            .iter()
                            .map(|kv| (kv.key.to_string(), kv.value.to_string()))
                            .collect(),
                    })
                    .collect(),
            })
            .collect();
        self.spans
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(captured);
        std::future::ready(Ok(()))
    }
}

fn correlation_attributes(request: &RequestReference, stage: &StageReference) -> Vec<KeyValue> {
    let mut attributes = vec![
        KeyValue::new(REQUEST_ID_ATTRIBUTE, request.request_id.as_uuid_string()),
        KeyValue::new(STAGE_ID_ATTRIBUTE, stage.stage_id.as_uuid_string()),
    ];
    if let Some(risk_tier) = request.risk_tier {
        attributes.push(KeyValue::new(RISK_TIER_ATTRIBUTE, risk_tier.as_str()));
    }
    attributes
}

fn append_reference_attributes(attributes: &mut Vec<KeyValue>, stage: &StageReference) {
    if let Some(skill_hash) = stage.skill_hash {
        attributes.push(KeyValue::new(SKILL_HASH_ATTRIBUTE, skill_hash.as_hex()));
    }
    for artifact in &stage.artifacts {
        attributes.push(KeyValue::new(
            ARTIFACT_ID_ATTRIBUTE,
            artifact.artifact_id_hex(),
        ));
        attributes.push(KeyValue::new(
            CONTENT_HASH_ATTRIBUTE,
            artifact.content_hash.as_hex(),
        ));
    }
}

fn is_uuid_v7(bytes: &[u8; 16]) -> bool {
    bytes[6] >> 4 == 7 && bytes[8] & 0xc0 == 0x80
}

fn uuid_string(bytes: &[u8; 16]) -> String {
    let value = hex::encode(bytes);
    format!(
        "{}-{}-{}-{}-{}",
        &value[0..8],
        &value[8..12],
        &value[12..16],
        &value[16..20],
        &value[20..32]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request_reference() -> RequestReference {
        let mut bytes = [0_u8; 16];
        bytes[6] = 0x70;
        bytes[8] = 0x80;
        RequestReference::new(RequestId::from_bytes(bytes).expect("uuid v7"), None)
    }

    // SALSA-2-21: span events land on the exported span with their typed
    // attributes stringified, in recording order.
    #[test]
    fn capturing_pipeline_exports_span_events_with_typed_attributes() {
        let (telemetry, capture) = Telemetry::capturing();
        {
            let span = telemetry.workflow_span(&request_reference());
            span.add_event(
                "facade_revoked",
                vec![
                    ("requests_served", AttributeValue::Integer(3)),
                    (
                        "budget_stop",
                        AttributeValue::Text("TurnCapExceeded".to_owned()),
                    ),
                    ("success", AttributeValue::Flag(true)),
                ],
            );
        }
        telemetry.flush().expect("flush");
        let spans = capture.spans();
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].name, "factory.workflow");
        assert!(
            spans[0]
                .attributes
                .iter()
                .any(|(key, _)| key == REQUEST_ID_ATTRIBUTE)
        );
        assert_eq!(
            spans[0].events,
            vec![CapturedSpanEvent {
                name: "facade_revoked".to_owned(),
                attributes: vec![
                    ("requests_served".to_owned(), "3".to_owned()),
                    ("budget_stop".to_owned(), "TurnCapExceeded".to_owned()),
                    ("success".to_owned(), "true".to_owned()),
                ],
            }]
        );
    }
}
