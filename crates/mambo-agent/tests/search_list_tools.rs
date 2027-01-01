//! Integration tests for the workspace search and listing tools:
//! `search_files` and `list_files`, exercised through the public `Tool` and
//! `ToolRegistry` seams.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use mambo_agent::gateway::{FunctionCall, ToolCall};
use mambo_agent::tools::{
    INVALID_ARGUMENTS_CODE, INVALID_REGEX_CODE, LIST_FILES_MAX_ENTRIES, ListFilesTool,
    NOT_FOUND_CODE, PATH_OUTSIDE_WORKSPACE_CODE, SEARCH_FILES_MAX_LINE_BYTES,
    SEARCH_FILES_MAX_MATCHES, SearchFilesTool, Tool, ToolDispatcher, ToolRegistry,
    ToolResultPayload, WorkspaceContainment,
};

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

struct TempWorkspace {
    root: PathBuf,
}

impl TempWorkspace {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let mut root = std::env::temp_dir();
        root.push(format!(
            "mambo-search-list-{label}-{}-{id}",
            std::process::id()
        ));
        if root.exists() {
            let _ = std::fs::remove_dir_all(&root);
        }
        std::fs::create_dir_all(&root).expect("create temp workspace");
        let root = std::fs::canonicalize(&root).expect("canonical temp workspace");
        Self { root }
    }

    fn root(&self) -> &Path {
        &self.root
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn write(&self, relative: &str, content: &str) -> PathBuf {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent directory");
        }
        std::fs::write(&path, content).expect("write fixture file");
        path
    }

    fn write_bytes(&self, relative: &str, content: &[u8]) -> PathBuf {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent directory");
        }
        std::fs::write(&path, content).expect("write fixture bytes");
        path
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn registry_for(workspace: &TempWorkspace) -> ToolRegistry {
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let mut registry = ToolRegistry::new(16_384);
    registry
        .register(Box::new(SearchFilesTool::new(containment.clone())))
        .expect("register search_files");
    registry
        .register(Box::new(ListFilesTool::new(containment)))
        .expect("register list_files");
    registry
}

fn dispatch(registry: &mut ToolRegistry, name: &str, arguments: Value) -> ToolResultPayload {
    let call = ToolCall {
        id: "call_1".to_owned(),
        kind: "function".to_owned(),
        function: FunctionCall {
            name: name.to_owned(),
            arguments: arguments.to_string(),
        },
    };
    registry.dispatch(&call)
}

fn expect_ok(registry: &mut ToolRegistry, name: &str, arguments: Value) -> String {
    let payload = dispatch(registry, name, arguments);
    assert!(
        payload.ok,
        "expected success from {name}, got {}",
        payload.content
    );
    assert_eq!(payload.bytes, payload.content.len() as u64);
    payload.content
}

fn expect_error_code(
    registry: &mut ToolRegistry,
    name: &str,
    arguments: Value,
    expected: &str,
) -> String {
    let payload = dispatch(registry, name, arguments);
    assert!(
        !payload.ok,
        "expected failure envelope from {name}, got success: {}",
        payload.content
    );
    let parsed: Value = serde_json::from_str(&payload.content).expect("failure envelope is JSON");
    assert_eq!(parsed["ok"], false);
    assert_eq!(
        parsed["error"]["code"], expected,
        "unexpected envelope: {}",
        payload.content
    );
    parsed["error"]["message"]
        .as_str()
        .expect("error message string")
        .to_owned()
}

#[test]
fn search_files_returns_regex_matches_with_line_numbers_and_previews() {
    let workspace = TempWorkspace::new("search-basic");
    workspace.write("src/a.rs", "fn alpha() {}\nlet value = 42;\nfn beta() {}\n");
    workspace.write("src/b.rs", "let other = 7;\n");
    workspace.write("docs/readme.md", "alpha beta\n");
    let mut registry = registry_for(&workspace);

    let functions = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": r"^fn \w+\(\) \{\}$"}),
    );
    assert_eq!(
        functions,
        "src/a.rs:1: fn alpha() {}\nsrc/a.rs:3: fn beta() {}"
    );

    let digits = expect_ok(&mut registry, "search_files", json!({"pattern": r"\d+"}));
    assert_eq!(
        digits,
        "src/a.rs:2: let value = 42;\nsrc/b.rs:1: let other = 7;"
    );

    let alternation = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": "alpha|beta"}),
    );
    assert_eq!(
        alternation,
        "docs/readme.md:1: alpha beta\nsrc/a.rs:1: fn alpha() {}\nsrc/a.rs:3: fn beta() {}"
    );

    let single_file = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": "fn", "path": "src/a.rs"}),
    );
    assert_eq!(
        single_file,
        "src/a.rs:1: fn alpha() {}\nsrc/a.rs:3: fn beta() {}"
    );

    let subtree = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": "let", "path": "src"}),
    );
    assert_eq!(
        subtree,
        "src/a.rs:2: let value = 42;\nsrc/b.rs:1: let other = 7;"
    );
}

#[test]
fn search_files_uses_regex_crate_semantics() {
    let workspace = TempWorkspace::new("search-regex-semantics");
    workspace.write("words.txt", "NEEDLE\nneedles\nneedle\n");
    let mut registry = registry_for(&workspace);

    let matches = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": r"(?i)\bneedle\b"}),
    );
    assert_eq!(matches, "words.txt:1: NEEDLE\nwords.txt:3: needle");
}

#[test]
fn search_files_bounds_match_count_and_line_preview() {
    let workspace = TempWorkspace::new("search-bounds");
    let content: String = (1..=250).map(|line| format!("match {line}\n")).collect();
    workspace.write("many.txt", &content);
    let mut registry = registry_for(&workspace);

    let default_capped = expect_ok(&mut registry, "search_files", json!({"pattern": "match"}));
    let lines: Vec<&str> = default_capped.lines().collect();
    assert_eq!(lines.len(), SEARCH_FILES_MAX_MATCHES);
    assert_eq!(lines[0], "many.txt:1: match 1");
    assert_eq!(
        lines[SEARCH_FILES_MAX_MATCHES - 1],
        "many.txt:200: match 200"
    );
    assert!(!default_capped.contains("match 201"));

    let small = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": "match", "max_matches": 3}),
    );
    assert_eq!(
        small,
        "many.txt:1: match 1\nmany.txt:2: match 2\nmany.txt:3: match 3"
    );

    let clamped = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": "match", "max_matches": 1000}),
    );
    assert_eq!(clamped.lines().count(), SEARCH_FILES_MAX_MATCHES);

    let long_line = format!("{}NEEDLE{}", "a".repeat(1000), "b".repeat(1000));
    workspace.write("long.txt", &long_line);
    let preview_output = expect_ok(
        &mut registry,
        "search_files",
        json!({"pattern": "NEEDLE", "path": "long.txt"}),
    );
    let preview = preview_output
        .strip_prefix("long.txt:1: ")
        .expect("match line prefix");
    assert!(
        preview.len() <= SEARCH_FILES_MAX_LINE_BYTES,
        "preview len {}",
        preview.len()
    );
    assert!(preview.starts_with('a'));
    assert!(preview.ends_with('b'));
    assert!(preview.contains("[truncated "));
    assert!(
        preview_output.len() < 1100,
        "full line must not be returned"
    );
}

#[test]
fn search_files_returns_structured_invalid_regex_for_bad_patterns() {
    let workspace = TempWorkspace::new("search-invalid-regex");
    workspace.write("a.txt", "content\n");
    let mut registry = registry_for(&workspace);

    for pattern in ["[", "(unclosed", "*"] {
        let message = expect_error_code(
            &mut registry,
            "search_files",
            json!({"pattern": pattern}),
            INVALID_REGEX_CODE,
        );
        assert!(
            message.contains("invalid regex"),
            "message explains the bad pattern: {message}"
        );
    }
}

#[test]
fn search_files_handles_missing_paths_escapes_and_symlinks() {
    let workspace = TempWorkspace::new("search-reject");
    workspace.write("text.txt", "needle\n");
    workspace.write_bytes("bin.dat", &[0xff, 0xfe, b'n', b'e', b'e', b'd', b'l', b'e']);
    let mut registry = registry_for(&workspace);

    expect_error_code(
        &mut registry,
        "search_files",
        json!({"pattern": "needle", "path": "absent"}),
        NOT_FOUND_CODE,
    );
    expect_error_code(
        &mut registry,
        "search_files",
        json!({"pattern": "needle", "path": "../outside"}),
        PATH_OUTSIDE_WORKSPACE_CODE,
    );

    let outside = TempWorkspace::new("search-reject-outside");
    let outside_file = outside.write("secret.txt", "OUTSIDE_SECRET\n");
    expect_error_code(
        &mut registry,
        "search_files",
        json!({"pattern": "OUTSIDE_SECRET", "path": outside_file}),
        PATH_OUTSIDE_WORKSPACE_CODE,
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside_file, workspace.path("escape-link")).expect("outside file symlink");
        expect_error_code(
            &mut registry,
            "search_files",
            json!({"pattern": "OUTSIDE_SECRET", "path": "escape-link"}),
            PATH_OUTSIDE_WORKSPACE_CODE,
        );

        symlink(outside.root(), workspace.path("escape-dir")).expect("outside dir symlink");
        expect_error_code(
            &mut registry,
            "search_files",
            json!({"pattern": "OUTSIDE_SECRET", "path": "escape-dir"}),
            PATH_OUTSIDE_WORKSPACE_CODE,
        );

        let root_search = expect_ok(
            &mut registry,
            "search_files",
            json!({"pattern": "OUTSIDE_SECRET"}),
        );
        assert!(
            root_search.is_empty(),
            "symlinked directory must not be traversed: {root_search}"
        );
    }

    let text_only = expect_ok(&mut registry, "search_files", json!({"pattern": "needle"}));
    assert_eq!(text_only, "text.txt:1: needle");

    for arguments in [
        json!({}),
        json!({"pattern": 5}),
        json!({"pattern": "x", "path": 5}),
        json!({"pattern": "x", "max_matches": "5"}),
        json!({"pattern": "x", "max_matches": -1}),
        json!({"pattern": "x", "max_matches": 0}),
    ] {
        expect_error_code(
            &mut registry,
            "search_files",
            arguments,
            INVALID_ARGUMENTS_CODE,
        );
    }

    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let tool = SearchFilesTool::new(containment);
    let error = tool
        .execute(&json!(["not", "an", "object"]))
        .expect_err("non-object arguments rejected");
    assert_eq!(error.code, INVALID_ARGUMENTS_CODE);
}

#[test]
fn list_files_lists_files_lexicographically_and_ignores_default_directories() {
    let workspace = TempWorkspace::new("list-defaults");
    for relative in [
        "b.txt",
        "a.txt",
        "src/z.rs",
        "src/a.rs",
        ".hidden",
        ".git/config",
        "target/debug/out",
        "node_modules/pkg/index.js",
        "nested/target/x",
        "nested/node_modules/y",
        "nested/.git/z",
        "nested/file.txt",
    ] {
        workspace.write(relative, "content\n");
    }
    let mut registry = registry_for(&workspace);

    let expected = ".hidden\na.txt\nb.txt\nnested/file.txt\nsrc/a.rs\nsrc/z.rs";
    let first = expect_ok(&mut registry, "list_files", json!({}));
    assert_eq!(first, expected);
    let second = expect_ok(&mut registry, "list_files", json!({}));
    assert_eq!(second, expected, "ordering is deterministic across calls");
    for ignored in [".git", "target", "node_modules"] {
        assert!(
            !first.contains(ignored),
            "default ignore {ignored} must be excluded: {first}"
        );
    }
}

#[test]
fn list_files_filters_with_globset_patterns() {
    let workspace = TempWorkspace::new("list-glob");
    for relative in [
        "src/a.rs",
        "src/nested/b.rs",
        "tests/c.rs",
        "docs/readme.md",
        "root.rs",
    ] {
        workspace.write(relative, "content\n");
    }
    let mut registry = registry_for(&workspace);

    let subtree = expect_ok(&mut registry, "list_files", json!({"glob": "src/**"}));
    assert_eq!(subtree, "src/a.rs\nsrc/nested/b.rs");

    let brace = expect_ok(
        &mut registry,
        "list_files",
        json!({"glob": "{src,tests}/**/*.rs"}),
    );
    assert_eq!(brace, "src/a.rs\nsrc/nested/b.rs\ntests/c.rs");

    let all_rust = expect_ok(&mut registry, "list_files", json!({"glob": "*.rs"}));
    assert_eq!(all_rust, "root.rs\nsrc/a.rs\nsrc/nested/b.rs\ntests/c.rs");

    let src_rust = expect_ok(&mut registry, "list_files", json!({"glob": "src/*.rs"}));
    assert_eq!(src_rust, "src/a.rs\nsrc/nested/b.rs");

    let docs = expect_ok(&mut registry, "list_files", json!({"glob": "docs/*.md"}));
    assert_eq!(docs, "docs/readme.md");

    expect_error_code(
        &mut registry,
        "list_files",
        json!({"glob": "["}),
        INVALID_ARGUMENTS_CODE,
    );
    expect_error_code(
        &mut registry,
        "list_files",
        json!({"glob": 5}),
        INVALID_ARGUMENTS_CODE,
    );
}

#[test]
fn list_files_bounds_entries_at_max_entries_and_default_cap() {
    let workspace = TempWorkspace::new("list-bounds");
    for index in 0..510 {
        workspace.write(&format!("f{index:03}.txt"), "content\n");
    }
    let mut registry = registry_for(&workspace);

    let default_capped = expect_ok(&mut registry, "list_files", json!({}));
    let lines: Vec<&str> = default_capped.lines().collect();
    assert_eq!(lines.len(), LIST_FILES_MAX_ENTRIES);
    assert_eq!(lines[0], "f000.txt");
    assert_eq!(lines[LIST_FILES_MAX_ENTRIES - 1], "f499.txt");
    assert!(!default_capped.contains("f500.txt"));

    let small = expect_ok(&mut registry, "list_files", json!({"max_entries": 5}));
    assert_eq!(small, "f000.txt\nf001.txt\nf002.txt\nf003.txt\nf004.txt");

    let clamped = expect_ok(&mut registry, "list_files", json!({"max_entries": 1000}));
    assert_eq!(clamped.lines().count(), LIST_FILES_MAX_ENTRIES);

    expect_error_code(
        &mut registry,
        "list_files",
        json!({"max_entries": 0}),
        INVALID_ARGUMENTS_CODE,
    );
    expect_error_code(
        &mut registry,
        "list_files",
        json!({"max_entries": "5"}),
        INVALID_ARGUMENTS_CODE,
    );

    let empty = TempWorkspace::new("list-empty");
    let mut empty_registry = registry_for(&empty);
    assert_eq!(expect_ok(&mut empty_registry, "list_files", json!({})), "");
}

#[test]
fn list_files_skips_symlinks_and_never_escapes_the_workspace() {
    let workspace = TempWorkspace::new("list-symlink");
    workspace.write("real.txt", "real\n");
    let outside = TempWorkspace::new("list-symlink-outside");
    let outside_file = outside.write("secret.txt", "secret\n");

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside_file, workspace.path("escape-file")).expect("outside file symlink");
        symlink(outside.root(), workspace.path("escape-dir")).expect("outside dir symlink");
        symlink(workspace.path("real.txt"), workspace.path("inside-link")).expect("inside symlink");
    }

    let mut registry = registry_for(&workspace);
    let listing = expect_ok(&mut registry, "list_files", json!({}));
    assert_eq!(listing, "real.txt");
}

#[test]
fn search_and_list_tools_register_and_dispatch_through_the_registry() {
    let workspace = TempWorkspace::new("search-list-registry");
    workspace.write("a.txt", "needle\n");
    workspace.write("b.txt", "haystack\n");
    let mut registry = registry_for(&workspace);

    let schema_names: Vec<String> = registry
        .schemas()
        .into_iter()
        .map(|schema| schema.function.name)
        .collect();
    assert_eq!(schema_names, vec!["list_files", "search_files"]);
    for schema in registry.schemas() {
        assert_eq!(schema.kind, "function");
        assert_eq!(schema.function.parameters["type"], "object");
    }

    assert_eq!(
        expect_ok(&mut registry, "list_files", json!({})),
        "a.txt\nb.txt"
    );
    assert_eq!(
        expect_ok(&mut registry, "search_files", json!({"pattern": "needle"})),
        "a.txt:1: needle"
    );

    expect_error_code(
        &mut registry,
        "search_files",
        json!({"pattern": "["}),
        INVALID_REGEX_CODE,
    );

    // Registry applies the configured head+tail truncation to list output.
    for index in 0..40 {
        workspace.write(&format!("file-{index:02}.txt"), "content\n");
    }
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let mut capped = ToolRegistry::new(64);
    capped
        .register(Box::new(ListFilesTool::new(containment)))
        .expect("register list_files");
    let payload = dispatch(&mut capped, "list_files", json!({}));
    assert!(payload.ok);
    assert!(payload.truncated);
    assert!(payload.content.len() <= 64, "len {}", payload.content.len());
    assert!(payload.content.contains("[truncated "));
    assert_eq!(payload.bytes, payload.content.len() as u64);
}
