//! Conformance tests for the evidence-envelope.v2 typed view (SALSA-2-14,
//! T3 authorization E2-16).
//!
//! Mirrors the v0/v1 conformance style: the JSON Schema stays the
//! cross-language contract artifact, and these tests continuously compare
//! the parallel Rust v2 types against it. The schema-inexpressible v2
//! invariants (the fail-closed 7-step linkage algorithm and
//! declared-version-only dispatch) are enforced and tested in
//! `crates/evidence` and `crates/salsa-cli`, not here.

use contracts::*;
use jsonschema::Validator;
use serde_json::{Value, json};

const EVIDENCE_SCHEMA_V1: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/evidence-envelope.v1.schema.json"
));
const EVIDENCE_SCHEMA_V2: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/evidence-envelope.v2.schema.json"
));

const EVIDENCE_FIXTURE_V1: &str = include_str!("fixtures/evidence-envelope-v1.valid.json");
const EVIDENCE_FIXTURE_V2: &str = include_str!("fixtures/evidence-envelope-v2.valid.json");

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

/// The v2 fixture (an accepted disposition-resolution record: plan-scoped,
/// empty stages, human-verdict basis, full disposition linkage) round-trips
/// byte-stably through the typed view and validates against the v2 schema.
#[test]
fn v2_fixture_round_trips_byte_stably_and_validates() {
    let typed: EvidenceEnvelopeV2 =
        serde_json::from_str(EVIDENCE_FIXTURE_V2).expect("fixture deserializes into Rust type");
    let first = serde_json::to_vec(&typed).expect("Rust type serializes");
    let value: Value = serde_json::from_slice(&first).expect("serialized type is JSON");
    assert_valid(&validator(EVIDENCE_SCHEMA_V2), &value);
    let typed_again: EvidenceEnvelopeV2 =
        serde_json::from_slice(&first).expect("serialized type deserializes");
    let second = serde_json::to_vec(&typed_again).expect("round-tripped type serializes");
    assert_eq!(first, second);
}

#[test]
fn v2_schema_identity_is_versioned_correctly() {
    let schema = fixture_value(EVIDENCE_SCHEMA_V2);
    assert_eq!(schema["title"], "EvidenceEnvelope");
    assert_eq!(
        schema["properties"]["schema_version"]["const"],
        EVIDENCE_SCHEMA_VERSION_V2
    );
    assert!(
        schema["$id"]
            .as_str()
            .unwrap()
            .ends_with("evidence-envelope.v2.schema.json")
    );
}

/// A rejected disposition-resolution record (no acceptance_basis) is valid
/// on both the schema and the typed sides.
#[test]
fn v2_rejected_resolution_round_trips_and_validates() {
    let mut value = fixture_value(EVIDENCE_FIXTURE_V2);
    value["outcome"]["status"] = json!("rejected");
    value["outcome"]
        .as_object_mut()
        .unwrap()
        .remove("acceptance_basis");
    assert_valid(&validator(EVIDENCE_SCHEMA_V2), &value);
    let typed: EvidenceEnvelopeV2 =
        serde_json::from_value(value).expect("rejected resolution decodes");
    assert_eq!(typed.outcome.status, OutcomeStatus::Rejected);
    assert!(typed.outcome.disposition.is_some());
}

/// The disposition object is schema-rejected on non-resolution statuses and
/// on an accepted outcome whose basis omits the human verdict.
#[test]
fn v2_disposition_conditionals_are_schema_enforced() {
    let v = validator(EVIDENCE_SCHEMA_V2);
    for status in ["pending", "abandoned"] {
        let mut value = fixture_value(EVIDENCE_FIXTURE_V2);
        value["outcome"]["status"] = json!(status);
        value["outcome"]
            .as_object_mut()
            .unwrap()
            .remove("acceptance_basis");
        assert_invalid(&v, &value);
    }

    let mut escalated = fixture_value(EVIDENCE_FIXTURE_V2);
    escalated["outcome"]["status"] = json!("escalated");
    escalated["outcome"]
        .as_object_mut()
        .unwrap()
        .remove("acceptance_basis");
    escalated["outcome"]["escalation"] =
        json!({ "gate": "critique", "iterations": 3, "defects": ["unresolved defect"] });
    assert_invalid(&v, &escalated);

    let mut no_verdict = fixture_value(EVIDENCE_FIXTURE_V2);
    no_verdict["outcome"]["acceptance_basis"] = json!(["ci-green"]);
    assert_invalid(&v, &no_verdict);

    let mut rejected_claiming = fixture_value(EVIDENCE_FIXTURE_V2);
    rejected_claiming["outcome"]["status"] = json!("rejected");
    assert_invalid(&v, &rejected_claiming);
}

/// Version dispatch is by declared version, never by guessing: the probe
/// reads schema_version from a v2 envelope, the v1 typed model rejects a v2
/// document (closed to `disposition`), the v1 schema rejects it too, and
/// the v2 schema rejects a v1 document (version const).
#[test]
fn v2_version_probe_and_typed_models_are_version_distinct() {
    let probe: EvidenceSchemaVersionProbe =
        serde_json::from_str(EVIDENCE_FIXTURE_V2).expect("probe decodes a v2 envelope");
    assert_eq!(probe.schema_version, EVIDENCE_SCHEMA_VERSION_V2);

    assert!(serde_json::from_str::<EvidenceEnvelopeV1>(EVIDENCE_FIXTURE_V2).is_err());
    assert_invalid(
        &validator(EVIDENCE_SCHEMA_V1),
        &fixture_value(EVIDENCE_FIXTURE_V2),
    );
    assert_invalid(
        &validator(EVIDENCE_SCHEMA_V2),
        &fixture_value(EVIDENCE_FIXTURE_V1),
    );
    // A v1 document relabeled v2 decodes as v2 (v2 is additive), and a v2
    // resolution relabeled v1 stays rejected by the v1 schema: v1 is frozen.
    let mut relabeled = fixture_value(EVIDENCE_FIXTURE_V2);
    relabeled["schema_version"] = json!(EVIDENCE_SCHEMA_VERSION_V1);
    assert_invalid(&validator(EVIDENCE_SCHEMA_V1), &relabeled);
}

/// The v2 payload, like v0 and v1, never carries chain metadata (ADR-0007):
/// the linkage names another record's chain coordinates, but the record's
/// own seq/hash stay store columns.
#[test]
fn v2_envelope_rejects_chain_metadata() {
    let mut value = fixture_value(EVIDENCE_FIXTURE_V2);
    value["seq"] = json!(1);
    value["prev_record_hash"] = json!("sha256:previous");
    value["record_hash"] = json!("sha256:current");
    assert_invalid(&validator(EVIDENCE_SCHEMA_V2), &value);
    assert!(serde_json::from_value::<EvidenceEnvelopeV2>(value).is_err());
}

/// Disposition field shapes are enforced on both sides: unknown fields are
/// rejected by the typed view and the schema; malformed digests, seq 0, and
/// malformed record hashes are schema-rejected.
#[test]
fn v2_disposition_field_shapes_are_enforced() {
    let v = validator(EVIDENCE_SCHEMA_V2);

    let mut unknown_field = fixture_value(EVIDENCE_FIXTURE_V2);
    unknown_field["outcome"]["disposition"]["ruling"] = json!("approve");
    assert_invalid(&v, &unknown_field);
    assert!(serde_json::from_value::<EvidenceEnvelopeV2>(unknown_field).is_err());

    let mut bad_digest = fixture_value(EVIDENCE_FIXTURE_V2);
    bad_digest["outcome"]["disposition"]["artifact_digest"] = json!("plan-v2");
    assert_invalid(&v, &bad_digest);

    let mut zero_seq = fixture_value(EVIDENCE_FIXTURE_V2);
    zero_seq["outcome"]["disposition"]["resolves_evidence_seq"] = json!(0);
    assert_invalid(&v, &zero_seq);

    let mut prefixed_hash = fixture_value(EVIDENCE_FIXTURE_V2);
    prefixed_hash["outcome"]["disposition"]["resolves_record_hash"] =
        json!(format!("sha256:{}", "d".repeat(64)));
    assert_invalid(&v, &prefixed_hash);
}
