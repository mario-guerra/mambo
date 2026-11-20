//! Conformance tests for the evidence-envelope.v1 typed view (SALSA-2-01).
//!
//! Mirrors the v0 conformance style: the JSON Schema stays the
//! cross-language contract artifact, and these tests continuously compare
//! the parallel Rust v1 types against it. The two schema-inexpressible v1
//! invariants (stage_id uniqueness, producers never approve their own
//! output) are enforced and tested in `crates/evidence`, not here.

use contracts::*;
use jsonschema::Validator;
use serde_json::{Value, json};

const EVIDENCE_SCHEMA_V0: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/evidence-envelope.v0.schema.json"
));
const EVIDENCE_SCHEMA_V1: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/evidence-envelope.v1.schema.json"
));

const EVIDENCE_FIXTURE_V0: &str = include_str!("fixtures/evidence-envelope.valid.json");
const EVIDENCE_FIXTURE_V1: &str = include_str!("fixtures/evidence-envelope-v1.valid.json");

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

fn fixture_value(fixture: &str) -> Value {
    serde_json::from_str(fixture).expect("fixture is JSON")
}

/// The v1 fixture (exercising every new v1 field: request_type, execution
/// stage names, actor, inputs, digest-constrained artifacts, digest_lineage,
/// top-level approvals, pull_request, disposition) round-trips byte-stably
/// through the typed view and validates against the v1 schema.
#[test]
fn v1_fixture_round_trips_byte_stably_and_validates() {
    let typed: EvidenceEnvelopeV1 =
        serde_json::from_str(EVIDENCE_FIXTURE_V1).expect("fixture deserializes into Rust type");
    let first = serde_json::to_vec(&typed).expect("Rust type serializes");
    let value: Value = serde_json::from_slice(&first).expect("serialized type is JSON");
    assert_valid(&validator(EVIDENCE_SCHEMA_V1), &value);
    let typed_again: EvidenceEnvelopeV1 =
        serde_json::from_slice(&first).expect("serialized type deserializes");
    let second = serde_json::to_vec(&typed_again).expect("round-tripped type serializes");
    assert_eq!(first, second);
}

#[test]
fn v1_schema_identity_is_versioned_correctly() {
    let schema = fixture_value(EVIDENCE_SCHEMA_V1);
    assert_eq!(schema["title"], "EvidenceEnvelope");
    assert_eq!(
        schema["properties"]["schema_version"]["const"],
        EVIDENCE_SCHEMA_VERSION_V1
    );
    assert!(
        schema["$id"]
            .as_str()
            .unwrap()
            .ends_with("evidence-envelope.v1.schema.json")
    );
}

/// The v1 stage vocabulary is exactly the ratified 11 names (Amendment 1):
/// the Rust enum, the schema's stageName enum, and the planning subset all
/// agree, and the four dropped v0 names are gone.
#[test]
fn v1_stage_vocabulary_matches_schema_and_ruling() {
    let schema = fixture_value(EVIDENCE_SCHEMA_V1);
    let schema_names: Vec<&str> = schema["$defs"]["stageName"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    let rust_names: Vec<&str> = StageNameV1::ALL.iter().map(|name| name.as_str()).collect();
    assert_eq!(schema_names, rust_names);
    assert_eq!(rust_names.len(), 11);

    let planning_names: Vec<&str> = schema["$defs"]["planningStageName"]["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|name| name.as_str().unwrap())
        .collect();
    let rust_planning: Vec<&str> = StageNameV1::ALL
        .iter()
        .filter(|name| !name.is_execution())
        .map(|name| name.as_str())
        .collect();
    assert_eq!(planning_names, rust_planning);
    assert_eq!(planning_names.len(), 7);

    for dropped in [
        "scaffold",
        "security-review",
        "package-pr",
        "policy-decision",
    ] {
        assert!(!schema_names.contains(&dropped));
        assert!(
            serde_json::from_value::<StageNameV1>(json!(dropped)).is_err(),
            "typed v1 stage name unexpectedly accepts dropped v0 name {dropped}"
        );
    }
    assert!(serde_json::from_value::<StageNameV1>(json!("verify")).is_err());
}

#[test]
fn v1_closed_enums_match_schema() {
    let v = validator(EVIDENCE_SCHEMA_V1);
    // Every v1 stage name is accepted on an execute envelope.
    for &name in StageNameV1::ALL {
        let mut instance = fixture_value(EVIDENCE_FIXTURE_V1);
        instance["stages"][1]["name"] = json!(name);
        assert_valid(&v, &instance);
    }
    for &kind in PerformerKindV1::ALL {
        let mut instance = fixture_value(EVIDENCE_FIXTURE_V1);
        instance["stages"][1]["actor"]["performer"]["kind"] = json!(kind);
        assert_valid(&v, &instance);
    }
    for &request_type in EvidenceRequestTypeV1::ALL {
        let mut instance = fixture_value(EVIDENCE_FIXTURE_V1);
        instance["request_type"] = json!(request_type);
        if request_type == EvidenceRequestTypeV1::Plan {
            // A plan envelope may not carry execution stages or pull_request.
            instance["stages"][1]["name"] = json!(StageNameV1::Critique);
            instance["stages"][2]["name"] = json!(StageNameV1::HappyGate);
            instance["stages"][2]["verdict_kind"] = json!(VerdictKind::GoHold);
            instance["stages"][2]["verdict"] = json!(StageVerdict::Hold);
            instance.as_object_mut().unwrap().remove("pull_request");
        }
        assert_valid(&v, &instance);
    }
    for &ruling in DispositionRulingV1::ALL {
        let mut instance = fixture_value(EVIDENCE_FIXTURE_V1);
        instance["outcome"]["escalation"]["disposition"]["ruling"] = json!(ruling);
        assert_valid(&v, &instance);
    }
}

/// request_type conditionals: execution stage names and pull_request are
/// schema-rejected on a plan envelope and accepted on execute.
#[test]
fn v1_plan_envelope_rejects_execution_scope() {
    let v = validator(EVIDENCE_SCHEMA_V1);
    let execute = fixture_value(EVIDENCE_FIXTURE_V1);
    assert_valid(&v, &execute);

    let mut plan = execute.clone();
    plan["request_type"] = json!(EvidenceRequestTypeV1::Plan);
    // Still carries the `code` stage and pull_request: both violations.
    assert_invalid(&v, &plan);

    // Only the execution stage name, no pull_request: still invalid.
    let mut plan_stage_only = plan.clone();
    plan_stage_only
        .as_object_mut()
        .unwrap()
        .remove("pull_request");
    assert_invalid(&v, &plan_stage_only);

    // Only pull_request, planning stage names: still invalid.
    let mut plan_pr_only = plan.clone();
    plan_pr_only["stages"][1]["name"] = json!(StageNameV1::Architect);
    plan_pr_only["stages"][2]["name"] = json!(StageNameV1::Critique);
    assert_invalid(&v, &plan_pr_only);

    // Neither: a plan envelope with planning stage names is valid.
    let mut plan_clean = plan_pr_only;
    plan_clean.as_object_mut().unwrap().remove("pull_request");
    assert_valid(&v, &plan_clean);
}

#[test]
fn v1_actor_is_required_on_probabilistic_stages() {
    let v = validator(EVIDENCE_SCHEMA_V1);
    let mut missing_actor = fixture_value(EVIDENCE_FIXTURE_V1);
    missing_actor["stages"][1]
        .as_object_mut()
        .unwrap()
        .remove("actor");
    assert_invalid(&v, &missing_actor);

    // Optional on deterministic stages.
    let mut deterministic_actor = fixture_value(EVIDENCE_FIXTURE_V1);
    deterministic_actor["stages"][0]["actor"] = json!({
        "performer": { "kind": PerformerKindV1::Service, "id": "intake" },
        "accountable": "factory/intake"
    });
    assert_valid(&v, &deterministic_actor);
}

#[test]
fn v1_artifacts_and_inputs_are_digest_only() {
    let v = validator(EVIDENCE_SCHEMA_V1);
    let mut free_artifact = fixture_value(EVIDENCE_FIXTURE_V1);
    free_artifact["stages"][1]["artifacts"] = json!(["artifact:review"]);
    assert_invalid(&v, &free_artifact);

    let mut free_input = fixture_value(EVIDENCE_FIXTURE_V1);
    free_input["stages"][1]["inputs"] = json!(["art://abc"]);
    assert_invalid(&v, &free_input);
}

/// v0's decisions.approvals is removed in v1: both the schema and the typed
/// view reject it. The top-level digest-bound approvals[] is its successor.
#[test]
fn v1_rejects_v0_style_decisions_approvals() {
    let mut instance = fixture_value(EVIDENCE_FIXTURE_V1);
    instance["decisions"]["approvals"] = json!([
        { "approver": "mario", "surface": "plan-approval", "at": "2026-11-20T16:15:00Z" }
    ]);
    assert_invalid(&validator(EVIDENCE_SCHEMA_V1), &instance);
    assert!(serde_json::from_value::<EvidenceEnvelopeV1>(instance).is_err());
}

/// Version dispatch is by declared version, never by guessing: the probe
/// reads schema_version from complete envelopes of either version, and the
/// v0 and v1 typed models are distinct (neither decodes the other's
/// documents).
#[test]
fn version_probe_and_typed_models_are_version_distinct() {
    let v0_probe: EvidenceSchemaVersionProbe =
        serde_json::from_str(EVIDENCE_FIXTURE_V0).expect("probe decodes a v0 envelope");
    assert_eq!(v0_probe.schema_version, EVIDENCE_SCHEMA_VERSION);
    let v1_probe: EvidenceSchemaVersionProbe =
        serde_json::from_str(EVIDENCE_FIXTURE_V1).expect("probe decodes a v1 envelope");
    assert_eq!(v1_probe.schema_version, EVIDENCE_SCHEMA_VERSION_V1);

    // A valid v0 document is not a valid v1 document (it violates v1: no
    // request_type), and vice versa (v0 is closed to v1's new fields).
    assert!(serde_json::from_str::<EvidenceEnvelopeV1>(EVIDENCE_FIXTURE_V0).is_err());
    assert!(serde_json::from_str::<EvidenceEnvelope>(EVIDENCE_FIXTURE_V1).is_err());
    assert_invalid(
        &validator(EVIDENCE_SCHEMA_V1),
        &fixture_value(EVIDENCE_FIXTURE_V0),
    );
    assert_invalid(
        &validator(EVIDENCE_SCHEMA_V0),
        &fixture_value(EVIDENCE_FIXTURE_V1),
    );
}

/// The v1 payload, like v0, never carries chain metadata (ADR-0007).
#[test]
fn v1_envelope_rejects_chain_metadata() {
    let mut value = fixture_value(EVIDENCE_FIXTURE_V1);
    value["seq"] = json!(1);
    value["prev_record_hash"] = json!("sha256:previous");
    value["record_hash"] = json!("sha256:current");
    assert_invalid(&validator(EVIDENCE_SCHEMA_V1), &value);
    assert!(serde_json::from_value::<EvidenceEnvelopeV1>(value).is_err());
}

/// pull_request.url is a plain non-empty string on both sides: a non-URI
/// value is schema-valid and decodes; an empty one is schema-invalid.
#[test]
fn v1_pull_request_url_has_no_uri_format() {
    let v = validator(EVIDENCE_SCHEMA_V1);
    let mut plain = fixture_value(EVIDENCE_FIXTURE_V1);
    plain["pull_request"]["url"] = json!("definitely not a URI — plain text with spaces");
    assert_valid(&v, &plain);
    assert!(serde_json::from_value::<EvidenceEnvelopeV1>(plain).is_ok());

    let mut empty = fixture_value(EVIDENCE_FIXTURE_V1);
    empty["pull_request"]["url"] = json!("");
    assert_invalid(&v, &empty);
}
