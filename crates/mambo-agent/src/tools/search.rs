//! Workspace-confined regex search tool: `search_files`.
//!
//! Uses the `regex` crate only (never shells out to `rg` or `node`), bounds
//! the number of matches at [`SEARCH_FILES_MAX_MATCHES`], and bounds each
//! matched line preview at [`SEARCH_FILES_MAX_LINE_BYTES`] using head+tail
//! truncation.

use std::path::{Path, PathBuf};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::gateway::{ChatTool, FunctionDefinition};
use crate::tools::list::{collect_regular_files, relative_display};
use crate::tools::{
    INVALID_ARGUMENTS_CODE, SEARCH_FILES_MAX_LINE_BYTES, SEARCH_FILES_MAX_MATCHES, Tool, ToolError,
    WorkspaceContainment, io_error, truncate_head_tail,
};

/// Structured tool-error code for a `search_files` pattern that does not
/// compile.
pub const INVALID_REGEX_CODE: &str = "invalid_regex";

/// `search_files`: line-oriented regex search with bounded matches and line
/// previews.
#[derive(Debug, Clone)]
pub struct SearchFilesTool {
    containment: WorkspaceContainment,
}

impl SearchFilesTool {
    /// Build a `search_files` tool confined to `containment`.
    #[must_use]
    pub fn new(containment: WorkspaceContainment) -> Self {
        Self { containment }
    }
}

impl Tool for SearchFilesTool {
    fn name(&self) -> &str {
        "search_files"
    }

    fn schema(&self) -> ChatTool {
        ChatTool {
            kind: "function".to_owned(),
            function: FunctionDefinition {
                name: "search_files".to_owned(),
                description: Some(
                    "Search workspace files with a regular expression, returning bounded path:line: preview matches."
                        .to_owned(),
                ),
                parameters: json!({
                    "type": "object",
                    "properties": {
                        "pattern": {
                            "type": "string",
                            "description": "Regular expression compiled with the regex crate."
                        },
                        "path": {
                            "type": "string",
                            "description": "Optional file or directory inside the workspace root; defaults to the root."
                        },
                        "max_matches": {"type": "integer", "minimum": 1}
                    },
                    "required": ["pattern"],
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
        let pattern = object
            .get("pattern")
            .ok_or_else(|| {
                ToolError::new(INVALID_ARGUMENTS_CODE, "missing required field 'pattern'")
            })?
            .as_str()
            .ok_or_else(|| {
                ToolError::new(INVALID_ARGUMENTS_CODE, "field 'pattern' must be a string")
            })?
            .to_owned();
        let regex = Regex::new(&pattern).map_err(|error| {
            ToolError::new(
                INVALID_REGEX_CODE,
                format!("invalid regex pattern {pattern:?}: {error}"),
            )
        })?;
        let max_matches = match optional_usize(object, "max_matches")? {
            Some(0) => {
                return Err(ToolError::new(
                    INVALID_ARGUMENTS_CODE,
                    "field 'max_matches' must be greater than zero",
                ));
            }
            Some(requested) => requested.min(SEARCH_FILES_MAX_MATCHES),
            None => SEARCH_FILES_MAX_MATCHES,
        };
        let search_root = match object.get("path") {
            None | Some(Value::Null) => self.containment.root().to_path_buf(),
            Some(value) => {
                let raw = value.as_str().ok_or_else(|| {
                    ToolError::new(INVALID_ARGUMENTS_CODE, "field 'path' must be a string")
                })?;
                self.containment.resolve_existing(Path::new(raw))?
            }
        };

        let files: Vec<PathBuf> = if search_root.is_file() {
            vec![search_root]
        } else if search_root.is_dir() {
            collect_regular_files(self.containment.root(), &search_root, &[])?
                .into_iter()
                .map(|(_, path)| path)
                .collect()
        } else {
            return Err(ToolError::new(
                INVALID_ARGUMENTS_CODE,
                format!(
                    "path {} is not a regular file or directory",
                    search_root.display()
                ),
            ));
        };

        let mut matches = Vec::new();
        'files: for file in files {
            let bytes = std::fs::read(&file).map_err(|error| io_error(&file, &error))?;
            let Ok(content) = String::from_utf8(bytes) else {
                // Binary files are not text-searchable; skip them rather than
                // failing the whole search.
                continue;
            };
            let relative = relative_display(self.containment.root(), &file);
            for (index, line) in content.lines().enumerate() {
                if regex.is_match(line) {
                    let preview = truncate_head_tail(line, SEARCH_FILES_MAX_LINE_BYTES);
                    matches.push(format!("{relative}:{}: {preview}", index + 1));
                    if matches.len() >= max_matches {
                        break 'files;
                    }
                }
            }
        }
        Ok(matches.join("\n"))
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
