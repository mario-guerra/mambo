//! Workspace-confined file tools: `read_file`, `edit_file`, and `write_file`.
//!
//! Every path is resolved through [`WorkspaceContainment`] before any read or
//! write, so escapes and symlink escapes fail closed with
//! `path_outside_workspace`. `read_file` follows the advisory-4 decision
//! recorded in `docs/verified-facts/t2-facts.md`: 1-based inclusive ranges,
//! invalid ranges return `range_out_of_bounds`, and valid ranges past EOF or
//! past [`READ_FILE_MAX_LINES`] are clipped. `edit_file` validates every edit
//! in memory (sequentially per file) before writing anything, rejects
//! non-unique targets with `not_unique`, and writes each changed file
//! atomically. `write_file` creates parent directories and overwrites inside
//! the workspace root.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};

use crate::gateway::{ChatTool, FunctionDefinition};
use crate::tools::{
    INVALID_ARGUMENTS_CODE, IO_ERROR_CODE, READ_FILE_MAX_LINES, Tool, ToolError,
    WorkspaceContainment, io_error,
};

/// Structured tool-error code for a `read_file` range that cannot return a
/// line.
pub const RANGE_OUT_OF_BOUNDS_CODE: &str = "range_out_of_bounds";
/// Structured tool-error code for an `edit_file` target that appears more than
/// once in the file.
pub const NOT_UNIQUE_CODE: &str = "not_unique";
/// Structured tool-error code for an `edit_file` target that does not appear
/// in the file.
pub const TARGET_NOT_FOUND_CODE: &str = "target_not_found";

/// Sequence number making temporary write paths unique within the process.
static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

/// `read_file`: numbered, 1-based inclusive line slices bounded by
/// [`READ_FILE_MAX_LINES`].
#[derive(Debug, Clone)]
pub struct ReadFileTool {
    containment: WorkspaceContainment,
}

impl ReadFileTool {
    /// Build a `read_file` tool confined to `containment`.
    #[must_use]
    pub fn new(containment: WorkspaceContainment) -> Self {
        Self { containment }
    }
}

impl Tool for ReadFileTool {
    fn name(&self) -> &str {
        "read_file"
    }

    fn schema(&self) -> ChatTool {
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "read_file".to_owned(),
                description: Some(
                    "Read a 1-based inclusive line range from a file inside the workspace."
                        .to_owned(),
                ),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Path inside the workspace root."
                        },
                        "start_line": {"type": "integer", "minimum": 1},
                        "end_line": {"type": "integer", "minimum": 1}
                    },
                    "required": ["path"],
                    "additionalProperties": false
                }),
            },
        }
    }

    fn execute(&self, arguments: &Value) -> Result<String, ToolError> {
        let object = arguments_object(arguments)?;
        let path = required_string(object, "path")?;
        if path.is_empty() {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                "field 'path' must not be empty",
            ));
        }
        let start_line = optional_usize(object, "start_line")?;
        let end_line = optional_usize(object, "end_line")?;

        let resolved = self.containment.resolve_existing(Path::new(&path))?;
        let content = read_text_file(&resolved, &path)?;
        let lines: Vec<&str> = content.lines().collect();
        let total = lines.len();

        let start = start_line.unwrap_or(1);
        let requested_end = end_line.unwrap_or(total);
        if start == 0 || requested_end == 0 || requested_end < start || start > total {
            return Err(ToolError::new(
                RANGE_OUT_OF_BOUNDS_CODE,
                format!(
                    "line range {start}-{requested_end} is out of bounds for {path} ({total} lines)"
                ),
            ));
        }

        let max_end = start.saturating_add(READ_FILE_MAX_LINES - 1);
        let end = requested_end.min(total).min(max_end);
        let clipped = end != requested_end;

        let mut output = String::new();
        if clipped {
            output.push_str(&format!(
                "{path}: lines {start}-{end} of {total} (clipped from {start}-{requested_end})\n"
            ));
        } else {
            output.push_str(&format!("{path}: lines {start}-{end} of {total}\n"));
        }
        for (offset, line) in lines[start - 1..end].iter().enumerate() {
            output.push_str(&format!("{}: {line}\n", start + offset));
        }
        Ok(output)
    }
}

/// One validated `edit_file` edit.
struct Edit {
    path: String,
    target: String,
    replacement: String,
}

/// `edit_file`: batch exact-target replacements with unique-target validation,
/// in-memory sequential validation, and atomic per-file writes.
#[derive(Debug, Clone)]
pub struct EditFileTool {
    containment: WorkspaceContainment,
}

impl EditFileTool {
    /// Build an `edit_file` tool confined to `containment`.
    #[must_use]
    pub fn new(containment: WorkspaceContainment) -> Self {
        Self { containment }
    }
}

impl Tool for EditFileTool {
    fn name(&self) -> &str {
        "edit_file"
    }

    fn schema(&self) -> ChatTool {
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "edit_file".to_owned(),
                description: Some(
                    "Apply exact target-to-replacement edits to files inside the workspace; every target must occur exactly once."
                        .to_owned(),
                ),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "edits": {
                            "type": "array",
                            "minItems": 1,
                            "items": {
                                "type": "object",
                                "properties": {
                                    "path": {"type": "string"},
                                    "target": {"type": "string"},
                                    "replacement": {"type": "string"}
                                },
                                "required": ["path", "target", "replacement"],
                                "additionalProperties": false
                            }
                        }
                    },
                    "required": ["edits"],
                    "additionalProperties": false
                }),
            },
        }
    }

    fn execute(&self, arguments: &Value) -> Result<String, ToolError> {
        let object = arguments_object(arguments)?;
        let edits = parse_edits(object)?;

        let mut contents: BTreeMap<PathBuf, String> = BTreeMap::new();
        let mut counts: BTreeMap<PathBuf, usize> = BTreeMap::new();
        let mut displays: BTreeMap<PathBuf, String> = BTreeMap::new();

        // Validate every edit in memory, sequentially per file, before any
        // write happens. A failure anywhere leaves the filesystem untouched.
        for edit in &edits {
            let resolved = self.containment.resolve_existing(Path::new(&edit.path))?;
            let current = match contents.get(&resolved) {
                Some(content) => content.clone(),
                None => read_text_file(&resolved, &edit.path)?,
            };
            let occurrences = current.matches(&edit.target).count();
            if occurrences == 0 {
                return Err(ToolError::new(
                    TARGET_NOT_FOUND_CODE,
                    format!("target not found in {}: {:?}", edit.path, edit.target),
                ));
            }
            if occurrences > 1 {
                return Err(ToolError::new(
                    NOT_UNIQUE_CODE,
                    format!(
                        "target appears {occurrences} times in {}; provide a target that occurs exactly once",
                        edit.path
                    ),
                ));
            }
            let updated = current.replacen(&edit.target, &edit.replacement, 1);
            contents.insert(resolved.clone(), updated);
            *counts.entry(resolved.clone()).or_insert(0) += 1;
            displays
                .entry(resolved)
                .or_insert_with(|| edit.path.clone());
        }

        for (resolved, content) in &contents {
            atomic_write(resolved, content.as_bytes())?;
        }

        let summary: Vec<String> = contents
            .keys()
            .map(|resolved| {
                let count = counts.get(resolved).copied().unwrap_or(0);
                let display = displays
                    .get(resolved)
                    .map_or_else(|| resolved.display().to_string(), String::clone);
                format!("edited {display}: {count} edit(s)")
            })
            .collect();
        Ok(summary.join("\n"))
    }
}

/// `write_file`: create or overwrite a file inside the workspace root,
/// creating parent directories as needed.
#[derive(Debug, Clone)]
pub struct WriteFileTool {
    containment: WorkspaceContainment,
}

impl WriteFileTool {
    /// Build a `write_file` tool confined to `containment`.
    #[must_use]
    pub fn new(containment: WorkspaceContainment) -> Self {
        Self { containment }
    }
}

impl Tool for WriteFileTool {
    fn name(&self) -> &str {
        "write_file"
    }

    fn schema(&self) -> ChatTool {
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "write_file".to_owned(),
                description: Some(
                    "Create or overwrite a file inside the workspace root, creating parent directories as needed."
                        .to_owned(),
                ),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "path": {"type": "string"},
                        "content": {"type": "string"}
                    },
                    "required": ["path", "content"],
                    "additionalProperties": false
                }),
            },
        }
    }

    fn execute(&self, arguments: &Value) -> Result<String, ToolError> {
        let object = arguments_object(arguments)?;
        let path = required_string(object, "path")?;
        if path.is_empty() {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                "field 'path' must not be empty",
            ));
        }
        let content = required_string(object, "content")?;

        let resolved = self.containment.resolve_for_create(Path::new(&path))?;
        if let Ok(metadata) = std::fs::symlink_metadata(&resolved)
            && metadata.is_dir()
        {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                format!("path {path} is a directory"),
            ));
        }
        if let Some(parent) = resolved.parent() {
            std::fs::create_dir_all(parent).map_err(|error| io_error(parent, &error))?;
        }
        atomic_write(&resolved, content.as_bytes())?;
        Ok(format!("wrote {path} ({} bytes)", content.len()))
    }
}

fn arguments_object(arguments: &Value) -> Result<&Map<String, Value>, ToolError> {
    arguments.as_object().ok_or_else(|| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "tool arguments must be a JSON object",
        )
    })
}

fn required_string(object: &Map<String, Value>, field: &str) -> Result<String, ToolError> {
    let value = object.get(field).ok_or_else(|| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("missing required field '{field}'"),
        )
    })?;
    value.as_str().map(str::to_owned).ok_or_else(|| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("field '{field}' must be a string"),
        )
    })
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

fn parse_edits(object: &Map<String, Value>) -> Result<Vec<Edit>, ToolError> {
    let raw = object
        .get("edits")
        .ok_or_else(|| ToolError::new(INVALID_ARGUMENTS_CODE, "missing required field 'edits'"))?;
    let array = raw
        .as_array()
        .ok_or_else(|| ToolError::new(INVALID_ARGUMENTS_CODE, "field 'edits' must be an array"))?;
    if array.is_empty() {
        return Err(ToolError::new(
            INVALID_ARGUMENTS_CODE,
            "field 'edits' must not be empty",
        ));
    }
    let mut edits = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let edit = item.as_object().ok_or_else(|| {
            ToolError::new(
                INVALID_ARGUMENTS_CODE,
                format!("edits[{index}] must be an object"),
            )
        })?;
        let path = edit_string(edit, "path", index)?;
        let target = edit_string(edit, "target", index)?;
        let replacement = edit_string(edit, "replacement", index)?;
        if path.is_empty() {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                format!("edits[{index}].path must not be empty"),
            ));
        }
        if target.is_empty() {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                format!("edits[{index}].target must not be empty"),
            ));
        }
        edits.push(Edit {
            path,
            target,
            replacement,
        });
    }
    Ok(edits)
}

fn edit_string(edit: &Map<String, Value>, field: &str, index: usize) -> Result<String, ToolError> {
    let value = edit.get(field).ok_or_else(|| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("edits[{index}] is missing required field '{field}'"),
        )
    })?;
    value.as_str().map(str::to_owned).ok_or_else(|| {
        ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("edits[{index}].{field} must be a string"),
        )
    })
}

fn read_text_file(resolved: &Path, display: &str) -> Result<String, ToolError> {
    let metadata = std::fs::metadata(resolved).map_err(|error| io_error(resolved, &error))?;
    if !metadata.is_file() {
        return Err(ToolError::new(
            INVALID_ARGUMENTS_CODE,
            format!("path {display} is not a regular file"),
        ));
    }
    std::fs::read_to_string(resolved).map_err(|error| {
        ToolError::new(
            IO_ERROR_CODE,
            format!("path {display} could not be read as UTF-8 text: {error}"),
        )
    })
}

/// Write `content` to `path` by writing a sibling temporary file and renaming
/// it over the target, so a reader never observes a partially written file.
fn atomic_write(path: &Path, content: &[u8]) -> Result<(), ToolError> {
    let parent = path.parent().ok_or_else(|| {
        ToolError::new(
            IO_ERROR_CODE,
            format!("path {} has no parent directory", path.display()),
        )
    })?;
    let file_name = path.file_name().ok_or_else(|| {
        ToolError::new(
            IO_ERROR_CODE,
            format!("path {} has no file name", path.display()),
        )
    })?;
    let sequence = NEXT_TEMP_FILE.fetch_add(1, Ordering::SeqCst);
    let temp_path = parent.join(format!(
        ".{}.mambo-tmp-{}-{sequence}",
        file_name.to_string_lossy(),
        std::process::id()
    ));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)?;
        file.write_all(content)?;
        file.sync_all()?;
        if let Ok(metadata) = std::fs::metadata(path) {
            std::fs::set_permissions(&temp_path, metadata.permissions())?;
        }
        std::fs::rename(&temp_path, path)?;
        Ok(())
    })();

    if write_result.is_err() {
        let _ = std::fs::remove_file(&temp_path);
    }
    write_result.map_err(|error| {
        ToolError::new(
            IO_ERROR_CODE,
            format!("path {} could not be written: {error}", path.display()),
        )
    })
}
