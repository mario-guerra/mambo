//! Integration tests for the workspace file tools: `read_file`, `edit_file`,
//! and `write_file`, exercised through the public `Tool` and `ToolRegistry`
//! seams.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use mambo_agent::gateway::{FunctionCall, ToolCall};
use mambo_agent::tools::{
    EditFileTool, INVALID_ARGUMENTS_CODE, NOT_FOUND_CODE, NOT_UNIQUE_CODE,
    PATH_OUTSIDE_WORKSPACE_CODE, RANGE_OUT_OF_BOUNDS_CODE, ReadFileTool, TARGET_NOT_FOUND_CODE,
    Tool, ToolDispatcher, ToolRegistry, ToolResultPayload, WorkspaceContainment, WriteFileTool,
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
            "mambo-file-tools-{label}-{}-{id}",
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

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.join(relative)).expect("read fixture file")
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn registry_for(workspace: &TempWorkspace) -> ToolRegistry {
    registry_with_cap(workspace, 16_384)
}

fn registry_with_cap(workspace: &TempWorkspace, cap: u64) -> ToolRegistry {
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let mut registry = ToolRegistry::new(cap);
    registry
        .register(Box::new(ReadFileTool::new(containment.clone())))
        .expect("register read_file");
    registry
        .register(Box::new(EditFileTool::new(containment.clone())))
        .expect("register edit_file");
    registry
        .register(Box::new(WriteFileTool::new(containment)))
        .expect("register write_file");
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
fn read_file_returns_numbered_lines_for_a_1_based_inclusive_range() {
    let workspace = TempWorkspace::new("read-range");
    workspace.write("src.txt", "alpha\nbeta\ngamma\ndelta\n");
    let mut registry = registry_for(&workspace);

    let ranged = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "src.txt", "start_line": 2, "end_line": 3}),
    );
    assert_eq!(ranged, "src.txt: lines 2-3 of 4\n2: beta\n3: gamma\n");

    let full = expect_ok(&mut registry, "read_file", json!({"path": "src.txt"}));
    assert_eq!(
        full,
        "src.txt: lines 1-4 of 4\n1: alpha\n2: beta\n3: gamma\n4: delta\n"
    );

    let last_only = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "src.txt", "start_line": 4, "end_line": 4}),
    );
    assert_eq!(last_only, "src.txt: lines 4-4 of 4\n4: delta\n");
}

#[test]
fn read_file_clips_end_line_past_eof_and_notes_the_clipped_range() {
    let workspace = TempWorkspace::new("read-clip-eof");
    workspace.write("src.txt", "one\ntwo\nthree\n");
    let mut registry = registry_for(&workspace);

    let clipped = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "src.txt", "start_line": 1, "end_line": 10}),
    );
    assert_eq!(
        clipped,
        "src.txt: lines 1-3 of 3 (clipped from 1-10)\n1: one\n2: two\n3: three\n"
    );

    let clipped_start = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "src.txt", "start_line": 2, "end_line": 99}),
    );
    assert_eq!(
        clipped_start,
        "src.txt: lines 2-3 of 3 (clipped from 2-99)\n2: two\n3: three\n"
    );
}

#[test]
fn read_file_clips_spans_longer_than_the_max_line_bound() {
    let workspace = TempWorkspace::new("read-max-lines");
    let content: String = (1..=2500).map(|line| format!("line {line}\n")).collect();
    workspace.write("big.txt", &content);
    let mut registry = registry_with_cap(&workspace, 1_000_000);

    let clipped = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "big.txt", "start_line": 1, "end_line": 2500}),
    );
    let lines: Vec<&str> = clipped.lines().collect();
    assert_eq!(lines.len(), 2001, "header plus 2000 numbered lines");
    assert_eq!(
        lines[0],
        "big.txt: lines 1-2000 of 2500 (clipped from 1-2500)"
    );
    assert_eq!(lines[1], "1: line 1");
    assert_eq!(lines[2000], "2000: line 2000");
    assert!(!clipped.contains("2001: line 2001"));

    let exact_bound = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "big.txt", "start_line": 1, "end_line": 2000}),
    );
    assert_eq!(exact_bound.lines().count(), 2001);
    assert_eq!(
        exact_bound.lines().next(),
        Some("big.txt: lines 1-2000 of 2500")
    );

    let offset_clip = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "big.txt", "start_line": 500, "end_line": 2500}),
    );
    assert_eq!(
        offset_clip.lines().next(),
        Some("big.txt: lines 500-2499 of 2500 (clipped from 500-2500)")
    );
    assert_eq!(offset_clip.lines().last(), Some("2499: line 2499"));
}

#[test]
fn read_file_reports_range_out_of_bounds_per_advisory_4() {
    let workspace = TempWorkspace::new("read-bounds");
    workspace.write("src.txt", "alpha\nbeta\ngamma\n");
    workspace.write("empty.txt", "");
    let mut registry = registry_for(&workspace);

    for arguments in [
        json!({"path": "src.txt", "start_line": 0}),
        json!({"path": "src.txt", "end_line": 0}),
        json!({"path": "src.txt", "start_line": 3, "end_line": 2}),
        json!({"path": "src.txt", "start_line": 4}),
        json!({"path": "src.txt", "start_line": 5, "end_line": 6}),
        json!({"path": "empty.txt"}),
        json!({"path": "empty.txt", "start_line": 1, "end_line": 1}),
    ] {
        expect_error_code(
            &mut registry,
            "read_file",
            arguments.clone(),
            RANGE_OUT_OF_BOUNDS_CODE,
        );
    }

    let boundary = expect_ok(
        &mut registry,
        "read_file",
        json!({"path": "src.txt", "start_line": 3, "end_line": 3}),
    );
    assert_eq!(boundary, "src.txt: lines 3-3 of 3\n3: gamma\n");
}

#[test]
fn read_file_rejects_missing_files_traversal_symlinks_and_directories() {
    let workspace = TempWorkspace::new("read-reject");
    workspace.write("src.txt", "alpha\n");
    std::fs::create_dir_all(workspace.path("adir")).expect("create directory");
    let mut registry = registry_for(&workspace);

    expect_error_code(
        &mut registry,
        "read_file",
        json!({"path": "absent.txt"}),
        NOT_FOUND_CODE,
    );
    expect_error_code(
        &mut registry,
        "read_file",
        json!({"path": "../outside.txt"}),
        PATH_OUTSIDE_WORKSPACE_CODE,
    );
    expect_error_code(
        &mut registry,
        "read_file",
        json!({"path": "adir"}),
        INVALID_ARGUMENTS_CODE,
    );

    let outside = TempWorkspace::new("read-reject-outside");
    let outside_file = outside.write("secret.txt", "secret");
    expect_error_code(
        &mut registry,
        "read_file",
        json!({"path": outside_file}),
        PATH_OUTSIDE_WORKSPACE_CODE,
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside_file, workspace.path("escape-link")).expect("outside symlink");
        expect_error_code(
            &mut registry,
            "read_file",
            json!({"path": "escape-link"}),
            PATH_OUTSIDE_WORKSPACE_CODE,
        );
    }
}

#[test]
fn read_file_rejects_malformed_arguments() {
    let workspace = TempWorkspace::new("read-malformed");
    workspace.write("src.txt", "alpha\n");
    let mut registry = registry_for(&workspace);

    for arguments in [
        json!({}),
        json!({"path": 5}),
        json!({"path": "src.txt", "start_line": -1}),
        json!({"path": "src.txt", "start_line": "1"}),
        json!({"path": "src.txt", "end_line": 1.5}),
        json!({"path": ""}),
    ] {
        expect_error_code(
            &mut registry,
            "read_file",
            arguments,
            INVALID_ARGUMENTS_CODE,
        );
    }

    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let tool = ReadFileTool::new(containment);
    let error = tool
        .execute(&json!(["not", "an", "object"]))
        .expect_err("non-object arguments rejected");
    assert_eq!(error.code, INVALID_ARGUMENTS_CODE);
}

#[test]
fn edit_file_applies_batch_edits_sequentially_and_atomically() {
    let workspace = TempWorkspace::new("edit-sequential");
    workspace.write("main.rs", "fn main() {\n    let x = 1;\n}\n");
    let mut registry = registry_for(&workspace);

    let summary = expect_ok(
        &mut registry,
        "edit_file",
        json!({
            "edits": [
                {"path": "main.rs", "target": "let x = 1;", "replacement": "let x = 2;"},
                {"path": "main.rs", "target": "let x = 2;", "replacement": "let x = 3;"}
            ]
        }),
    );
    assert_eq!(summary, "edited main.rs: 2 edit(s)");
    assert_eq!(
        workspace.read("main.rs"),
        "fn main() {\n    let x = 3;\n}\n"
    );

    let mut names: Vec<String> = std::fs::read_dir(workspace.root())
        .expect("read workspace dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, vec!["main.rs"], "no temporary write files remain");
}

#[test]
fn edit_file_edits_multiple_files_and_reports_each() {
    let workspace = TempWorkspace::new("edit-multi");
    workspace.write("a.txt", "alpha\n");
    workspace.write("b.txt", "beta\n");
    let mut registry = registry_for(&workspace);

    let summary = expect_ok(
        &mut registry,
        "edit_file",
        json!({
            "edits": [
                {"path": "b.txt", "target": "beta", "replacement": "BETA"},
                {"path": "a.txt", "target": "alpha", "replacement": "ALPHA"}
            ]
        }),
    );
    assert_eq!(summary, "edited a.txt: 1 edit(s)\nedited b.txt: 1 edit(s)");
    assert_eq!(workspace.read("a.txt"), "ALPHA\n");
    assert_eq!(workspace.read("b.txt"), "BETA\n");
}

#[test]
fn edit_file_rejects_non_unique_targets_with_not_unique_and_writes_nothing() {
    let workspace = TempWorkspace::new("edit-not-unique");
    workspace.write("dup.txt", "dup\nmiddle\ndup\n");
    let mut registry = registry_for(&workspace);

    let message = expect_error_code(
        &mut registry,
        "edit_file",
        json!({
            "edits": [
                {"path": "dup.txt", "target": "dup", "replacement": "changed"}
            ]
        }),
        NOT_UNIQUE_CODE,
    );
    assert!(
        message.contains("2"),
        "message names occurrence count: {message}"
    );
    assert_eq!(workspace.read("dup.txt"), "dup\nmiddle\ndup\n");
}

#[test]
fn edit_file_writes_nothing_when_any_edit_validation_fails() {
    let workspace = TempWorkspace::new("edit-no-partial");
    workspace.write("a.txt", "alpha\n");
    workspace.write("b.txt", "beta\nbeta\n");
    workspace.write("c.txt", "gamma\n");
    let mut registry = registry_for(&workspace);

    // Second edit to a different file fails uniqueness: first file untouched.
    expect_error_code(
        &mut registry,
        "edit_file",
        json!({
            "edits": [
                {"path": "a.txt", "target": "alpha", "replacement": "changed"},
                {"path": "b.txt", "target": "beta", "replacement": "x"}
            ]
        }),
        NOT_UNIQUE_CODE,
    );
    assert_eq!(workspace.read("a.txt"), "alpha\n");
    assert_eq!(workspace.read("b.txt"), "beta\nbeta\n");

    // Second edit target is missing: first file untouched.
    expect_error_code(
        &mut registry,
        "edit_file",
        json!({
            "edits": [
                {"path": "a.txt", "target": "alpha", "replacement": "changed"},
                {"path": "c.txt", "target": "absent", "replacement": "x"}
            ]
        }),
        TARGET_NOT_FOUND_CODE,
    );
    assert_eq!(workspace.read("a.txt"), "alpha\n");
    assert_eq!(workspace.read("c.txt"), "gamma\n");

    // Sequential validation on one file: a later failing edit discards the
    // earlier in-memory edit too.
    expect_error_code(
        &mut registry,
        "edit_file",
        json!({
            "edits": [
                {"path": "a.txt", "target": "alpha", "replacement": "changed"},
                {"path": "a.txt", "target": "absent", "replacement": "x"}
            ]
        }),
        TARGET_NOT_FOUND_CODE,
    );
    assert_eq!(workspace.read("a.txt"), "alpha\n");
}

#[test]
fn edit_file_rejects_missing_files_escapes_and_malformed_arguments() {
    let workspace = TempWorkspace::new("edit-reject");
    workspace.write("a.txt", "alpha\n");
    let mut registry = registry_for(&workspace);

    expect_error_code(
        &mut registry,
        "edit_file",
        json!({"edits": [{"path": "absent.txt", "target": "x", "replacement": "y"}]}),
        NOT_FOUND_CODE,
    );
    expect_error_code(
        &mut registry,
        "edit_file",
        json!({"edits": [{"path": "../outside.txt", "target": "x", "replacement": "y"}]}),
        PATH_OUTSIDE_WORKSPACE_CODE,
    );

    let outside = TempWorkspace::new("edit-reject-outside");
    let outside_file = outside.write("secret.txt", "secret");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside_file, workspace.path("escape-link")).expect("outside symlink");
        expect_error_code(
            &mut registry,
            "edit_file",
            json!({"edits": [{"path": "escape-link", "target": "secret", "replacement": "hacked"}]}),
            PATH_OUTSIDE_WORKSPACE_CODE,
        );
        assert_eq!(outside.read("secret.txt"), "secret");
    }

    for arguments in [
        json!({}),
        json!({"edits": []}),
        json!({"edits": "not-an-array"}),
        json!({"edits": [{"path": "a.txt", "target": "alpha"}]}),
        json!({"edits": [{"path": "a.txt", "target": "", "replacement": "y"}]}),
        json!({"edits": [{"path": "a.txt", "target": "alpha", "replacement": 1}]}),
        json!({"edits": [{"path": "", "target": "alpha", "replacement": "y"}]}),
        json!({"edits": ["not-an-object"]}),
    ] {
        expect_error_code(
            &mut registry,
            "edit_file",
            arguments,
            INVALID_ARGUMENTS_CODE,
        );
    }
    assert_eq!(workspace.read("a.txt"), "alpha\n");
}

#[test]
fn write_file_creates_parent_directories_and_overwrites_existing_files() {
    let workspace = TempWorkspace::new("write-create");
    let mut registry = registry_for(&workspace);

    let created = expect_ok(
        &mut registry,
        "write_file",
        json!({"path": "nested/dir/new.txt", "content": "hello\n"}),
    );
    assert_eq!(created, "wrote nested/dir/new.txt (6 bytes)");
    assert_eq!(workspace.read("nested/dir/new.txt"), "hello\n");

    let overwritten = expect_ok(
        &mut registry,
        "write_file",
        json!({"path": "nested/dir/new.txt", "content": "bye"}),
    );
    assert_eq!(overwritten, "wrote nested/dir/new.txt (3 bytes)");
    assert_eq!(workspace.read("nested/dir/new.txt"), "bye");

    let empty = expect_ok(
        &mut registry,
        "write_file",
        json!({"path": "empty.txt", "content": ""}),
    );
    assert_eq!(empty, "wrote empty.txt (0 bytes)");
    assert_eq!(workspace.read("empty.txt"), "");

    let mut names: Vec<String> = std::fs::read_dir(workspace.path("nested/dir"))
        .expect("read nested dir")
        .map(|entry| {
            entry
                .expect("dir entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    assert_eq!(names, vec!["new.txt"], "no temporary write files remain");
}

#[test]
fn write_file_rejects_traversal_symlink_escapes_and_directories() {
    let workspace = TempWorkspace::new("write-reject");
    std::fs::create_dir_all(workspace.path("adir")).expect("create directory");
    let mut registry = registry_for(&workspace);

    expect_error_code(
        &mut registry,
        "write_file",
        json!({"path": "../escape.txt", "content": "nope"}),
        PATH_OUTSIDE_WORKSPACE_CODE,
    );

    let outside = TempWorkspace::new("write-reject-outside");
    let outside_file = outside.write("secret.txt", "secret");
    expect_error_code(
        &mut registry,
        "write_file",
        json!({"path": outside_file, "content": "nope"}),
        PATH_OUTSIDE_WORKSPACE_CODE,
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(&outside_file, workspace.path("escape-file")).expect("outside file symlink");
        expect_error_code(
            &mut registry,
            "write_file",
            json!({"path": "escape-file", "content": "hacked"}),
            PATH_OUTSIDE_WORKSPACE_CODE,
        );
        assert_eq!(outside.read("secret.txt"), "secret");

        symlink(outside.root(), workspace.path("escape-dir")).expect("outside dir symlink");
        expect_error_code(
            &mut registry,
            "write_file",
            json!({"path": "escape-dir/new.txt", "content": "hacked"}),
            PATH_OUTSIDE_WORKSPACE_CODE,
        );
        assert!(!outside.path("new.txt").exists());

        symlink(
            workspace.path("missing-target.txt"),
            workspace.path("dangling-link"),
        )
        .expect("dangling symlink");
        expect_error_code(
            &mut registry,
            "write_file",
            json!({"path": "dangling-link", "content": "hacked"}),
            PATH_OUTSIDE_WORKSPACE_CODE,
        );
    }

    expect_error_code(
        &mut registry,
        "write_file",
        json!({"path": "adir", "content": "nope"}),
        INVALID_ARGUMENTS_CODE,
    );

    for arguments in [
        json!({}),
        json!({"path": "x.txt"}),
        json!({"path": "x.txt", "content": 5}),
        json!({"path": "", "content": "x"}),
        json!({"path": 5, "content": "x"}),
    ] {
        expect_error_code(
            &mut registry,
            "write_file",
            arguments,
            INVALID_ARGUMENTS_CODE,
        );
    }
}

#[test]
fn file_tools_dispatch_through_the_registry_with_schemas_and_truncation() {
    let workspace = TempWorkspace::new("file-registry");
    let mut registry = registry_for(&workspace);

    let schema_names: Vec<String> = registry
        .schemas()
        .into_iter()
        .map(|schema| schema.function.name)
        .collect();
    assert_eq!(schema_names, vec!["edit_file", "read_file", "write_file"]);
    for schema in registry.schemas() {
        assert_eq!(schema.kind, "function");
        assert_eq!(schema.function.parameters["type"], "object");
    }

    // Round trip through registry dispatch.
    expect_ok(
        &mut registry,
        "write_file",
        json!({"path": "round.txt", "content": "one\ntwo\n"}),
    );
    let read = expect_ok(&mut registry, "read_file", json!({"path": "round.txt"}));
    assert_eq!(read, "round.txt: lines 1-2 of 2\n1: one\n2: two\n");

    // Registry applies the configured head+tail truncation to tool output.
    let content: String = (1..=100).map(|line| format!("line {line}\n")).collect();
    workspace.write("big.txt", &content);
    let containment = WorkspaceContainment::new(workspace.root()).expect("containment");
    let mut capped = ToolRegistry::new(96);
    capped
        .register(Box::new(ReadFileTool::new(containment)))
        .expect("register read_file");
    let payload = dispatch(&mut capped, "read_file", json!({"path": "big.txt"}));
    assert!(payload.ok);
    assert!(payload.truncated);
    assert!(payload.content.len() <= 96, "len {}", payload.content.len());
    assert!(payload.content.contains("[truncated "));
    assert_eq!(payload.bytes, payload.content.len() as u64);

    // Structured failure envelope for a non-unique edit through the registry.
    workspace.write("dup.txt", "dup\ndup\n");
    let message = expect_error_code(
        &mut registry,
        "edit_file",
        json!({"edits": [{"path": "dup.txt", "target": "dup", "replacement": "x"}]}),
        NOT_UNIQUE_CODE,
    );
    assert!(!message.is_empty());
}
