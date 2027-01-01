//! Per-session in-memory tool ledger for deterministic compaction.
//!
//! Every dispatched tool call appends one [`ToolLedgerEntry`] carrying the
//! tool name, parsed arguments, and the structured T2 [`ToolResultEnvelope`]
//! recorded for it. The ledger is the sole source for the pinned-state block:
//! it performs no I/O and uses sorted collections and insertion order so the
//! projection is reproducible for a given ledger snapshot.

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::redaction::Redactor;
use crate::tools::{ToolError, ToolResultEnvelope, ToolResultPayload};

/// Structured result code used when a T1 dispatch payload is plain text rather
/// than a T2 JSON envelope.
pub const UNSTRUCTURED_TOOL_ERROR_CODE: &str = "tool_error";
/// Tool name whose successful calls modify workspace paths.
const EDIT_FILE_TOOL: &str = "edit_file";
/// Tool name whose successful calls create or overwrite one workspace path.
const WRITE_FILE_TOOL: &str = "write_file";
/// Tool name whose outcomes are projected into the pinned state block.
const RUN_COMMAND_TOOL: &str = "run_command";

/// One tool call and its structured result as recorded in the session ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolLedgerEntry {
    /// Provider-assigned call identifier being answered.
    pub call_id: String,
    /// Tool name invoked by the model.
    pub tool: String,
    /// Parsed JSON arguments, or the raw argument string when malformed.
    pub arguments: Value,
    /// Structured result recorded for the call.
    pub result: ToolResultEnvelope,
}

impl ToolLedgerEntry {
    /// Build an entry from one T1 dispatch payload.
    ///
    /// JSON content that parses as a [`ToolResultEnvelope`] is recorded
    /// verbatim; plain T1 content is wrapped as a success or failure envelope
    /// so every entry has a structured result.
    #[must_use]
    pub fn from_payload(tool: &str, arguments: &str, payload: &ToolResultPayload) -> Self {
        let arguments =
            serde_json::from_str(arguments).unwrap_or_else(|_| Value::String(arguments.to_owned()));
        let result =
            serde_json::from_str::<ToolResultEnvelope>(&payload.content).unwrap_or_else(|_| {
                if payload.ok {
                    ToolResultEnvelope::success(&payload.content)
                } else {
                    ToolResultEnvelope::failure(UNSTRUCTURED_TOOL_ERROR_CODE, &payload.content)
                }
            });
        Self {
            call_id: payload.call_id.clone(),
            tool: tool.to_owned(),
            arguments,
            result,
        }
    }

    /// Return a copy with every secret occurrence redacted from all strings.
    #[must_use]
    pub fn redacted(&self, redactor: &Redactor) -> Self {
        let mut arguments = self.arguments.clone();
        redactor.redact_value(&mut arguments);
        let result = ToolResultEnvelope {
            ok: self.result.ok,
            content: self
                .result
                .content
                .as_deref()
                .map(|content| redactor.redact(content)),
            error: self.result.error.as_ref().map(|error| ToolError {
                code: redactor.redact(&error.code),
                message: redactor.redact(&error.message),
            }),
        };
        Self {
            call_id: redactor.redact(&self.call_id),
            tool: redactor.redact(&self.tool),
            arguments,
            result,
        }
    }
}

/// One `run_command` outcome projected into the pinned state block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandOutcome {
    /// Shell-free argv recorded for the command.
    pub argv: Vec<String>,
    /// Whether the command succeeded.
    pub ok: bool,
    /// Result text (or structured error text) recorded for the command.
    pub outcome: String,
}

/// Per-session in-memory ledger of tool entries appended after each tool call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolLedger {
    entries: Vec<ToolLedgerEntry>,
}

impl ToolLedger {
    /// Build an empty session ledger.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Append one recorded tool entry.
    pub fn append(&mut self, entry: ToolLedgerEntry) {
        self.entries.push(entry);
    }

    /// Parse a T1 dispatch payload and append it to the ledger.
    pub fn record_payload(&mut self, tool: &str, arguments: &str, payload: &ToolResultPayload) {
        self.append(ToolLedgerEntry::from_payload(tool, arguments, payload));
    }

    /// All recorded entries in call order.
    #[must_use]
    pub fn entries(&self) -> &[ToolLedgerEntry] {
        &self.entries
    }

    /// Number of recorded entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether no tool call has been recorded yet.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Sorted, deduplicated paths modified by successful `edit_file` and
    /// `write_file` calls.
    #[must_use]
    pub fn modified_files(&self) -> Vec<String> {
        let mut files = BTreeSet::new();
        for entry in &self.entries {
            if !entry.result.ok {
                continue;
            }
            match entry.tool.as_str() {
                WRITE_FILE_TOOL => {
                    if let Some(path) = entry.arguments.get("path").and_then(Value::as_str) {
                        files.insert(path.to_owned());
                    }
                }
                EDIT_FILE_TOOL => {
                    let Some(edits) = entry.arguments.get("edits").and_then(Value::as_array) else {
                        continue;
                    };
                    for edit in edits {
                        if let Some(path) = edit.get("path").and_then(Value::as_str) {
                            files.insert(path.to_owned());
                        }
                    }
                }
                _ => {}
            }
        }
        files.into_iter().collect()
    }

    /// Up to the most recent `limit` `run_command` outcomes in chronological
    /// call order.
    #[must_use]
    pub fn recent_run_command_outcomes(&self, limit: usize) -> Vec<CommandOutcome> {
        if limit == 0 {
            return Vec::new();
        }
        let mut outcomes: Vec<CommandOutcome> = self
            .entries
            .iter()
            .filter(|entry| entry.tool == RUN_COMMAND_TOOL)
            .map(|entry| {
                let argv = entry
                    .arguments
                    .get("argv")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                let outcome = match (&entry.result.content, &entry.result.error) {
                    (Some(content), _) => content.clone(),
                    (None, Some(error)) => format!("{}: {}", error.code, error.message),
                    (None, None) => String::new(),
                };
                CommandOutcome {
                    argv,
                    ok: entry.result.ok,
                    outcome,
                }
            })
            .collect();
        if outcomes.len() > limit {
            let drain = outcomes.len() - limit;
            outcomes.drain(..drain);
        }
        outcomes
    }
}
