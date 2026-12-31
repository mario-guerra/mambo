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
    const WRITE_ROUTES: [&str; 12] = [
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
        "Method::PATCH",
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

// ---------------------------------------------------------------------------
// MAMBO-8163-02-F3 guards: the read-only posture of the dashboard stack
// beyond the production SQL scan above — client fetches, the compose
// mounts and environment, the ticket-tree isolation, and the process
// environment.
// ---------------------------------------------------------------------------

/// Every file under `dir`, recursively, sorted for stable diagnostics.
fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            for entry in fs::read_dir(&path).expect("read directory") {
                pending.push(entry.expect("directory entry").path());
            }
        } else {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// The text files (code, assets, markup, manifests) under `dir`: the
/// binary fonts and rendered fixtures are not source.
fn text_files_under(dir: &Path) -> Vec<std::path::PathBuf> {
    files_under(dir)
        .into_iter()
        .filter(|path| {
            matches!(
                path.extension().and_then(|extension| extension.to_str()),
                Some("rs" | "js" | "css" | "html" | "toml")
            )
        })
        .collect()
}

/// The production portion of one source file: every `#[cfg(test)]` item
/// removed and `//` comment lines dropped.
///
/// Test modules legitimately name ticket paths as fixture data and the
/// doc comments cite example paths in prose; neither is a filesystem
/// read, so both sit outside the invariant this helper feeds.
fn production_source(contents: &str) -> String {
    let mut out = String::with_capacity(contents.len());
    let mut lines = contents.lines();
    while let Some(line) = lines.next() {
        if line.trim() == "#[cfg(test)]" {
            skip_attributed_item(&mut lines);
            out.push('\n');
            continue;
        }
        if line.trim_start().starts_with("//") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Consumes `lines` through the end of the item a `#[cfg(test)]`
/// attribute decorates: the brace depth returns to zero at the item's
/// closing `}`, and a brace-less item ends at its `;`.
fn skip_attributed_item<'a>(lines: &mut std::str::Lines<'a>) {
    let mut depth = 0i64;
    let mut started = false;
    for line in lines {
        depth += line.matches('{').count() as i64;
        depth -= line.matches('}').count() as i64;
        if depth > 0 {
            started = true;
        }
        if started && depth <= 0 {
            return;
        }
        if !started && line.trim_end().ends_with(';') {
            return;
        }
    }
}

/// MAMBO-8163-02-F3: the dashboard never reads the ticket tree from
/// container disk (the image mounts only `config/`), so no production
/// source may carry a `docs/tickets` or `docs/epics` literal.
#[test]
fn production_sources_never_reference_the_ticket_tree() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let sources = text_files_under(&manifest_dir.join("src"));
    assert!(
        sources.len() > 1,
        "the guard must scan the production sources"
    );
    let mut offences = Vec::new();
    for path in sources {
        let contents = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        let production = production_source(&contents);
        for needle in ["docs/tickets", "docs/epics"] {
            if production.contains(needle) {
                offences.push(format!(
                    "{}: production code references {needle:?}",
                    path.display()
                ));
            }
        }
    }
    assert!(
        offences.is_empty(),
        "the dashboard must never read the ticket tree from disk:\n{}",
        offences.join("\n")
    );
}

/// The guard against the ticket-tree literal must flag production code
/// and ignore the test fixtures that name ticket paths as data.
#[test]
fn ticket_tree_guard_flags_production_and_ignores_test_fixtures() {
    let production = "fn load() -> String { \"docs/tickets/phase-1/MAMBO-1.md\".to_owned() }\n";
    assert!(
        production_source(production).contains("docs/tickets"),
        "a production literal survives the production split"
    );
    let fixture = "fn load() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn names_a_path() {\n        let _ = \"docs/epics/E.md\";\n    }\n}\n";
    let stripped = production_source(fixture);
    assert!(
        !stripped.contains("docs/epics"),
        "test fixtures are not production code: {stripped}"
    );
    assert!(
        stripped.contains("fn load()"),
        "production code around a test module is kept: {stripped}"
    );
    let commented = "/// `docs/tickets/phase-3/EXAMPLE.md` renders as a stem.\nfn stem() {}\n";
    assert!(
        !production_source(commented).contains("docs/tickets"),
        "a doc-comment citation is not a filesystem read"
    );
}

/// The two `std::env` mutation identifiers this crate must never name,
/// spelled in halves so this guard's own source does not carry the
/// literal it scans for (the scan covers `crates/dashboard/**`, this file
/// included).
fn env_mutation_needles() -> [String; 2] {
    [["set", "_var"].concat(), ["remove", "_var"].concat()]
}

/// MAMBO-8163-02-F3: the dashboard never mutates process environment
/// state — configuration is read through pure functions over injected
/// values with a thin read-only `std::env::var` wrapper at the handler
/// layer.
#[test]
fn dashboard_crate_never_mutates_the_process_environment() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let needles = env_mutation_needles();
    let sources = text_files_under(manifest_dir);
    assert!(sources.len() > 10, "the guard must scan the crate");
    let mut offences = Vec::new();
    for path in sources {
        let contents = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        for needle in &needles {
            if contents.contains(needle.as_str()) {
                offences.push(format!("{}: contains {needle:?}", path.display()));
            }
        }
    }
    assert!(
        offences.is_empty(),
        "environment mutation in crates/dashboard:\n{}",
        offences.join("\n")
    );
}

/// Write-method request markers that must never appear in a client
/// asset: the browser talks to the read-only dashboard over GET only.
const WRITE_METHOD_TOKENS: [&str; 8] = [
    "\"post\"",
    "'post'",
    "\"put\"",
    "'put'",
    "\"patch\"",
    "'patch'",
    "\"delete\"",
    "'delete'",
];

/// Whether `contents` names a write-method request token (matched
/// case-insensitively).
fn contains_write_method_fetch(contents: &str) -> bool {
    let lowered = contents.to_lowercase();
    WRITE_METHOD_TOKENS
        .iter()
        .any(|token| lowered.contains(token))
}

/// MAMBO-8163-02-F3: no client asset issues a write-method fetch.
#[test]
fn client_assets_issue_no_write_method_fetches() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut offences = Vec::new();
    let mut scanned = 0usize;
    for path in files_under(&manifest_dir.join("assets")) {
        if path.extension().and_then(|extension| extension.to_str()) != Some("js") {
            continue;
        }
        scanned += 1;
        let contents = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
        if contains_write_method_fetch(&contents) {
            offences.push(format!("{}: issues a write-method fetch", path.display()));
        }
    }
    assert!(scanned > 0, "the guard must scan the client assets");
    assert!(
        offences.is_empty(),
        "write-method requests in client assets:\n{}",
        offences.join("\n")
    );
}

/// The fetch guard flags a write method and admits the read-only calls
/// the assets actually make.
#[test]
fn write_method_fetch_guard_flags_writes_and_admits_reads() {
    assert!(contains_write_method_fetch(
        r#"fetch("/api/overview", { method: "POST" })"#
    ));
    assert!(contains_write_method_fetch(
        "fetch(url, { method: 'delete' })"
    ));
    assert!(!contains_write_method_fetch(
        r#"fetch(url, { cache: "no-store" })"#
    ));
    assert!(!contains_write_method_fetch(
        "url.searchParams.delete('view');"
    ));
}

/// The compose file under `infra/compose/`.
fn compose_source() -> String {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    fs::read_to_string(manifest_dir.join("../../infra/compose/docker-compose.yml"))
        .expect("read infra/compose/docker-compose.yml")
}

/// The compose file's `dashboard` service block: its `  dashboard:` key
/// up to the next service key or top-level key.
fn dashboard_service_block(compose: &str) -> String {
    let mut block = Vec::new();
    let mut inside = false;
    for line in compose.lines() {
        if line == "  dashboard:" {
            inside = true;
            block.push(line);
            continue;
        }
        if !inside {
            continue;
        }
        let is_top_level_key = !line.starts_with(' ');
        let is_service_key =
            line.starts_with("  ") && !line.starts_with("   ") && line.trim_end().ends_with(':');
        if is_top_level_key || is_service_key {
            break;
        }
        block.push(line);
    }
    block.join("\n")
}

/// MAMBO-8163-02-F3: the stack never mounts the Docker socket — container
/// identity is derived, never discovered.
#[test]
fn compose_mounts_no_docker_socket() {
    let compose = compose_source();
    assert!(
        compose.contains("dashboard:"),
        "the compose file must still define the dashboard service"
    );
    assert!(
        !compose.contains("docker.sock"),
        "infra/compose/docker-compose.yml must never mount the Docker socket"
    );
}

/// MAMBO-8163-02-F3: the dashboard service resolves
/// `MAMBO_ROUTING_TABLE_PATH` while keeping its config root and the
/// read-only `/config` mount unchanged.
#[test]
fn compose_dashboard_service_carries_the_routing_table_path() {
    let compose = compose_source();
    let dashboard = dashboard_service_block(&compose);
    assert!(
        dashboard.contains("MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}"),
        "the dashboard service must resolve the routing table path:\n{dashboard}"
    );
    assert!(
        dashboard.contains("MAMBO_DASHBOARD_CONFIG_ROOT: /srv/repo"),
        "the dashboard config root is unchanged:\n{dashboard}"
    );
    assert!(
        dashboard.contains("- ../../config:/srv/repo/config:ro"),
        "the read-only config mount is unchanged:\n{dashboard}"
    );
}

/// The compose guards read the dashboard service block specifically: the
/// alerter's identical env line never satisfies the dashboard guard.
#[test]
fn compose_guards_target_the_dashboard_service_block() {
    let fixture = "services:\n  alerter:\n    environment:\n      MAMBO_ROUTING_TABLE_PATH: ${MAMBO_ROUTING_TABLE_PATH:-}\n  dashboard:\n    environment:\n      MAMBO_DASHBOARD_CONFIG_ROOT: /srv/repo\n    volumes:\n      - ../../config:/srv/repo/config:ro\n  postgres:\n    image: postgres\n";
    let dashboard = dashboard_service_block(fixture);
    assert!(
        !dashboard.contains("MAMBO_ROUTING_TABLE_PATH"),
        "the alerter's env line is not the dashboard's:\n{dashboard}"
    );
    assert!(dashboard.contains("MAMBO_DASHBOARD_CONFIG_ROOT: /srv/repo"));
    assert!(dashboard.contains("- ../../config:/srv/repo/config:ro"));
    assert!(
        !dashboard.contains("postgres"),
        "the block ends at the next service:\n{dashboard}"
    );
}

/// The body of one function item: from its signature to the line that
/// closes it, so a guard can assert what a single handler or read issues.
fn function_body(source: &str, signature: &str) -> String {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("`{signature}` not found in source"));
    let mut body = String::new();
    let mut depth = 0i64;
    let mut started = false;
    for line in source[start..].lines() {
        body.push_str(line);
        body.push('\n');
        depth += line.matches('{').count() as i64;
        depth -= line.matches('}').count() as i64;
        if depth > 0 {
            started = true;
        } else if started {
            break;
        }
    }
    body
}

/// MAMBO-8163-02-F3: one transcript request issues at most three SQL
/// round trips — the capability probe, the stage/total read, and the
/// cursor page. A per-row or per-chunk query (the N+1 regression this
/// budget exists to prevent) would add a statement and fail the guard.
#[test]
fn transcript_page_read_issues_at_most_three_round_trips() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let transcript_src =
        fs::read_to_string(manifest_dir.join("src/transcript.rs")).expect("read src/transcript.rs");
    let body = function_body(&transcript_src, "pub async fn transcript_tail_page(");
    let probes = body.matches("transcript_capability(").count();
    let queries = body.matches("sqlx::query(").count();
    let executions = body.matches(".fetch_one(").count()
        + body.matches(".fetch_all(").count()
        + body.matches(".fetch_optional(").count();
    assert_eq!(probes, 1, "one capability probe in the page read:\n{body}");
    assert_eq!(
        queries, 2,
        "the stage/total read and the cursor page, nothing per row:\n{body}"
    );
    assert_eq!(
        executions, 2,
        "each query executes once, never inside a row loop:\n{body}"
    );
    assert_eq!(
        probes + executions,
        3,
        "the whole page read fits the three-round-trip budget"
    );
    let api_src = fs::read_to_string(manifest_dir.join("src/api.rs")).expect("read src/api.rs");
    let handler = function_body(&api_src, "pub(crate) async fn transcript_tail_json(");
    assert!(
        handler.contains("transcript::transcript_tail_page("),
        "the route reads through the transcript page seam:\n{handler}"
    );
    assert!(
        !handler.contains("sqlx::query("),
        "the route adds no SQL of its own:\n{handler}"
    );
    assert!(
        !handler.contains("transcript::transcript_tail("),
        "the route pages through the cursor read, not the tail read:\n{handler}"
    );
}
