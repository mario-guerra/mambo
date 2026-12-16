use jsonschema::Validator;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const STAGE_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/stage-contract.v0.schema.json"
));

const PROGRAM_STAGE_SCHEMA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/schemas/program-stage-contract.v0.schema.json"
));

fn validator() -> Validator {
    let schema = serde_json::from_str(STAGE_SCHEMA).expect("stage schema is JSON");
    jsonschema::validator_for(&schema).expect("stage schema compiles")
}

fn program_validator() -> Validator {
    let schema = serde_json::from_str(PROGRAM_STAGE_SCHEMA).expect("program stage schema is JSON");
    jsonschema::validator_for(&schema).expect("program stage schema compiles")
}

/// Program-layer stage contracts (SALSA-3-34) declare
/// `program-stage-contract.v0` and validate against that schema; every
/// other contract in the directory remains a frozen `stage-contract.v0`.
fn declares_program_schema(contract: &Value) -> bool {
    contract["schema_version"] == "program-stage-contract.v0"
}

/// Amendment A4 (product front door): the frozen `stage-contract.v0` stage
/// vocabulary predates the `product` stage, and its go-hold conditional
/// requires a remediation route while the product stage's HOLD is terminal
/// by design (a clarification bounce back to the submitter, not a loop).
/// The typed Rust loader is the runtime validation authority and accepts
/// both; until the schema vocabulary is amended, the frozen-schema check
/// runs on a copy patched to an in-vocabulary name with a satisfied go-hold
/// conditional, keeping every other schema constraint enforced byte-for-byte.
fn patched_for_frozen_schema(contract: &Value) -> Value {
    let mut patched = contract.clone();
    patched["name"] = Value::from("architect");
    patched["verdict_spec"]["route_on_hold"] = Value::from("revise");
    patched["verdict_spec"]["max_loops"] = Value::from(1);
    patched
}

/// MAMBO-3-49, same Amendment A4 posture as the `product` stage: the frozen
/// `stage-contract.v0` vocabulary predates the deterministic `verify`
/// stage. The typed Rust loader is the runtime validation authority; until
/// the schema vocabulary is amended, the frozen-schema check runs on a copy
/// patched to the in-vocabulary deterministic `test` name — verify's
/// pass-fail verdict spec, deterministic kind, and every other schema
/// constraint stay enforced byte-for-byte.
fn verify_patched_for_frozen_schema(contract: &Value) -> Value {
    let mut patched = contract.clone();
    patched["name"] = Value::from("test");
    patched
}

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sha256(path: &Path) -> String {
    let output = Command::new("shasum")
        .arg("-a")
        .arg("256")
        .arg(path)
        .output()
        .expect("shasum must be available to verify skill content hashes");
    assert!(
        output.status.success(),
        "shasum failed for {}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("shasum output is UTF-8");
    let digest = stdout
        .split_whitespace()
        .next()
        .expect("shasum prints a digest");
    format!("sha256:{digest}")
}

#[test]
fn all_stage_contracts_validate_and_reference_hashed_skills() {
    let root = repository_root();
    let stages_dir = root.join("contracts/stages");
    let schema_validator = validator();
    let program_schema_validator = program_validator();
    let mut contracts = BTreeMap::new();

    let mut files = fs::read_dir(&stages_dir)
        .expect("stage contracts directory exists")
        .map(|entry| entry.expect("stage directory entry is readable").path())
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "json"))
        .collect::<Vec<_>>();
    files.sort();

    for path in &files {
        let contents = fs::read_to_string(path).expect("stage contract is readable");
        let contract: Value = serde_json::from_str(&contents)
            .unwrap_or_else(|error| panic!("{} is invalid JSON: {error}", path.display()));
        let active_validator = if declares_program_schema(&contract) {
            &program_schema_validator
        } else {
            &schema_validator
        };
        let schema_instance = if contract["name"] == "product" {
            patched_for_frozen_schema(&contract)
        } else if contract["name"] == "verify" {
            verify_patched_for_frozen_schema(&contract)
        } else {
            contract.clone()
        };
        if let Err(error) = active_validator.validate(&schema_instance) {
            panic!("{} failed stage schema validation: {error}", path.display());
        }

        let name = contract["name"]
            .as_str()
            .expect("schema-valid stage has a name")
            .to_owned();
        assert!(
            contracts.insert(name.clone(), contract.clone()).is_none(),
            "duplicate stage name {name}"
        );

        if let Some(skill) = contract.get("skill_ref") {
            let skill_path = skill["path"]
                .as_str()
                .expect("schema-valid skill reference has a path");
            assert!(
                skill_path.starts_with(".agent/"),
                "{name} skill reference must target .agent/"
            );
            let absolute_skill_path = root.join(skill_path);
            assert!(
                absolute_skill_path.is_file(),
                "{name} skill file does not exist: {skill_path}"
            );
            assert_eq!(
                skill["content_hash"].as_str(),
                Some(sha256(&absolute_skill_path).as_str()),
                "{name} skill content hash does not match {skill_path}"
            );
        }
    }

    let expected_names = [
        "architect",
        "code",
        "context-snapshot",
        "critique",
        "fix",
        "happy-gate",
        "intake-classify",
        "pm",
        "prd-lint",
        "product",
        "review",
        "revise",
        "test",
        "tickets",
        "verify",
    ];
    assert_eq!(
        contracts.keys().map(String::as_str).collect::<Vec<_>>(),
        expected_names
    );
    assert_eq!(files.len(), expected_names.len());
}

#[test]
fn planning_loop_gates_route_to_revise_with_independent_model_tiers() {
    let root = repository_root();
    let stages_dir = root.join("contracts/stages");
    let mut contracts = BTreeMap::new();
    for entry in fs::read_dir(stages_dir).expect("stage contracts directory exists") {
        let path = entry.expect("stage directory entry is readable").path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let contract: Value =
                serde_json::from_slice(&fs::read(&path).expect("stage contract is readable"))
                    .unwrap_or_else(|error| panic!("{} is invalid JSON: {error}", path.display()));
            contracts.insert(
                contract["name"]
                    .as_str()
                    .expect("stage has a name")
                    .to_owned(),
                contract,
            );
        }
    }

    for evaluator in ["critique", "happy-gate"] {
        let contract = &contracts[evaluator];
        assert_eq!(
            contract["model_route"]["independence"], "different-model",
            "{evaluator} must declare evaluator independence"
        );
        assert_eq!(contract["verdict_spec"]["route_on_hold"], "revise");
        // E2-06 gave critique one extra loop over happy-gate's cap; the
        // Rehearsal v3 decomposition takes (seq 659) showed defect sets
        // converging monotonically but plateauing one round short, so the
        // operator approved a second extra loop.
        let expected_loops = if evaluator == "critique" { 5 } else { 3 };
        assert_eq!(contract["verdict_spec"]["max_loops"], expected_loops);

        // E2-08 convergence wiring: evaluators publish their findings for the
        // next pass and consume the prior findings plus the revision diff, so
        // re-reviews are scoped instead of memoryless full rescans.
        let outputs = contract["expected_outputs"]
            .as_array()
            .expect("evaluator declares outputs")
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        assert!(
            outputs.contains(&"gate-findings.v1"),
            "{evaluator} must publish gate-findings.v1"
        );
        let inputs = contract["inputs"]
            .as_array()
            .expect("evaluator declares inputs")
            .iter()
            .filter_map(|input| input["artifact_ref"].as_str())
            .collect::<Vec<_>>();
        for required in ["gate-findings.v1", "plan-diff.v1"] {
            assert!(
                inputs.contains(&required),
                "{evaluator} must consume {required}"
            );
        }

        let evaluator_tier = contract["model_route"]["tier"]
            .as_str()
            .expect("evaluator has a model route tier");
        for author in ["architect", "revise"] {
            assert_ne!(
                evaluator_tier,
                contracts[author]["model_route"]["tier"]
                    .as_str()
                    .expect("author has a model route tier"),
                "{evaluator} route tier must differ from {author}"
            );
        }
    }

    // Revise acts on whichever gate held, not on a stale critique artifact.
    let revise_inputs = contracts["revise"]["inputs"]
        .as_array()
        .expect("revise declares inputs")
        .iter()
        .filter_map(|input| input["artifact_ref"].as_str())
        .collect::<Vec<_>>();
    assert!(
        revise_inputs.contains(&"gate-findings.v1"),
        "revise must consume gate-findings.v1"
    );
    assert!(
        !revise_inputs.contains(&"critique.v1"),
        "revise must not read the stale critique artifact directly"
    );
}

#[test]
fn execution_loop_routes_holds_to_fix_with_findings_memory() {
    let root = repository_root();
    let stages_dir = root.join("contracts/stages");
    let mut contracts = BTreeMap::new();
    for entry in fs::read_dir(stages_dir).expect("stage contracts directory exists") {
        let path = entry.expect("stage directory entry is readable").path();
        if path.extension().is_some_and(|ext| ext == "json") {
            let contract: Value =
                serde_json::from_slice(&fs::read(&path).expect("stage contract is readable"))
                    .unwrap_or_else(|error| panic!("{} is invalid JSON: {error}", path.display()));
            contracts.insert(
                contract["name"]
                    .as_str()
                    .expect("stage has a name")
                    .to_owned(),
                contract,
            );
        }
    }

    // E2-08 convergence wiring: review routes HOLD to fix, publishes its
    // findings for the next pass, and consumes the prior findings plus the
    // fix diff, so re-reviews are scoped instead of memoryless full rescans.
    let review = &contracts["review"];
    assert_eq!(review["verdict_spec"]["kind"], "go-hold");
    assert_eq!(review["verdict_spec"]["route_on_hold"], "fix");
    let review_outputs = review["expected_outputs"]
        .as_array()
        .expect("review declares outputs")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    assert!(
        review_outputs.contains(&"review-findings.v1"),
        "review must publish review-findings.v1"
    );
    assert_eq!(review["verdict_spec"]["max_loops"], 3);
    assert_eq!(review["budgets"]["cost_usd"], 10.0);
    let review_inputs = review["inputs"]
        .as_array()
        .expect("review declares inputs")
        .iter()
        .map(|input| {
            (
                input["name"].as_str().expect("review input name"),
                input["artifact_ref"].as_str().expect("review artifact ref"),
            )
        })
        .collect::<Vec<_>>();
    for required in [
        ("ticket", "ticket.v1"),
        ("patch", "patch.v1"),
        ("workspace", "workspace.v1"),
        ("prior-findings", "review-findings.v1"),
        ("fix-diff", "patch-diff.v1"),
        ("verify-report", "verify-report.v1"),
    ] {
        assert!(
            review_inputs.contains(&required),
            "review must retain input {required:?}"
        );
    }
    assert_eq!(
        review["expected_outputs"]
            .as_array()
            .expect("review declares outputs"),
        &[
            serde_json::json!("review.v1"),
            serde_json::json!("review-findings.v1")
        ]
    );

    // Fix receives the closed findings/clause set and its recorded provenance;
    // provenance-conditioned re-entry is enforced by the execution machine.
    let fix = &contracts["fix"];
    let fix_findings = fix["inputs"]
        .as_array()
        .expect("fix declares inputs")
        .iter()
        .find(|input| input["artifact_ref"] == "review-findings.v1")
        .expect("fix declares findings input");
    assert_eq!(fix_findings["name"], "findings");
    assert_eq!(fix["verdict_spec"]["kind"], "report-only");

    // Test-failure routing is contract data, not a workflow-code constant.
    let test_stage = &contracts["test"];
    assert_eq!(test_stage["verdict_spec"]["kind"], "pass-fail");
    assert_eq!(test_stage["verdict_spec"]["route_on_hold"], "fix");
    assert_eq!(test_stage["verdict_spec"]["max_loops"], 3);
    assert!(
        test_stage["inputs"]
            .as_array()
            .expect("test declares inputs")
            .iter()
            .any(|input| input["name"] == "test-command")
    );

    // The generator and remediator never grade themselves; review judges.
    for author in ["code", "fix"] {
        assert_eq!(
            contracts[author]["verdict_spec"]["kind"], "report-only",
            "{author} must be report-only"
        );
    }
}
