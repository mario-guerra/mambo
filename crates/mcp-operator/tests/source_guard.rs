//! Source-scan regression guard (MAMBO-5-08 §3, AC5 — the dashboard's
//! idiom): the operator server's *production* sources (`src/`) must
//! contain no mutation verbs at all — comments included — and no model
//! routing names. Since MAMBO-5-09 the crate also carries governed write
//! verbs, but every state change goes through the shared `mambo-cli`
//! library functions (the same code the CLI runs) — the MCP crate itself
//! still owns no SQL. The observation pool's read-only session
//! (`default_transaction_read_only = on`, proven against live PostgreSQL
//! in `tests/mcp_postgres.rs`) remains the enforcement mechanism for the
//! read surface; this guard is a labeled tripwire against someone adding
//! write SQL or routing identity to this crate, not the read-only proof.

use std::fs;
use std::path::{Path, PathBuf};

/// Mutation-statement fragments that must never appear in production
/// sources (case-insensitive), the ticket's three plus the dashboard
/// guard's DDL set.
const FORBIDDEN: [&str; 8] = [
    // The ticket's three (space-suffixed so prose like "truncated" or
    // identifier fragments cannot false-positive — matching the
    // dashboard guard's treatment of the middle one).
    "insert ",
    "update ",
    "delete ",
    "drop table",
    "drop database",
    "alter table",
    "truncate table",
    "create table",
];

fn source_files(path: &Path, files: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("read production source directory") {
            source_files(&entry.expect("directory entry").path(), files);
        }
        return;
    }
    files.push(path.to_path_buf());
}

fn production_sources() -> Vec<(PathBuf, String)> {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    source_files(&src, &mut files);
    assert!(!files.is_empty(), "no production sources found");
    files
        .into_iter()
        .map(|path| {
            let contents = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
            (path, contents)
        })
        .collect()
}

#[test]
fn production_sources_contain_no_mutation_verbs() {
    let mut offences = Vec::new();
    for (path, contents) in production_sources() {
        let lowered = contents.to_lowercase();
        for fragment in FORBIDDEN {
            if lowered.contains(fragment) {
                offences.push(format!("{}: contains {fragment:?}", path.display()));
            }
        }
    }
    assert!(
        offences.is_empty(),
        "mutation verbs in production sources (comments included):\n{}",
        offences.join("\n")
    );
}

/// Routing identity never leaks into this crate: no model identifier
/// from the live routing table may appear anywhere in `src/`.
#[test]
fn production_sources_name_no_routing_models() {
    let table = model_gateway::RoutingTable::load(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/routing.v2.toml"),
    )
    .expect("load the live routing table");
    let mut offences = Vec::new();
    for (path, contents) in production_sources() {
        let lowered = contents.to_lowercase();
        for model in table.model_identifiers() {
            if lowered.contains(&model.to_lowercase()) {
                offences.push(format!("{}: names routing model {model:?}", path.display()));
            }
        }
    }
    assert!(
        offences.is_empty(),
        "model routing names in production sources:\n{}",
        offences.join("\n")
    );
}
