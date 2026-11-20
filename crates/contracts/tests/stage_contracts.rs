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

fn validator() -> Validator {
    let schema = serde_json::from_str(STAGE_SCHEMA).expect("stage schema is JSON");
    jsonschema::validator_for(&schema).expect("stage schema compiles")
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
        if let Err(error) = schema_validator.validate(&contract) {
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
        "context-snapshot",
        "critique",
        "happy-gate",
        "intake-classify",
        "revise",
        "tickets",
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
        // E2-06: critique gets one extra loop; happy-gate keeps the original cap.
        let expected_loops = if evaluator == "critique" { 4 } else { 3 };
        assert_eq!(contract["verdict_spec"]["max_loops"], expected_loops);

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
}
