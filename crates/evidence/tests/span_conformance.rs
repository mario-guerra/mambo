use contracts::StageName;
use evidence::telemetry::{
    ComponentName, GEN_AI_PROVIDER_NAME_ATTRIBUTE, GEN_AI_REQUEST_MODEL_ATTRIBUTE,
    GEN_AI_USAGE_INPUT_TOKENS_ATTRIBUTE, GEN_AI_USAGE_OUTPUT_TOKENS_ATTRIBUTE,
    InvalidComponentName, ModelCallReference, REQUEST_ID_ATTRIBUTE, RequestId, RequestReference,
    STAGE_ID_ATTRIBUTE, StageId, StageReference, Telemetry,
};
use opentelemetry::KeyValue;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};

#[derive(Debug)]
struct EvidenceStageRecord {
    stage_id: StageId,
    name: StageName,
}

struct CompletedRequestFixture {
    request_id: RequestId,
    stages: Vec<EvidenceStageRecord>,
}

fn completed_request_fixture() -> CompletedRequestFixture {
    CompletedRequestFixture {
        request_id: RequestId::from_bytes([
            0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x01,
        ])
        .expect("fixture request id is UUIDv7"),
        stages: vec![
            EvidenceStageRecord {
                stage_id: StageId::from_bytes([
                    0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
                    0x00, 0x00, 0x02,
                ])
                .expect("fixture stage id is UUIDv7"),
                name: StageName::IntakeClassify,
            },
            EvidenceStageRecord {
                stage_id: StageId::from_bytes([
                    0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00,
                    0x00, 0x00, 0x03,
                ])
                .expect("fixture stage id is UUIDv7"),
                name: StageName::Architect,
            },
        ],
    }
}

#[test]
fn each_evidence_stage_has_a_span_for_the_envelope_request() {
    let fixture = completed_request_fixture();
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    let telemetry = Telemetry::from_provider(provider.clone());
    let request = RequestReference::new(fixture.request_id, None);

    {
        let workflow = telemetry.workflow_span(&request);
        for stage in &fixture.stages {
            let stage_reference = StageReference::new(stage.stage_id, stage.name);
            let _span = telemetry.stage_span(&workflow, &request, &stage_reference);
        }
    }
    provider.force_flush().expect("in-memory export flushes");

    let spans = exporter
        .get_finished_spans()
        .expect("finished spans are available");
    assert_eq!(spans.len(), 3, "one workflow span plus two stage spans");

    let workflow_span = spans
        .iter()
        .find(|span| span.name == "factory.workflow")
        .expect("workflow span is exported");
    assert!(workflow_span.attributes.contains(&KeyValue::new(
        REQUEST_ID_ATTRIBUTE,
        fixture.request_id.as_uuid_string()
    )));

    for evidence_stage in &fixture.stages {
        let expected_stage_id = evidence_stage.stage_id_string();
        let stage_span = spans
            .iter()
            .find(|span| {
                span.attributes.contains(&KeyValue::new(
                    STAGE_ID_ATTRIBUTE,
                    expected_stage_id.clone(),
                ))
            })
            .expect("each evidence stage has a span with the same stage id");
        assert!(
            stage_span.attributes.contains(&KeyValue::new(
                REQUEST_ID_ATTRIBUTE,
                fixture.request_id.as_uuid_string()
            )),
            "stage span request_id matches the synthetic envelope request_id"
        );
        assert_eq!(
            stage_span.parent_span_id,
            workflow_span.span_context.span_id()
        );
    }
}

#[test]
fn model_call_span_uses_the_documented_genai_attributes() {
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    let telemetry = Telemetry::from_provider(provider.clone());
    let request_id = RequestId::from_bytes([
        0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x21,
    ])
    .expect("fixture request id is UUIDv7");
    let stage_id = StageId::from_bytes([
        0x01, 0x90, 0x00, 0x00, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x22,
    ])
    .expect("fixture stage id is UUIDv7");
    let request = RequestReference::new(request_id, None);
    let stage = StageReference::new(stage_id, StageName::Architect);
    let model_call = ModelCallReference::new(
        ComponentName::new("openai".to_owned()).expect("provider name is valid"),
        ComponentName::new("gpt-4.1".to_owned()).expect("model name is valid"),
        123,
        45,
        None,
    )
    .expect("token counts fit OpenTelemetry integer attributes");

    {
        let workflow = telemetry.workflow_span(&request);
        let stage_span = telemetry.stage_span(&workflow, &request, &stage);
        let _model_span = telemetry.model_call_span(&stage_span, &request, &stage, &model_call);
    }
    provider.force_flush().expect("in-memory export flushes");

    let spans = exporter
        .get_finished_spans()
        .expect("finished spans are available");
    let model_span = spans
        .iter()
        .find(|span| span.name == "gen_ai.client.operation")
        .expect("model-call span is exported");
    assert!(
        model_span
            .attributes
            .contains(&KeyValue::new(GEN_AI_PROVIDER_NAME_ATTRIBUTE, "openai"))
    );
    assert!(
        model_span
            .attributes
            .contains(&KeyValue::new(GEN_AI_REQUEST_MODEL_ATTRIBUTE, "gpt-4.1"))
    );
    assert!(
        model_span
            .attributes
            .contains(&KeyValue::new(GEN_AI_USAGE_INPUT_TOKENS_ATTRIBUTE, 123_i64))
    );
    assert!(
        model_span
            .attributes
            .contains(&KeyValue::new(GEN_AI_USAGE_OUTPUT_TOKENS_ATTRIBUTE, 45_i64))
    );
}

#[test]
fn model_metadata_rejects_body_shaped_values_and_unrepresentable_counts() {
    assert_eq!(
        ComponentName::new("prompt text".to_owned()).unwrap_err(),
        InvalidComponentName
    );
    let provider = ComponentName::new("openai".to_owned()).expect("provider name is valid");
    let model = ComponentName::new("gpt-4.1".to_owned()).expect("model name is valid");
    assert!(
        ModelCallReference::new(provider, model, u64::MAX, 1, None).is_err(),
        "OpenTelemetry's signed integer limit must be surfaced, not silently truncated"
    );
}

impl EvidenceStageRecord {
    fn stage_id_string(&self) -> String {
        self.stage_id.as_uuid_string()
    }
}
