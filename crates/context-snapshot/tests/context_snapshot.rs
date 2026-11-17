use chrono::DateTime;
use context_snapshot::{
    MAP_EXCEEDS_CONTEXT_BUDGET, SnapshotError, generate_repomap, run_context_snapshot_stage,
};
use contracts::{StageContract, StageRecord, StageVerdict};
use jsonschema::Validator;
use serde_json::{Value, json};
use stage_runner::{RunReport, RunnerConfig, StageEmitter, sha256_artifact_ref};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const FIXED_TIME: &str = "2026-11-17T00:00:00Z";
const EVIDENCE_SCHEMA: &str =
    include_str!("../../../contracts/schemas/evidence-envelope.v0.schema.json");
const CONTEXT_CONTRACT: &str = include_str!("../../../contracts/stages/context-snapshot.v0.json");
const EXPECTED_MAP: &[u8] = include_bytes!("fixtures/expected-repomap.json");

fn fixture_repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/repo")
}

#[test]
fn fixture_matches_golden_map_and_covers_module_items() {
    let artifact = generate_repomap(&fixture_repo(), usize::MAX).expect("fixture maps");
    assert_eq!(artifact.bytes, EXPECTED_MAP);
    assert_eq!(artifact.total_size_bytes, artifact.bytes.len());
    assert_eq!(artifact.artifact_ref, sha256_artifact_ref(&artifact.bytes));

    let map: Value = serde_json::from_slice(&artifact.bytes).expect("map is JSON");
    let items = map["files"]
        .as_array()
        .expect("files")
        .iter()
        .find(|file| file["path"] == "src/lib.rs")
        .expect("Rust fixture")
        .get("items")
        .and_then(Value::as_array)
        .expect("items");
    for (name, kind) in [
        ("LIMIT", "const"),
        ("GLOBAL", "static"),
        ("value", "method"),
        ("top_level", "function"),
        ("announce!", "statement"),
    ] {
        assert!(
            items
                .iter()
                .any(|item| item["name"] == name && item["kind"] == kind),
            "missing {kind} {name}"
        );
    }
}

#[test]
fn repeated_runs_are_byte_identical() {
    let first = generate_repomap(&fixture_repo(), usize::MAX).expect("first run");
    let second = generate_repomap(&fixture_repo(), usize::MAX).expect("second run");
    assert_eq!(first.bytes, second.bytes);
    assert_eq!(first.artifact_ref, second.artifact_ref);
}

#[test]
fn unknown_language_is_accounted_for() {
    let artifact = generate_repomap(&fixture_repo(), usize::MAX).expect("fixture maps");
    let map: Value = serde_json::from_slice(&artifact.bytes).expect("map is JSON");
    assert_eq!(map["files"].as_array().expect("files").len(), 2);
    assert_eq!(map["skipped_files"].as_array().expect("skips").len(), 1);
    assert_eq!(map["skipped_files"][0]["path"], "data.unknown");
    assert_eq!(map["skipped_files"][0]["size_bytes"], 3);
}

#[test]
fn git_metadata_directory_and_pointer_do_not_affect_artifact() {
    let temporary = TestDirectory::new();
    let checkout = temporary.path().join("checkout");
    fs::create_dir(&checkout).expect("checkout directory");
    fs::write(checkout.join("main.rs"), "pub fn stable() {}\n").expect("source file");
    let baseline = generate_repomap(&checkout, usize::MAX).expect("baseline map");

    fs::create_dir_all(checkout.join(".git/objects")).expect("git metadata directory");
    fs::write(checkout.join(".git/objects/dummy"), "changing git state")
        .expect("git metadata file");
    let with_directory = generate_repomap(&checkout, usize::MAX).expect("directory map");
    assert_eq!(with_directory.bytes, baseline.bytes);
    assert_no_git_entries(&with_directory.bytes);

    fs::remove_dir_all(checkout.join(".git")).expect("remove metadata directory");
    fs::write(
        checkout.join(".git"),
        "gitdir: ../external-worktree-metadata\n",
    )
    .expect("git pointer file");
    let with_pointer = generate_repomap(&checkout, usize::MAX).expect("pointer map");
    assert_eq!(with_pointer.bytes, baseline.bytes);
    assert_no_git_entries(&with_pointer.bytes);
}

fn assert_no_git_entries(bytes: &[u8]) {
    let map: Value = serde_json::from_slice(bytes).expect("map is JSON");
    for section in ["files", "skipped_files"] {
        assert!(
            map[section]
                .as_array()
                .expect("map section")
                .iter()
                .all(|entry| !entry["path"]
                    .as_str()
                    .expect("entry path")
                    .split('/')
                    .any(|component| component == ".git")),
            "{section} contains Git metadata"
        );
    }
}

#[test]
fn oversized_map_fails_with_named_substantive_defect() {
    let error = generate_repomap(&fixture_repo(), 1).expect_err("one byte cannot fit map");
    assert_eq!(error.defect(), Some(MAP_EXCEEDS_CONTEXT_BUDGET));
    assert!(matches!(
        error,
        SnapshotError::MapExceedsContextBudget {
            budget_bytes: 1,
            ..
        }
    ));

    let temporary = TestDirectory::new();
    let artifact_root = temporary.path().join("artifacts");
    fs::create_dir(&artifact_root).expect("artifact root");
    let request_ref = sha256_artifact_ref(b"{}");
    fs::write(
        artifact_root.join(request_ref.trim_start_matches("sha256:")),
        b"{}",
    )
    .expect("request artifact");
    let mut contract_json: Value = serde_json::from_str(CONTEXT_CONTRACT).expect("contract JSON");
    contract_json["inputs"][0]["artifact_ref"] = json!(request_ref);
    let contract = serde_json::from_value(contract_json).expect("typed contract");
    let config = RunnerConfig {
        artifact_root,
        repository_root: fixture_repo(),
    };
    let mut emitter = RecordingEmitter::default();
    let error = run_context_snapshot_stage(&config, &contract, &fixture_repo(), 1, &mut emitter)
        .expect_err("stage must reject oversized map");
    assert_eq!(error.defect(), Some(MAP_EXCEEDS_CONTEXT_BUDGET));
    let report = emitter.report.expect("failure stage-end emitted");
    assert_eq!(report.verdict, StageVerdict::Fail);
    assert_eq!(
        report.taxonomy,
        Some(stage_runner::FailureTaxonomy::Substantive)
    );
}

#[test]
fn repository_run_emits_schema_valid_deterministic_stage_record() {
    let temporary = TestDirectory::new();
    let artifact_root = temporary.path().join("artifacts");
    fs::create_dir(&artifact_root).expect("artifact root");
    let request = b"{}";
    let request_ref = sha256_artifact_ref(request);
    fs::write(
        artifact_root.join(request_ref.trim_start_matches("sha256:")),
        request,
    )
    .expect("request artifact");

    let mut contract_json: Value = serde_json::from_str(CONTEXT_CONTRACT).expect("contract JSON");
    contract_json["inputs"][0]["artifact_ref"] = json!(request_ref);
    let contract: StageContract =
        serde_json::from_value(contract_json).expect("typed deterministic contract");
    let repository = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repository root")
        .to_path_buf();
    let config = RunnerConfig {
        artifact_root: artifact_root.clone(),
        repository_root: repository.clone(),
    };
    let mut emitter = RecordingEmitter::default();
    let artifact = run_context_snapshot_stage(
        &config,
        &contract,
        &repository,
        16 * 1024 * 1024,
        &mut emitter,
    )
    .expect("repository stage succeeds");

    let report = emitter.report.expect("stage-end emitted");
    assert_eq!(report.verdict, StageVerdict::Pass);
    assert_eq!(report.attempts, 1);
    assert_eq!(report.format_repairs, 0);
    assert_eq!(report.taxonomy, None);
    assert!(
        artifact_root
            .join(artifact.artifact_ref.trim_start_matches("sha256:"))
            .is_file(),
        "content-addressed output is stored"
    );

    let fixed_time = DateTime::parse_from_rfc3339(FIXED_TIME).expect("fixed timestamp");
    assert_eq!(fixed_time.to_rfc3339(), "2026-11-17T00:00:00+00:00");
    let stage_record = json!({
        "stage_id": "01900000-0000-7000-8000-000000000002",
        "name": "context-snapshot",
        "kind": "deterministic",
        "verdict_kind": "pass-fail",
        "verdict": "pass",
        "started_at": FIXED_TIME,
        "ended_at": FIXED_TIME,
        "attempts": report.attempts,
        "format_repairs": report.format_repairs,
        "artifacts": [artifact.artifact_ref]
    });
    assert!(stage_record.get("model_invocations").is_none());
    let stage_record: StageRecord =
        serde_json::from_value(stage_record).expect("stage record uses contracts type");

    let envelope = json!({
        "schema_version": "evidence-envelope.v0",
        "request_id": "01900000-0000-7000-8000-000000000000",
        "provenance": {
            "workflow_version": "phase-1",
            "policy_version": "v0",
            "target_refs": ["software-fab@pinned-test-sha"]
        },
        "stages": [stage_record],
        "policy": { "risk_tier": "T0", "decisions": [] },
        "economics": { "model_cost_usd": 0, "budget_utilization": 0 },
        "outcome": { "status": "pending" }
    });
    let schema: Value = serde_json::from_str(EVIDENCE_SCHEMA).expect("schema JSON");
    let validator: Validator = jsonschema::validator_for(&schema).expect("schema compiles");
    if let Err(error) = validator.validate(&envelope) {
        panic!("deterministic stage envelope failed schema validation: {error}\n{envelope:#}");
    }
}

#[derive(Default)]
struct RecordingEmitter {
    report: Option<RunReport>,
}
impl StageEmitter for RecordingEmitter {
    fn emit_stage_end(&mut self, report: &RunReport) {
        assert!(self.report.is_none(), "stage-end emitted more than once");
        self.report = Some(report.clone());
    }
}

struct TestDirectory(PathBuf);
impl TestDirectory {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "context-snapshot-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        if path.exists() {
            fs::remove_dir_all(&path).expect("remove stale test directory");
        }
        fs::create_dir(&path).expect("create test directory");
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
