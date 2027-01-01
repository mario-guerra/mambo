//! Source-guard tests for credential discipline in production sources.
//!
//! These guards fail if any file under `src/` reads a provider API key name,
//! enumerates the process environment, mutates the environment in-process
//! (forbidden in edition 2024), or writes files directly.

use std::fs;
use std::path::{Path, PathBuf};

const PROVIDER_KEY_NAMES: [&str; 3] = ["OPENROUTER_API_KEY", "OPENAI_API_KEY", "ANTHROPIC_API_KEY"];

const ENVIRONMENT_MUTATION_AND_ENUMERATION_PATTERNS: [&str; 3] =
    ["env::vars", "set_var", "remove_var"];

const FILE_WRITE_PATTERN: &str = "fs::write";

const REQUIRED_SOURCES: [&str; 4] = ["main.rs", "protocol.rs", "config.rs", "gateway.rs"];

fn production_sources() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_sources(&root, &mut files);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    assert!(
        !files.is_empty(),
        "no production sources found under {}",
        root.display()
    );
    for required in REQUIRED_SOURCES {
        assert!(
            files
                .iter()
                .any(|(path, _)| path.file_name().and_then(|name| name.to_str()) == Some(required)),
            "expected production source {required} under {}",
            root.display()
        );
    }
    files
}

fn collect_sources(directory: &Path, files: &mut Vec<(PathBuf, String)>) {
    let entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("cannot read entry: {error}"));
        let path = entry.path();
        if path.is_dir() {
            collect_sources(&path, files);
        } else if path.extension().and_then(|extension| extension.to_str()) == Some("rs") {
            let contents = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
            files.push((path, contents));
        }
    }
}

fn find_violations(files: &[(PathBuf, String)], needle: &str) -> Vec<String> {
    let mut violations = Vec::new();
    for (path, contents) in files {
        for (index, line) in contents.lines().enumerate() {
            if line.contains(needle) {
                violations.push(format!(
                    "{}:{} contains {needle:?}: {}",
                    path.display(),
                    index + 1,
                    line.trim()
                ));
            }
        }
    }
    violations
}

fn assert_no_violation(needle: &str) {
    let files = production_sources();
    let violations = find_violations(&files, needle);
    assert!(
        violations.is_empty(),
        "forbidden pattern {needle:?} found in production sources:\n{}",
        violations.join("\n")
    );
}

#[test]
fn production_sources_never_reference_provider_api_key_names() {
    for needle in PROVIDER_KEY_NAMES {
        assert_no_violation(needle);
    }
}

#[test]
fn production_sources_never_enumerate_or_mutate_the_process_environment() {
    for needle in ENVIRONMENT_MUTATION_AND_ENUMERATION_PATTERNS {
        assert_no_violation(needle);
    }
}

#[test]
fn production_sources_never_write_files_directly() {
    assert_no_violation(FILE_WRITE_PATTERN);
}

#[test]
fn guard_detects_each_forbidden_pattern_in_synthetic_sources() {
    for needle in PROVIDER_KEY_NAMES
        .into_iter()
        .chain(ENVIRONMENT_MUTATION_AND_ENUMERATION_PATTERNS)
        .chain([FILE_WRITE_PATTERN])
    {
        let synthetic = vec![(
            PathBuf::from("synthetic.rs"),
            format!("fn sample() {{ {needle} }}\n"),
        )];
        assert!(
            !find_violations(&synthetic, needle).is_empty(),
            "guard failed to detect synthetic occurrence of {needle:?}"
        );
    }
    let clean = vec![(
        PathBuf::from("clean.rs"),
        "fn sample() -> &'static str { \"clean\" }\n".to_owned(),
    )];
    for needle in PROVIDER_KEY_NAMES
        .into_iter()
        .chain(ENVIRONMENT_MUTATION_AND_ENUMERATION_PATTERNS)
        .chain([FILE_WRITE_PATTERN])
    {
        assert!(find_violations(&clean, needle).is_empty());
    }
}
