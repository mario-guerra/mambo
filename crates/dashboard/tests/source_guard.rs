//! Source-scan regression guard (discovery §6): the dashboard's
//! *production* sources (`src/` and `templates/`) must contain no SQL at
//! all — every query it runs belongs to the `runs` library, and the
//! read-only session (`default_transaction_read_only = on`, proven
//! against live PostgreSQL in `tests/dashboard_postgres.rs`) is the
//! enforcement mechanism. This guard is a labeled tripwire against
//! someone adding ad-hoc SQL to the crate, not the read-only proof.

use std::fs;
use std::path::Path;

/// Mutation-statement fragments that must never appear in production
/// sources (case-insensitive).
const FORBIDDEN: [&str; 8] = [
    "insert into",
    "update ",
    "delete from",
    "drop table",
    "drop database",
    "alter table",
    "truncate",
    "create table",
];

fn scan(path: &Path, offences: &mut Vec<String>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("read production source directory") {
            scan(&entry.expect("directory entry").path(), offences);
        }
        return;
    }
    let contents = fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
        .to_lowercase();
    for fragment in FORBIDDEN {
        if contents.contains(fragment) {
            offences.push(format!("{}: contains {fragment:?}", path.display()));
        }
    }
}

#[test]
fn production_sources_contain_no_mutation_sql() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut offences = Vec::new();
    scan(&manifest_dir.join("src"), &mut offences);
    scan(&manifest_dir.join("templates"), &mut offences);
    assert!(
        offences.is_empty(),
        "mutation SQL fragments in production sources:\n{}",
        offences.join("\n")
    );
}

/// The dashboard also must never call sqlx execution APIs directly —
/// every database access goes through `runs::RunsStore`.
#[test]
fn production_sources_issue_no_direct_sqlx_queries() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for file in ["src/lib.rs", "src/main.rs"] {
        let contents = fs::read_to_string(manifest_dir.join(file)).expect("read production source");
        // `sqlx::query` covers query / query_as / query_scalar builders.
        let occurrences = contents.matches("sqlx::query").count();
        assert_eq!(occurrences, 0, "{file} must not build sqlx queries");
    }
}
