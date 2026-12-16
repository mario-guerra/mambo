use chrono::DateTime;
use context_snapshot::{
    MAP_EXCEEDS_CONTEXT_BUDGET, SOURCE_CONTEXT_LIMIT_BYTES, SOURCE_FILE_LIMIT_BYTES, SnapshotError,
    generate_repomap, generate_source_context, run_context_snapshot_stage,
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

fn request_bytes(paths: &[&str]) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-000000000111",
        "created_at":"2026-11-17T12:00:00Z", "type":"plan",
        "requester":{"principal":"operator","kind":"human"}, "purpose":"Snapshot fixture",
        "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":paths}],
        "outcome":"Context artifacts", "risk":{"tier":"T0","reversibility":"reversible"},
        "authority":{"max_credential_ttl_seconds":300},
        "budgets":{"wall_time_seconds":3600,"cost_usd":20.0},
        "execution_profile":{"plane_requirements":["linux-container"]},
        "rollout_profile":"plan-only"
    }))
    .expect("request serializes")
}

#[test]
fn source_context_expands_directories_and_orders_repo_relative_files() {
    let temporary = TestDirectory::new();
    fs::create_dir(temporary.path().join("nested")).expect("nested directory");
    fs::write(temporary.path().join("z.txt"), b"z\n").expect("z source");
    fs::write(temporary.path().join("nested/b.txt"), b"b\n").expect("b source");
    fs::write(temporary.path().join("nested/a.txt"), b"a\n").expect("a source");

    let artifact = generate_source_context(temporary.path(), ["z.txt", "nested"], usize::MAX)
        .expect("source context");
    assert_eq!(
        artifact.bytes,
        b"===== nested/a.txt =====\na\n===== nested/b.txt =====\nb\n===== z.txt =====\nz\n"
    );
}

#[test]
fn source_context_marks_binary_files_without_including_their_body() {
    let temporary = TestDirectory::new();
    fs::write(temporary.path().join("binary.dat"), b"prefix\0secret-body").expect("binary fixture");

    let artifact = generate_source_context(temporary.path(), ["binary.dat"], usize::MAX)
        .expect("binary context");
    assert_eq!(
        artifact.bytes,
        b"===== binary.dat =====\n[binary file skipped]\n"
    );
}

#[test]
fn source_context_marks_per_file_and_total_head_truncation() {
    let temporary = TestDirectory::new();
    for index in 0..5 {
        fs::write(
            temporary.path().join(format!("{index}.txt")),
            vec![b'a' + index; SOURCE_FILE_LIMIT_BYTES + 1],
        )
        .expect("large source");
    }

    let one = generate_source_context(temporary.path(), ["0.txt"], usize::MAX)
        .expect("per-file truncation");
    assert!(one.bytes.ends_with(b"\n[file truncated at 65536 bytes]\n"));
    let heading_len = b"===== 0.txt =====\n".len();
    assert_eq!(
        &one.bytes[heading_len..heading_len + SOURCE_FILE_LIMIT_BYTES],
        vec![b'a'; SOURCE_FILE_LIMIT_BYTES]
    );

    let hard_capped = generate_source_context(temporary.path(), ["."], usize::MAX)
        .expect("hard total truncation");
    assert_eq!(hard_capped.bytes.len(), SOURCE_CONTEXT_LIMIT_BYTES);
    assert!(
        hard_capped
            .bytes
            .ends_with(b"\n[source context truncated]\n")
    );

    let request_budget = 100 * 1024;
    let budget_capped = generate_source_context(temporary.path(), ["."], request_budget)
        .expect("request-budget truncation");
    assert_eq!(budget_capped.bytes.len(), request_budget);
    assert!(
        budget_capped
            .bytes
            .ends_with(b"\n[source context truncated]\n")
    );
}

#[test]
fn source_context_repeated_runs_are_byte_identical() {
    let first = generate_source_context(&fixture_repo(), ["src", "docs/guide.md"], usize::MAX)
        .expect("first source context");
    let second = generate_source_context(&fixture_repo(), ["docs/guide.md", "src"], usize::MAX)
        .expect("second source context");
    assert_eq!(first.bytes, second.bytes);
    assert_eq!(first.artifact_ref, second.artifact_ref);
}

#[test]
fn fixture_matches_golden_map_and_covers_module_items() {
    let artifact =
        generate_repomap(&fixture_repo(), ["docs", "src"], usize::MAX).expect("fixture maps");
    assert_eq!(artifact.bytes, EXPECTED_MAP);
    assert_eq!(artifact.total_size_bytes, artifact.bytes.len());
    assert_eq!(artifact.artifact_ref, sha256_artifact_ref(&artifact.bytes));

    let map: Value = serde_json::from_slice(&artifact.bytes).expect("map is JSON");
    assert_eq!(map["schema_version"], "repomap.v2");
    let items = map["detail"]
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
    let first =
        generate_repomap(&fixture_repo(), ["src", "docs/guide.md"], usize::MAX).expect("first run");
    let second = generate_repomap(&fixture_repo(), ["docs/guide.md", "src"], usize::MAX)
        .expect("second run");
    assert_eq!(first.bytes, second.bytes);
    assert_eq!(first.artifact_ref, second.artifact_ref);
}

#[test]
fn detail_tier_covers_only_declared_scope_and_skeleton_covers_every_file() {
    let artifact = generate_repomap(&fixture_repo(), ["src"], usize::MAX).expect("scoped map");
    let map: Value = serde_json::from_slice(&artifact.bytes).expect("map is JSON");
    assert_eq!(map["schema_version"], "repomap.v2");

    let detail = map["detail"].as_array().expect("detail");
    assert_eq!(detail.len(), 1, "detail covers only the declared scope");
    assert_eq!(detail[0]["path"], "src/lib.rs");
    assert!(
        !detail[0]["items"].as_array().expect("items").is_empty(),
        "in-scope files carry symbol items"
    );

    let skeleton = map["skeleton"].as_array().expect("skeleton");
    let paths = skeleton
        .iter()
        .map(|file| file["path"].as_str().expect("path"))
        .collect::<Vec<_>>();
    assert_eq!(paths, ["data.unknown", "docs/guide.md", "src/lib.rs"]);
    let guide = &skeleton[1];
    assert_eq!(guide["language"], "markdown");
    assert_eq!(
        guide["size_bytes"].as_u64().expect("size"),
        fs::metadata(fixture_repo().join("docs/guide.md"))
            .expect("guide metadata")
            .len()
    );
    assert!(
        guide.get("items").is_none(),
        "out-of-scope files are skeleton-only"
    );
    assert_eq!(skeleton[0]["size_bytes"], 3);
    assert!(
        skeleton[0].get("language").is_none(),
        "unsupported files carry no language"
    );
}

#[test]
fn empty_declared_paths_produce_a_skeleton_only_map() {
    let artifact = generate_repomap(&fixture_repo(), Vec::<&str>::new(), usize::MAX)
        .expect("skeleton-only map");
    let map: Value = serde_json::from_slice(&artifact.bytes).expect("map is JSON");
    assert_eq!(map["detail"].as_array().expect("detail").len(), 0);
    assert_eq!(map["skeleton"].as_array().expect("skeleton").len(), 3);
}

#[test]
fn binary_supported_files_stay_in_skipped_files() {
    let temporary = TestDirectory::new();
    fs::write(
        temporary.path().join("binary.rs"),
        b"\xff\xfepub fn broken()",
    )
    .expect("binary fixture");
    fs::write(temporary.path().join("ok.rs"), "pub fn ok() {}\n").expect("text fixture");

    let artifact = generate_repomap(temporary.path(), ["."], usize::MAX).expect("map");
    let map: Value = serde_json::from_slice(&artifact.bytes).expect("map is JSON");
    assert_eq!(map["skipped_files"].as_array().expect("skips").len(), 1);
    assert_eq!(map["skipped_files"][0]["path"], "binary.rs");
    assert_eq!(map["skipped_files"][0]["size_bytes"], 17);
    let skeleton = map["skeleton"].as_array().expect("skeleton");
    assert_eq!(skeleton.len(), 1, "skipped files do not reach the skeleton");
    assert_eq!(skeleton[0]["path"], "ok.rs");
}

#[test]
fn ticket_scoped_map_meets_the_budget_that_unscoped_extraction_exceeds() {
    // v1 could no longer meet the original 256 KiB operator budget (evidence
    // seqs 34-35: 283,139 bytes unscoped). Reproduce the failure mode against
    // a fixture: full-repo symbol detail blows the budget, a ticket-sized
    // declared scope lands far under it.
    const V1_OPERATOR_BUDGET_BYTES: usize = 256 * 1024;
    let temporary = TestDirectory::new();
    fs::create_dir(temporary.path().join("wide")).expect("wide tree");
    fs::create_dir(temporary.path().join("scoped")).expect("scoped tree");
    for file in 0..128 {
        let mut source = String::new();
        for item in 0..24 {
            source.push_str(&format!(
                "pub fn generated_symbol_with_a_long_descriptive_name_{file:03}_{item:02}(argument: usize) -> usize {{\n    argument\n}}\n"
            ));
        }
        fs::write(
            temporary.path().join(format!("wide/module_{file:03}.rs")),
            source,
        )
        .expect("wide module");
    }
    fs::write(
        temporary.path().join("scoped/lib.rs"),
        "pub fn ticket_scope() {}\n",
    )
    .expect("scoped source");

    let unscoped =
        generate_repomap(temporary.path(), ["."], usize::MAX).expect("unscoped map still renders");
    assert!(
        unscoped.total_size_bytes > V1_OPERATOR_BUDGET_BYTES,
        "fixture must reproduce the v1 overflow ({} bytes)",
        unscoped.total_size_bytes
    );

    let scoped = generate_repomap(temporary.path(), ["scoped"], V1_OPERATOR_BUDGET_BYTES)
        .expect("scoped map passes the budget v1 could not meet");
    assert!(scoped.total_size_bytes < V1_OPERATOR_BUDGET_BYTES);
    let map: Value = serde_json::from_slice(&scoped.bytes).expect("map is JSON");
    let detail = map["detail"].as_array().expect("detail");
    assert_eq!(detail.len(), 1);
    assert_eq!(detail[0]["path"], "scoped/lib.rs");
    assert_eq!(map["skeleton"].as_array().expect("skeleton").len(), 129);
}

#[test]
fn snapshot_stage_always_includes_manifests_and_locked_file_register() {
    let temporary = TestDirectory::new();
    let checkout = temporary.path().join("checkout");
    fs::create_dir_all(checkout.join("crates/demo/src")).expect("checkout tree");
    fs::create_dir_all(checkout.join("target/package")).expect("build tree");
    fs::write(checkout.join("crates/demo/src/main.rs"), "fn main() {}\n").expect("target source");
    fs::write(checkout.join("Cargo.toml"), "[workspace]\n").expect("workspace manifest");
    fs::write(
        checkout.join("crates/demo/Cargo.toml"),
        "[package]\nname = \"demo\"\n",
    )
    .expect("crate manifest");
    fs::write(checkout.join("target/package/Cargo.toml"), "excluded\n").expect("build artifact");
    fs::write(checkout.join(".lockedfiles"), "contracts/schemas/*\n").expect("register");

    let artifact_root = temporary.path().join("artifacts");
    fs::create_dir(&artifact_root).expect("artifact root");
    let request = request_bytes(&["crates/demo/src/main.rs"]);
    let request_ref = sha256_artifact_ref(&request);
    fs::write(
        artifact_root.join(request_ref.trim_start_matches("sha256:")),
        &request,
    )
    .expect("request artifact");
    let mut contract_json: Value = serde_json::from_str(CONTEXT_CONTRACT).expect("contract JSON");
    contract_json["inputs"][0]["artifact_ref"] = json!(request_ref);
    let contract: StageContract = serde_json::from_value(contract_json).expect("typed contract");
    let config = RunnerConfig {
        artifact_root,
        repository_root: checkout.clone(),
    };
    let mut emitter = RecordingEmitter::default();
    let artifacts =
        run_context_snapshot_stage(&config, &contract, &checkout, 1024 * 1024, &mut emitter)
            .expect("snapshot succeeds");

    let text = String::from_utf8(artifacts.source_context.bytes).expect("UTF-8 context");
    for expected in [
        "===== .lockedfiles =====",
        "===== Cargo.toml =====",
        "===== crates/demo/Cargo.toml =====",
        "===== crates/demo/src/main.rs =====",
    ] {
        assert!(text.contains(expected), "missing {expected} in:\n{text}");
    }
    assert!(
        !text.contains("target/package/Cargo.toml"),
        "build-tree manifests must stay excluded"
    );
}

#[test]
fn clean_room_stage_exposes_only_declared_product_authority() {
    let temporary = TestDirectory::new();
    let checkout = temporary.path().join("checkout");
    fs::create_dir_all(checkout.join("docs/epics")).expect("epic directory");
    fs::create_dir_all(checkout.join("products/earlier-product")).expect("old product directory");
    fs::write(
        checkout.join("docs/epics/clean-room.md"),
        "# Clean room\n\n## Clean-room declaration\n\nPlanning receives only this epic.\n",
    )
    .expect("clean-room epic");
    fs::write(
        checkout.join("products/earlier-product/secret.rs"),
        "pub fn leaked_behavior() {}\n",
    )
    .expect("forbidden product source");
    fs::write(checkout.join("Cargo.toml"), "[workspace]\n").expect("workspace manifest");
    fs::write(checkout.join(".lockedfiles"), "contracts/schemas/*\n").expect("locked register");

    let artifact_root = temporary.path().join("artifacts");
    fs::create_dir(&artifact_root).expect("artifact root");
    let request = request_bytes(&["docs/epics/clean-room.md"]);
    let request_ref = sha256_artifact_ref(&request);
    fs::write(
        artifact_root.join(request_ref.trim_start_matches("sha256:")),
        &request,
    )
    .expect("request artifact");
    let mut contract_json: Value = serde_json::from_str(CONTEXT_CONTRACT).expect("contract JSON");
    contract_json["inputs"][0]["artifact_ref"] = json!(request_ref);
    let contract: StageContract = serde_json::from_value(contract_json).expect("typed contract");
    let config = RunnerConfig {
        artifact_root,
        repository_root: checkout.clone(),
    };
    let mut emitter = RecordingEmitter::default();
    let artifacts =
        run_context_snapshot_stage(&config, &contract, &checkout, 1024 * 1024, &mut emitter)
            .expect("clean-room snapshot succeeds");

    let map: Value = serde_json::from_slice(&artifacts.repomap.bytes).expect("repomap JSON");
    let skeleton_paths = map["skeleton"]
        .as_array()
        .expect("skeleton")
        .iter()
        .map(|entry| entry["path"].as_str().expect("path"))
        .collect::<Vec<_>>();
    assert_eq!(skeleton_paths, ["docs/epics/clean-room.md"]);
    assert_eq!(
        map["detail"].as_array().expect("detail").len(),
        1,
        "the declared epic remains available with detail"
    );

    let source = String::from_utf8(artifacts.source_context.bytes).expect("UTF-8 context");
    assert!(source.contains("===== docs/epics/clean-room.md ====="));
    for forbidden in [
        "products/",
        "earlier-product",
        "secret.rs",
        "Cargo.toml",
        ".lockedfiles",
    ] {
        assert!(
            !source.contains(forbidden),
            "clean-room source leaked {forbidden}"
        );
        assert!(
            !String::from_utf8_lossy(&artifacts.repomap.bytes).contains(forbidden),
            "clean-room repomap leaked {forbidden}"
        );
    }
}

#[test]
fn git_metadata_directory_and_pointer_do_not_affect_artifact() {
    let temporary = TestDirectory::new();
    let checkout = temporary.path().join("checkout");
    fs::create_dir(&checkout).expect("checkout directory");
    fs::write(checkout.join("main.rs"), "pub fn stable() {}\n").expect("source file");
    let baseline = generate_repomap(&checkout, ["main.rs"], usize::MAX).expect("baseline map");

    fs::create_dir_all(checkout.join(".git/objects")).expect("git metadata directory");
    fs::write(checkout.join(".git/objects/dummy"), "changing git state")
        .expect("git metadata file");
    let with_directory =
        generate_repomap(&checkout, ["main.rs"], usize::MAX).expect("directory map");
    assert_eq!(with_directory.bytes, baseline.bytes);
    assert_no_git_entries(&with_directory.bytes);

    fs::remove_dir_all(checkout.join(".git")).expect("remove metadata directory");
    fs::write(
        checkout.join(".git"),
        "gitdir: ../external-worktree-metadata\n",
    )
    .expect("git pointer file");
    let with_pointer = generate_repomap(&checkout, ["main.rs"], usize::MAX).expect("pointer map");
    assert_eq!(with_pointer.bytes, baseline.bytes);
    assert_no_git_entries(&with_pointer.bytes);
}

fn assert_no_git_entries(bytes: &[u8]) {
    let map: Value = serde_json::from_slice(bytes).expect("map is JSON");
    for section in ["skeleton", "detail", "skipped_files"] {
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
    let error = generate_repomap(&fixture_repo(), ["src"], 1).expect_err("one byte cannot fit map");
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
    let request = request_bytes(&["src/lib.rs"]);
    let request_ref = sha256_artifact_ref(&request);
    fs::write(
        artifact_root.join(request_ref.trim_start_matches("sha256:")),
        request,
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
    let request = request_bytes(&["crates/context-snapshot/src/lib.rs"]);
    let request_ref = sha256_artifact_ref(&request);
    fs::write(
        artifact_root.join(request_ref.trim_start_matches("sha256:")),
        &request,
    )
    .expect("request artifact");

    let mut contract_json: Value = serde_json::from_str(CONTEXT_CONTRACT).expect("contract JSON");
    contract_json["inputs"][0]["artifact_ref"] = json!(request_ref);
    let contract: StageContract =
        serde_json::from_value(contract_json).expect("typed deterministic contract");
    assert_eq!(
        contract.expected_outputs,
        ["repomap.v2", "source-context.v1"]
    );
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
    let artifacts = run_context_snapshot_stage(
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
    for artifact in [&artifacts.repomap, &artifacts.source_context] {
        assert_eq!(
            sha256_artifact_ref(&artifact.bytes),
            artifact.artifact_ref,
            "returned bytes carry their content address for the caller to persist"
        );
        assert!(
            !artifact_root
                .join(artifact.artifact_ref.trim_start_matches("sha256:"))
                .exists(),
            "the stage must not persist outputs to the filesystem"
        );
    }
    assert_eq!(artifacts.artifact_ref, artifacts.repomap.artifact_ref);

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
        "artifacts": [artifacts.repomap.artifact_ref, artifacts.source_context.artifact_ref]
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
            "target_refs": ["software-mambo@pinned-test-sha"]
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
