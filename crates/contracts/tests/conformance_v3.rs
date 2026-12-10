//! Conformance tests for the evidence-envelope.v3 typed view (MAMBO-8-03,
//! T3 authorization: `contracts/schemas/` gains exactly one new file and
//! `contracts/tests/` its conformance suite; v0/v1/v2 stay frozen).
//!
//! v3 is v2 plus exactly one authorized addition —
//! `outcome.disposition.summary`, the one line in which the author of a
//! ruling states WHY. The suite holds both sides of that contract: the
//! JSON Schema (the cross-language artifact) and the parallel Rust types,
//! plus the semantic floor the schema cannot express — a "summary" that
//! only repeats the ruling word states no reason at all.

use contracts::*;
use jsonschema::Validator;
use serde_json::{Value, json};

const EVIDENCE_SCHEMA_V2: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/evidence-envelope.v2.schema.json"
));
const EVIDENCE_SCHEMA_V3: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/evidence-envelope.v3.schema.json"
));

const EVIDENCE_FIXTURE_V2: &str = include_str!("fixtures/evidence-envelope-v2.valid.json");
const EVIDENCE_FIXTURE_V3: &str = include_str!("fixtures/evidence-envelope-v3.valid.json");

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

/// AC1 — a valid v3 disposition: it round-trips byte-stably through the
/// typed view, validates against the v3 schema, and its summary survives
/// the trip verbatim.
#[test]
fn v3_fixture_round_trips_byte_stably_and_validates() {
    let typed: EvidenceEnvelopeV3 =
        serde_json::from_str(EVIDENCE_FIXTURE_V3).expect("fixture deserializes into Rust type");
    let summary = typed
        .outcome
        .disposition
        .as_ref()
        .and_then(|disposition| disposition.summary.as_deref())
        .expect("a v3 disposition carries its summary");
    assert_eq!(
        summary,
        "the plan scopes the audit the ticket asked for and stays inside its budget"
    );
    validate_disposition_summary(summary).expect("the fixture summary states a reason");

    let first = serde_json::to_vec(&typed).expect("Rust type serializes");
    let value: Value = serde_json::from_slice(&first).expect("serialized type is JSON");
    assert_valid(&validator(EVIDENCE_SCHEMA_V3), &value);
    let typed_again: EvidenceEnvelopeV3 =
        serde_json::from_slice(&first).expect("serialized type deserializes");
    let second = serde_json::to_vec(&typed_again).expect("round-tripped type serializes");
    assert_eq!(first, second);
}

/// The new schema identifies itself as v3 and nothing else.
#[test]
fn v3_schema_identity_is_versioned_correctly() {
    let schema = fixture_value(EVIDENCE_SCHEMA_V3);
    assert_eq!(schema["title"], "EvidenceEnvelope");
    assert_eq!(
        schema["properties"]["schema_version"]["const"],
        EVIDENCE_SCHEMA_VERSION_V3
    );
    assert!(
        schema["$id"]
            .as_str()
            .unwrap()
            .ends_with("evidence-envelope.v3.schema.json")
    );
}

/// v3 is v2 plus EXACTLY ONE addition. The two documents are compared
/// structurally: once the v2 copy is given the new `summary` property, the
/// v3 identity (`$id`, version const) and the prose that explains the
/// addition, the two schemas must be identical — no other shape moved.
#[test]
fn v3_adds_exactly_one_field_to_v2() {
    let mut v2 = fixture_value(EVIDENCE_SCHEMA_V2);
    let v3 = fixture_value(EVIDENCE_SCHEMA_V3);

    let v3_disposition = v3["properties"]["outcome"]["properties"]["disposition"].clone();
    let disposition = &mut v2["properties"]["outcome"]["properties"]["disposition"];
    disposition["properties"]["summary"] = v3_disposition["properties"]["summary"].clone();
    disposition["required"]
        .as_array_mut()
        .expect("the v2 disposition states its required fields")
        .push(json!("summary"));
    disposition["description"] = v3_disposition["description"].clone();
    v2["$id"] = v3["$id"].clone();
    v2["description"] = v3["description"].clone();
    v2["properties"]["schema_version"]["const"] =
        v3["properties"]["schema_version"]["const"].clone();

    assert_eq!(
        v2, v3,
        "v3 must be v2 plus the single authorized disposition-summary addition"
    );
    // The addition really is the only new field anywhere in the document.
    assert_eq!(
        fixture_value(EVIDENCE_SCHEMA_V3)
            .to_string()
            .matches("\"summary\"")
            .count()
            - fixture_value(EVIDENCE_SCHEMA_V2)
                .to_string()
                .matches("\"summary\"")
                .count(),
        2,
        "summary appears exactly twice more in v3: as a property and as a requirement"
    );
}

/// AC1 — a v3 disposition that states no reason is refused by the schema
/// and by the coded validator alike.
#[test]
fn v3_disposition_without_a_summary_is_refused() {
    let mut value = fixture_value(EVIDENCE_FIXTURE_V3);
    value["outcome"]["disposition"]
        .as_object_mut()
        .unwrap()
        .remove("summary");
    assert_invalid(&validator(EVIDENCE_SCHEMA_V3), &value);

    // The typed view decodes it (the field is `Option`), which is exactly
    // why the declared version decides legality: a v3 record without a
    // summary is refused by the contract, not by the parser.
    let typed: EvidenceEnvelopeV3 =
        serde_json::from_value(value).expect("the typed view tolerates the absent field");
    assert!(
        typed
            .outcome
            .disposition
            .expect("disposition")
            .summary
            .is_none()
    );
}

/// AC1 — multi-line, oversized, blank and bare-ruling summaries are all
/// refused. The first three fail on shape; the last fails on honesty: a
/// line that only repeats the ruling word has stated no reason.
#[test]
fn v3_summary_shape_and_honesty_floors_are_enforced() {
    let schema = validator(EVIDENCE_SCHEMA_V3);
    let oversized = "x".repeat(DISPOSITION_SUMMARY_MAX_CHARS + 1);
    for refused in [
        "rejected: the probe writes on a read path\nand the batch is unbounded",
        "rejected: the probe writes on a read path\r\nand the batch is unbounded",
        oversized.as_str(),
        "",
        "   ",
        "reject",
        "Reject",
        "rejected.",
        "Decision: reject",
        "disposition: accepted",
    ] {
        let mut value = fixture_value(EVIDENCE_FIXTURE_V3);
        value["outcome"]["disposition"]["summary"] = json!(refused);
        // Every refusal states a reason of its own — the author is told
        // what to do, never just "invalid".
        let error = validate_disposition_summary(refused)
            .expect_err(&format!("`{refused}` must be refused"));
        assert!(
            error.len() > 40 && error.contains("summary"),
            "the refusal must be actionable: {error}"
        );
        // The schema catches everything except the semantic floor, which
        // is prose the schema cannot judge.
        let bare_ruling = !refused.trim().is_empty()
            && refused.chars().count() <= DISPOSITION_SUMMARY_MAX_CHARS
            && !refused.contains('\n')
            && !refused.contains('\r');
        if !bare_ruling {
            assert_invalid(&schema, &value);
        }
    }

    // A real reason passes both floors — including one that merely
    // mentions the ruling word alongside its reason.
    for accepted in [
        "the probe writes on a read path and the batch size is unbounded",
        "rejected because the probe writes on a read path",
        "x".repeat(DISPOSITION_SUMMARY_MAX_CHARS).as_str(),
    ] {
        validate_disposition_summary(accepted)
            .unwrap_or_else(|error| panic!("`{accepted}` states a reason: {error}"));
        let mut value = fixture_value(EVIDENCE_FIXTURE_V3);
        value["outcome"]["disposition"]["summary"] = json!(accepted);
        assert_valid(&schema, &value);
    }
}

/// AC1 — a v2 envelope carrying a summary is refused: the field exists
/// only on v3, and v2 is frozen with `additionalProperties: false`.
#[test]
fn v2_carrying_a_summary_is_refused() {
    let mut value = fixture_value(EVIDENCE_FIXTURE_V2);
    value["outcome"]["disposition"]["summary"] = json!("the plan matches the ticket");
    assert_invalid(&validator(EVIDENCE_SCHEMA_V2), &value);
    // The v3 schema refuses it too — on the declared version, which is
    // still v2. Dispatch is never by shape.
    assert_invalid(&validator(EVIDENCE_SCHEMA_V3), &value);
}

/// AC1 — historical v2 dispositions stay readable: the frozen v2 fixture
/// still validates against the frozen v2 schema and still decodes through
/// the shared typed view with no summary at all.
#[test]
fn historical_v2_dispositions_stay_readable() {
    let value = fixture_value(EVIDENCE_FIXTURE_V2);
    assert_valid(&validator(EVIDENCE_SCHEMA_V2), &value);
    let typed: EvidenceEnvelopeV2 =
        serde_json::from_value(value).expect("a historical v2 record still decodes");
    assert_eq!(typed.schema_version, EVIDENCE_SCHEMA_VERSION_V2);
    assert!(
        typed
            .outcome
            .disposition
            .expect("the historical record carries its disposition")
            .summary
            .is_none(),
        "a pre-v3 record states no reason, and none is ever invented for it"
    );
    // And the v3 schema does not accept it: a record is read as what it
    // declares itself to be.
    assert_invalid(
        &validator(EVIDENCE_SCHEMA_V3),
        &fixture_value(EVIDENCE_FIXTURE_V2),
    );
}

/// Version dispatch stays declared-only. A v3 document relabeled v2 is
/// refused by the v2 schema (the summary is an unknown field there), and
/// the v2 fixture relabeled v3 is refused for the summary it lacks.
#[test]
fn v3_version_dispatch_is_declared_never_inferred() {
    let probe: EvidenceSchemaVersionProbe =
        serde_json::from_str(EVIDENCE_FIXTURE_V3).expect("probe decodes a v3 envelope");
    assert_eq!(probe.schema_version, EVIDENCE_SCHEMA_VERSION_V3);
    assert!(declares_v2_shape(&probe.schema_version));

    let mut relabeled_v2 = fixture_value(EVIDENCE_FIXTURE_V3);
    relabeled_v2["schema_version"] = json!(EVIDENCE_SCHEMA_VERSION_V2);
    assert_invalid(&validator(EVIDENCE_SCHEMA_V2), &relabeled_v2);

    let mut relabeled_v3 = fixture_value(EVIDENCE_FIXTURE_V2);
    relabeled_v3["schema_version"] = json!(EVIDENCE_SCHEMA_VERSION_V3);
    assert_invalid(&validator(EVIDENCE_SCHEMA_V3), &relabeled_v3);
}

/// The v3 payload, like every version before it, never carries chain
/// metadata (ADR-0007): the record's own seq/hash stay store columns.
#[test]
fn v3_envelope_rejects_chain_metadata() {
    let mut value = fixture_value(EVIDENCE_FIXTURE_V3);
    value["seq"] = json!(1);
    value["prev_record_hash"] = json!("sha256:previous");
    value["record_hash"] = json!("sha256:current");
    assert_invalid(&validator(EVIDENCE_SCHEMA_V3), &value);
    assert!(serde_json::from_value::<EvidenceEnvelopeV3>(value).is_err());
}
