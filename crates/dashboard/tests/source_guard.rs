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

/// Whether lowercased `contents` contains the forbidden `fragment`.
///
/// The bare `"truncate"` keyword is matched on a SQL token boundary: the
/// keyword must be followed by whitespace, `;`, or end of input. That keeps
/// full mutation-statement coverage (`TRUNCATE TABLE`, `TRUNCATE\nTABLE`,
/// `TRUNCATE;`, a trailing `TRUNCATE`) while not misclassifying the
/// ticket-mandated helper identifier `truncate_summary` or prose such as
/// `truncated` (MAMBO-8163-02-F1).
fn contains_forbidden(contents: &str, fragment: &str) -> bool {
    if fragment != "truncate" {
        return contents.contains(fragment);
    }
    contents.match_indices(fragment).any(|(index, _)| {
        let rest = &contents[index + fragment.len()..];
        rest.chars()
            .next()
            .is_none_or(|next| next.is_whitespace() || next == ';')
    })
}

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
        if contains_forbidden(&contents, fragment) {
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

/// INV-01 (MAMBO-8163-02): the read-only session option is the
/// enforcement mechanism — it must stay present exactly as written. Remove
/// it and every dashboard query silently regains write capability.
#[test]
fn production_pool_preserves_default_transaction_read_only() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let lib = fs::read_to_string(manifest_dir.join("src/lib.rs")).expect("read src/lib.rs");
    assert!(
        lib.contains("default_transaction_read_only"),
        "src/lib.rs must configure default_transaction_read_only"
    );
    assert!(
        lib.contains("(\"default_transaction_read_only\", \"on\")"),
        "the session-read-only option must remain `default_transaction_read_only = on`"
    );
}

/// INV-01 (MAMBO-8163-02): the dashboard route table is GET-only; a write
/// handler registration would introduce a mutation surface next to the
/// read-only data contract.
#[test]
fn production_sources_register_no_write_handlers() {
    const WRITE_ROUTES: [&str; 11] = [
        ".post(",
        ".put(",
        ".patch(",
        ".delete(",
        "routing::post",
        "routing::put",
        "routing::patch",
        "routing::delete",
        "Method::POST",
        "Method::PUT",
        "Method::DELETE",
    ];
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut offences = Vec::new();
    let mut visit = |path: &Path| {
        if path.is_dir() {
            for entry in fs::read_dir(path).expect("read production source directory") {
                visit_path(
                    &entry.expect("directory entry").path(),
                    &mut offences,
                    &WRITE_ROUTES,
                );
            }
        } else {
            visit_path(path, &mut offences, &WRITE_ROUTES);
        }
    };
    visit(&manifest_dir.join("src"));
    visit(&manifest_dir.join("templates"));
    assert!(
        offences.is_empty(),
        "write-method handler registrations in production sources:\n{}",
        offences.join("\n")
    );
}

fn visit_path(path: &Path, offences: &mut Vec<String>, patterns: &[&str]) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("read production source directory") {
            visit_path(&entry.expect("directory entry").path(), offences, patterns);
        }
        return;
    }
    let contents =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
    for pattern in patterns {
        if contents.contains(pattern) {
            offences.push(format!("{}: contains {pattern:?}", path.display()));
        }
    }
}

/// MAMBO-8163-02-F1 regression guard: `"truncate"` must keep flagging every
/// mutation-statement form (space, tab, CR, LF, `;`, end of input) while
/// admitting the mandated `truncate_summary` identifier and prose
/// `truncated`. The earlier `"truncate "` narrowing missed tab/newline/
/// semicolon/end-of-input forms.
#[test]
fn forbidden_truncate_matches_mutation_forms_and_admits_identifiers() {
    for statement in [
        "truncate table stage_transcripts",
        "truncate\ttable stage_transcripts",
        "truncate\ntable stage_transcripts",
        "truncate\r\ntable stage_transcripts",
        "truncate;",
        "truncate",
    ] {
        assert!(
            contains_forbidden(statement, "truncate"),
            "{statement:?} must be flagged as TRUNCATE mutation SQL"
        );
    }
    for benign in [
        "fn truncate_summary",
        "truncate_summary(&purpose)",
        "// truncated on a character boundary",
    ] {
        assert!(
            !contains_forbidden(benign, "truncate"),
            "{benign:?} must not be classified as TRUNCATE mutation SQL"
        );
    }
}

/// End-to-end through [`scan`]: a file containing a newline-separated
/// `TRUNCATE` mutation is reported, and a file using `truncate_summary`
/// is not, even though `scan` lowercases the contents first.
#[test]
fn scan_flags_truncate_mutations_but_not_truncate_summary() {
    let dir = std::env::temp_dir().join(format!(
        "mambo-source-guard-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp dir");

    let flagged = dir.join("flagged.rs");
    fs::write(&flagged, "TRUNCATE\nTABLE stage_transcripts;\n").expect("write flagged fixture");
    let benign = dir.join("benign.rs");
    fs::write(
        &benign,
        "fn truncate_summary(value: &str) -> String { value.to_owned() }\n",
    )
    .expect("write benign fixture");

    let mut flagged_offences = Vec::new();
    scan(&flagged, &mut flagged_offences);
    assert!(
        flagged_offences
            .iter()
            .any(|offence| offence.contains("\"truncate\"")),
        "TRUNCATE followed by a newline must be flagged: {flagged_offences:?}"
    );

    let mut benign_offences = Vec::new();
    scan(&benign, &mut benign_offences);
    assert!(
        benign_offences.is_empty(),
        "truncate_summary must not be flagged: {benign_offences:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}
