//! Workspace-confined directory listing tool: `list_files`.
//!
//! Lists regular files under the workspace root in deterministic lexicographic
//! order, ignoring `.git`, `target`, and `node_modules` directories by default
//! and filtering with `globset` through [`compile_glob_matcher`] when a `glob`
//! argument is supplied.

use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value, json};

use crate::gateway::{ChatTool, FunctionDefinition};
use crate::tools::{
    INVALID_ARGUMENTS_CODE, LIST_FILES_MAX_ENTRIES, Tool, ToolError, WorkspaceContainment,
    compile_glob_matcher, io_error,
};

/// Directory names skipped by `list_files` by default.
pub const LIST_FILES_DEFAULT_IGNORES: [&str; 3] = [".git", "target", "node_modules"];

/// `list_files`: deterministic lexicographic listing of workspace files with
/// default directory ignores and an optional `globset` filter.
#[derive(Debug, Clone)]
pub struct ListFilesTool {
    containment: WorkspaceContainment,
}

impl ListFilesTool {
    /// Build a `list_files` tool confined to `containment`.
    #[must_use]
    pub fn new(containment: WorkspaceContainment) -> Self {
        Self { containment }
    }
}

impl Tool for ListFilesTool {
    fn name(&self) -> &str {
        "list_files"
    }

    fn schema(&self) -> ChatTool {
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "list_files".to_owned(),
                description: Some(
                    "List files inside the workspace root in lexicographic order, ignoring .git, target, and node_modules by default."
                        .to_owned(),
                ),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "glob": {
                            "type": "string",
                            "description": "Optional glob filter applied to workspace-relative paths."
                        },
                        "max_entries": {"type": "integer", "minimum": 1}
                    },
                    "additionalProperties": false
                }),
            },
        }
    }

    fn execute(&self, arguments: &Value) -> Result<String, ToolError> {
        let object = arguments.as_object().ok_or_else(|| {
            ToolError::new(
                INVALID_ARGUMENTS_CODE,
                "tool arguments must be a JSON object",
            )
        })?;
        let matcher = match object.get("glob") {
            None | Some(Value::Null) => None,
            Some(value) => {
                let pattern = value.as_str().ok_or_else(|| {
                    ToolError::new(INVALID_ARGUMENTS_CODE, "field 'glob' must be a string")
                })?;
                Some(compile_glob_matcher(pattern)?)
            }
        };
        let max_entries = match optional_usize(object, "max_entries")? {
            Some(0) => {
                return Err(ToolError::new(
                    INVALID_ARGUMENTS_CODE,
                    "field 'max_entries' must be greater than zero",
                ));
            }
            Some(requested) => requested.min(LIST_FILES_MAX_ENTRIES),
            None => LIST_FILES_MAX_ENTRIES,
        };

        let root = self.containment.root();
        let mut entries = collect_regular_files(root, root, &LIST_FILES_DEFAULT_IGNORES)?;
        if let Some(matcher) = &matcher {
            entries.retain(|(relative, _)| matcher.is_match(relative));
        }
        entries.truncate(max_entries);
        Ok(entries
            .into_iter()
            .map(|(relative, _)| relative)
            .collect::<Vec<_>>()
            .join("\n"))
    }
}

fn optional_usize(object: &Map<String, Value>, field: &str) -> Result<Option<usize>, ToolError> {
    let Some(value) = object.get(field) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let number = value.as_u64().ok_or_else(|| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("field '{field}' must be a non-negative integer"),
        )
    })?;
    let converted = usize::try_from(number).map_err(|_| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("field '{field}' is too large"),
        )
    })?;
    Ok(Some(converted))
}

/// Collect regular files under `start` (inside `root`), skipping symlinks and
/// any directory whose name is in `ignored_dirs`, sorted lexicographically by
/// workspace-relative slash-separated path.
pub(crate) fn collect_regular_files(
    root: &Path,
    start: &Path,
    ignored_dirs: &[&str],
) -> Result<Vec<(String, PathBuf)>, ToolError> {
    let mut files = Vec::new();
    collect_dir(root, start, ignored_dirs, &mut files)?;
    files.sort_by(|left, right| left.0.cmp(&right.0));
    Ok(files)
}

fn collect_dir(
    root: &Path,
    dir: &Path,
    ignored_dirs: &[&str],
    files: &mut Vec<(String, PathBuf)>,
) -> Result<(), ToolError> {
    let entries = std::fs::read_dir(dir).map_err(|error| io_error(dir, &error))?;
    for entry in entries {
        let entry = entry.map_err(|error| io_error(dir, &error))?;
        let file_type = entry
            .file_type()
            .map_err(|error| io_error(&entry.path(), &error))?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if ignored_dirs.iter().any(|ignored| *ignored == name.as_ref()) {
                continue;
            }
            collect_dir(root, &path, ignored_dirs, files)?;
        } else if file_type.is_file() {
            files.push((relative_display(root, &path), path));
        }
    }
    Ok(())
}

/// Render `path` relative to `root` with `/` separators.
pub(crate) fn relative_display(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(relative) => relative
            .components()
            .filter_map(|component| match component {
                Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}
