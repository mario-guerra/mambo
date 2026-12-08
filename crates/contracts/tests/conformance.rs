use contracts::*;
use jsonschema::Validator;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

const REQUEST_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/request-envelope.v0.schema.json"
));
const STAGE_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/stage-contract.v0.schema.json"
));
const EVIDENCE_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/evidence-envelope.v0.schema.json"
));

const REQUEST_FIXTURE: &str = include_str!("fixtures/request-envelope.valid.json");
const STAGE_FIXTURE: &str = include_str!("fixtures/stage-contract.valid.json");
const EVIDENCE_FIXTURE: &str = include_str!("fixtures/evidence-envelope.valid.json");

fn validator(schema: &str) -> Validator {
    let schema = serde_json::from_str(schema).expect("schema is JSON");
    jsonschema::validator_for(&schema).expect("schema compiles")
}

fn assert_valid(validator: &Validator, instance: &Value) {
    if let Err(error) = validator.validate(instance) {
        panic!("instance failed schema validation: {error}\n{instance:#}");
    }
}

fn assert_invalid(validator: &Validator, instance: &Value) {
    assert!(
        !validator.is_valid(instance),
        "instance unexpectedly passed schema validation:\n{instance:#}"
    );
}

fn round_trip<T>(fixture: &str, schema: &str)
where
    T: DeserializeOwned + Serialize,
{
    let typed: T = serde_json::from_str(fixture).expect("fixture deserializes into Rust type");
    let first = serde_json::to_vec(&typed).expect("Rust type serializes");
    let value = serde_json::from_slice(&first).expect("serialized type is JSON");
    assert_valid(&validator(schema), &value);
    let typed_again: T = serde_json::from_slice(&first).expect("serialized type deserializes");
    let second = serde_json::to_vec(&typed_again).expect("round-tripped type serializes");
    assert_eq!(first, second);
}

fn fixture_value(fixture: &str) -> Value {
    serde_json::from_str(fixture).expect("fixture is JSON")
}

fn assert_enum_variants<T>(
    validator: &Validator,
    fixture: &str,
    variants: &[T],
    mut apply: impl FnMut(&mut Value, T),
) where
    T: Copy,
{
    for &variant in variants {
        let mut instance = fixture_value(fixture);
        apply(&mut instance, variant);
        assert_valid(validator, &instance);
    }
}

/// Amendment A4 (product front door): `StageName::Product` is newer than the
/// frozen v0 stage vocabulary, which cannot be edited in place. The typed
/// Rust loader is the runtime validation authority and carries the name; the
/// frozen schemas gain it in a future vocabulary amendment. Until then the
/// schema-conformance sweeps run over the frozen vocabulary subset.
/// `StageName::Verify` (MAMBO-3-49, deterministic verify stage) holds the
/// same posture.
fn frozen_vocabulary_stage_names() -> Vec<StageName> {
    StageName::ALL
        .iter()
        .copied()
        .filter(|name| !matches!(name, StageName::Product | StageName::Verify))
        .collect()
}

#[test]
fn valid_fixtures_round_trip_byte_stably() {
    round_trip::<RequestEnvelope>(REQUEST_FIXTURE, REQUEST_SCHEMA);
    round_trip::<StageContract>(STAGE_FIXTURE, STAGE_SCHEMA);
    round_trip::<EvidenceEnvelope>(EVIDENCE_FIXTURE, EVIDENCE_SCHEMA);
}

#[test]
fn schema_version_constants_match_canonical_schemas() {
    for (raw, title, version, file_name) in [
        (
            REQUEST_SCHEMA,
            "RequestEnvelope",
            REQUEST_SCHEMA_VERSION,
            "request-envelope.v0.schema.json",
        ),
        (
            STAGE_SCHEMA,
            "StageContract",
            STAGE_SCHEMA_VERSION,
            "stage-contract.v0.schema.json",
        ),
        (
            EVIDENCE_SCHEMA,
            "EvidenceEnvelope",
            EVIDENCE_SCHEMA_VERSION,
            "evidence-envelope.v0.schema.json",
        ),
    ] {
        let schema = fixture_value(raw);
        assert_eq!(schema["title"], title);
        assert_eq!(schema["properties"]["schema_version"]["const"], version);
        assert!(schema["$id"].as_str().unwrap().ends_with(file_name));
    }
}

#[test]
fn request_closed_enums_match_schema() {
    let v = validator(REQUEST_SCHEMA);
    assert_enum_variants(&v, REQUEST_FIXTURE, RequestType::ALL, |j, x| {
        j["type"] = json!(x)
    });
    assert_enum_variants(&v, REQUEST_FIXTURE, RequesterKind::ALL, |j, x| {
        j["requester"]["kind"] = json!(x)
    });
    assert_enum_variants(&v, REQUEST_FIXTURE, RiskTier::ALL, |j, x| {
        j["risk"]["tier"] = json!(x)
    });
    assert_enum_variants(&v, REQUEST_FIXTURE, Reversibility::ALL, |j, x| {
        j["risk"]["reversibility"] = json!(x)
    });
    assert_enum_variants(&v, REQUEST_FIXTURE, ExecutionPlane::ALL, |j, x| {
        j["execution_profile"]["plane_requirements"][0] = json!(x)
    });
    assert_enum_variants(&v, REQUEST_FIXTURE, EvidenceProfile::ALL, |j, x| {
        j["evidence_profile"] = json!(x)
    });
    assert_enum_variants(&v, REQUEST_FIXTURE, RolloutProfile::ALL, |j, x| {
        j["rollout_profile"] = json!(x)
    });
}

#[test]
fn stage_closed_enums_match_schema() {
    let v = validator(STAGE_SCHEMA);
    assert_enum_variants(
        &v,
        STAGE_FIXTURE,
        &frozen_vocabulary_stage_names(),
        |j, x| j["name"] = json!(x),
    );
    assert_enum_variants(&v, STAGE_FIXTURE, StageKind::ALL, |j, x| {
        j["kind"] = json!(x);
        if x == StageKind::Deterministic {
            j.as_object_mut().unwrap().remove("skill_ref");
            j.as_object_mut().unwrap().remove("model_route");
            j.as_object_mut().unwrap().remove("tool_allowlist");
            j["retry"]["max_format_repairs"] = json!(0);
            j["name"] = json!(StageName::Code);
        }
    });
    assert_enum_variants(&v, STAGE_FIXTURE, ModelTier::ALL, |j, x| {
        j["model_route"]["tier"] = json!(x)
    });
    assert_enum_variants(&v, STAGE_FIXTURE, Independence::ALL, |j, x| {
        j["name"] = json!(StageName::Architect);
        j["model_route"]["independence"] = json!(x)
    });
    assert_enum_variants(&v, STAGE_FIXTURE, VerdictKind::ALL, |j, x| {
        j["verdict_spec"]["kind"] = json!(x);
        if x == VerdictKind::GoHold {
            j["verdict_spec"]["route_on_hold"] = json!(StageName::Fix);
            j["verdict_spec"]["max_loops"] = json!(2);
        }
    });
    assert_enum_variants(&v, STAGE_FIXTURE, RetryClass::ALL, |j, x| {
        j["retry"]["class"] = json!(x)
    });
    assert_enum_variants(&v, STAGE_FIXTURE, ExecutionPlane::ALL, |j, x| {
        j["execution_plane"] = json!(x)
    });
}

#[test]
fn evidence_closed_enums_match_schema() {
    let v = validator(EVIDENCE_SCHEMA);
    assert_enum_variants(
        &v,
        EVIDENCE_FIXTURE,
        &frozen_vocabulary_stage_names(),
        |j, x| j["stages"][1]["name"] = json!(x),
    );
    assert_enum_variants(&v, EVIDENCE_FIXTURE, StageKind::ALL, |j, x| {
        j["stages"][1]["kind"] = json!(x);
        if x == StageKind::Deterministic {
            j["stages"][1]
                .as_object_mut()
                .unwrap()
                .remove("model_invocations");
        }
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, VerdictKind::ALL, |j, x| {
        j["stages"][1]["verdict_kind"] = json!(x);
        j["stages"][1]["verdict"] = json!(match x {
            VerdictKind::PassFail => StageVerdict::Pass,
            VerdictKind::GoHold => StageVerdict::Go,
            VerdictKind::ReportOnly => StageVerdict::Report,
        });
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, StageVerdict::ALL, |j, x| {
        j["stages"][1]["verdict"] = json!(x);
        j["stages"][1]["verdict_kind"] = json!(match x {
            StageVerdict::Pass | StageVerdict::Fail => VerdictKind::PassFail,
            StageVerdict::Go | StageVerdict::Hold => VerdictKind::GoHold,
            StageVerdict::Report => VerdictKind::ReportOnly,
        });
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, PreInvocationFailure::ALL, |j, x| {
        j["stages"][1]["pre_invocation_failure"] = json!(x);
        j["stages"][1]["verdict"] = json!(StageVerdict::Fail);
        j["stages"][1]
            .as_object_mut()
            .unwrap()
            .remove("model_invocations");
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, Accounting::ALL, |j, x| {
        let invocation = &mut j["stages"][1]["model_invocations"][0];
        invocation["accounting"] = json!(x);
        if x == Accounting::SubscriptionImputed {
            invocation.as_object_mut().unwrap().remove("cost_usd");
            invocation["imputation_method"] = json!("flat-rate allocation");
        }
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, CompensationResult::ALL, |j, x| {
        j["compensations"][0]["result"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, CheckResultValue::ALL, |j, x| {
        j["checks"]["deterministic"][0]["result"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, RiskTier::ALL, |j, x| {
        j["policy"]["risk_tier"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, PolicyDecisionValue::ALL, |j, x| {
        j["policy"]["decisions"][0]["decision"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, ExceptionKind::ALL, |j, x| {
        j["policy"]["exceptions"] = json!([{
            "kind": x,
            "detail": "recorded exception",
            "at": "2026-11-17T16:04:00Z"
        }])
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, ApprovalSurface::ALL, |j, x| {
        j["decisions"]["approvals"][0]["surface"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, SamplingVerdict::ALL, |j, x| {
        j["decisions"]["sampling"]["verdict"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, ReleaseStrategy::ALL, |j, x| {
        j["release"]["strategy"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, RollbackStatus::ALL, |j, x| {
        j["release"]["rollback_status"] = json!(x)
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, OutcomeStatus::ALL, |j, x| {
        j["outcome"]["status"] = json!(x);
        if x == OutcomeStatus::Escalated {
            j["outcome"]["escalation"] = json!({
                "gate": "critique",
                "iterations": 3,
                "defects": ["plan omits rollback for the schema migration"]
            });
        }
    });
    assert_enum_variants(&v, EVIDENCE_FIXTURE, AcceptanceBasis::ALL, |j, x| {
        j["outcome"]["acceptance_basis"] = json!([x])
    });
}

#[test]
fn probabilistic_stage_requires_invocation_without_pre_invocation_failure() {
    let mut envelope: EvidenceEnvelope = serde_json::from_str(EVIDENCE_FIXTURE).unwrap();
    envelope.stages[1].model_invocations = None;
    let instance = serde_json::to_value(envelope).unwrap();
    assert_invalid(&validator(EVIDENCE_SCHEMA), &instance);
}

#[test]
fn pre_invocation_failure_requires_failing_verdict_and_zero_repairs() {
    let v = validator(EVIDENCE_SCHEMA);
    let mut refused: EvidenceEnvelope = serde_json::from_str(EVIDENCE_FIXTURE).unwrap();
    let stage = &mut refused.stages[1];
    stage.pre_invocation_failure = Some(PreInvocationFailure::DispatchTimeout);
    stage.model_invocations = None;
    stage.verdict = StageVerdict::Fail;
    stage.format_repairs = Some(0);
    assert_valid(&v, &serde_json::to_value(&refused).unwrap());

    let mut passing = refused.clone();
    passing.stages[1].verdict = StageVerdict::Pass;
    assert_invalid(&v, &serde_json::to_value(passing).unwrap());

    let mut repaired = refused;
    repaired.stages[1].format_repairs = Some(1);
    assert_invalid(&v, &serde_json::to_value(repaired).unwrap());
}

#[test]
fn budget_overshoot_requires_matching_exception() {
    let v = validator(EVIDENCE_SCHEMA);
    let mut envelope: EvidenceEnvelope = serde_json::from_str(EVIDENCE_FIXTURE).unwrap();
    envelope.economics.budget_utilization = 1.1;
    assert_invalid(&v, &serde_json::to_value(&envelope).unwrap());

    envelope.policy.exceptions = Some(vec![PolicyException {
        kind: ExceptionKind::BudgetOvershoot,
        detail: "post-hoc reconciliation".to_owned(),
        at: envelope.stages[1].ended_at,
    }]);
    assert_valid(&v, &serde_json::to_value(envelope).unwrap());
}

#[test]
fn deterministic_stage_forbids_model_invocations() {
    let mut envelope: EvidenceEnvelope = serde_json::from_str(EVIDENCE_FIXTURE).unwrap();
    envelope.stages[1].kind = StageKind::Deterministic;
    let instance = serde_json::to_value(envelope).unwrap();
    assert_invalid(&validator(EVIDENCE_SCHEMA), &instance);
}

#[test]
fn stage_contract_deterministic_kind_forbids_format_repairs() {
    let mut contract: StageContract = serde_json::from_str(STAGE_FIXTURE).unwrap();
    contract.kind = StageKind::Deterministic;
    contract.name = StageName::Code;
    contract.skill_ref = None;
    contract.model_route = None;
    contract.tool_allowlist = None;
    let instance = serde_json::to_value(contract).unwrap();
    assert_invalid(&validator(STAGE_SCHEMA), &instance);
}

#[test]
fn envelope_types_reject_chain_metadata() {
    for fixture in [REQUEST_FIXTURE, EVIDENCE_FIXTURE] {
        let mut value = fixture_value(fixture);
        value["seq"] = json!(1);
        value["prev_record_hash"] = json!("sha256:previous");
        value["record_hash"] = json!("sha256:current");
        if value["schema_version"] == REQUEST_SCHEMA_VERSION {
            assert!(serde_json::from_value::<RequestEnvelope>(value).is_err());
        } else {
            assert!(serde_json::from_value::<EvidenceEnvelope>(value).is_err());
        }
    }
}
