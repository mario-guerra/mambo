//! SALSA-3-42 live agent transcript tail — the `stage_transcripts` reads
//! plus the pure line presentation.
//!
//! The stage runner streams redacted agent stdout into the append-only
//! `stage_transcripts` table while a probabilistic stage runs; this
//! module renders its tail. Two SELECT-only reads on the dashboard's
//! session-read-only pool (the same posture as every other read): one
//! batched links query per detail-page render over exactly the rendered
//! run ids, and one bounded tail query per transcript page. Both are
//! capability-gated on the orchestration tables existing (`to_regclass`,
//! the `runs` crate precedent), so schemas predating the execution plane
//! render the existing layout unchanged. Everything else is pure in its
//! arguments: the minimal line classifier (ticket §2.5) never errors —
//! an unparseable line renders raw.

use std::collections::HashMap;

use sqlx::{PgPool, Row};

/// Transcript tail window: the page renders at most this many of the
/// most recent chunks (tail-first), keeping the page bounded no matter
/// how loud the stage was.
pub(crate) const TAIL_CHUNK_LIMIT: i64 = 200;

/// Capability probe (`runs` crate precedent): both orchestration tables
/// must exist before any transcript read — scratch schemas predating the
/// execution plane (or SALSA-3-42) take the empty path, never an error.
const CAPABILITY_SQL: &str = "SELECT \
     (pg_catalog.to_regclass('public.stage_transcripts') IS NOT NULL) AS has_stage_transcripts, \
     (pg_catalog.to_regclass('public.execution_operations') IS NOT NULL) \
     AS has_execution_operations";

/// The one batched links query per detail-page render (ticket §2.6):
/// every stage with persisted transcript chunks for the page's run ids,
/// labeled from its `execution_operations` row when one exists (LEFT
/// JOIN: a transcript whose operation row is missing still links).
/// `stage_transcripts` ids are TEXT by schema design; the operation ids
/// are UUID, so the join casts the UUID side — a cast that never fails.
const LINKS_SQL: &str = "SELECT t.request_id, t.stage_id, \
     COALESCE(o.stage_name, 'stage') AS stage_name, \
     COALESCE(o.attempt, 0)::bigint AS attempt, \
     COALESCE(o.state <> 'completed', FALSE) AS open, \
     COUNT(*)::bigint AS chunks \
     FROM stage_transcripts t \
     LEFT JOIN execution_operations o \
       ON o.request_id::text = t.request_id AND o.stage_id::text = t.stage_id \
     WHERE t.request_id = ANY($1) \
     GROUP BY t.request_id, t.stage_id, o.stage_name, o.attempt, o.state \
     ORDER BY MIN(t.captured_at) ASC, t.stage_id ASC";

/// The bounded tail read (ticket §2.5/§2.6): the most recent chunks by
/// descending `seq`, plus the total chunk count for the window note.
/// The caller reverses the window back into chronological order.
const TAIL_SQL: &str = "SELECT seq, content, COUNT(*) OVER ()::bigint AS total \
     FROM stage_transcripts WHERE request_id = $1 AND stage_id = $2 \
     ORDER BY seq DESC LIMIT $3";

/// The transcript page's stage label and open/closed state from the
/// stage's `execution_operations` row (UUID ids, cast as in the join).
const STAGE_STATE_SQL: &str = "SELECT stage_name, attempt::bigint AS attempt, \
     (state <> 'completed') AS open \
     FROM execution_operations \
     WHERE request_id::text = $1 AND stage_id::text = $2 \
     ORDER BY attempt DESC LIMIT 1";

/// Whether the connected schema carries the transcript surface.
pub(crate) async fn transcript_capability(pool: &PgPool) -> Result<bool, sqlx::Error> {
    let row = sqlx::query(CAPABILITY_SQL).fetch_one(pool).await?;
    Ok(row.try_get("has_stage_transcripts")? && row.try_get("has_execution_operations")?)
}

/// One transcript link on the run detail page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptLink {
    pub(crate) stage_id: String,
    pub(crate) stage_name: String,
    pub(crate) attempt: i64,
    pub(crate) open: bool,
    pub(crate) chunks: i64,
}

/// Fetches the transcript links for `request_ids`, grouped by run id.
/// One batched SELECT for the whole set after the capability probe; zero
/// queries when the set is empty; empty map when the schema predates the
/// transcript surface.
pub(crate) async fn transcript_links(
    pool: &PgPool,
    request_ids: &[String],
) -> Result<HashMap<String, Vec<TranscriptLink>>, sqlx::Error> {
    if request_ids.is_empty() || !transcript_capability(pool).await? {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(LINKS_SQL)
        .bind(request_ids)
        .fetch_all(pool)
        .await?;
    let mut grouped: HashMap<String, Vec<TranscriptLink>> = HashMap::new();
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let link = TranscriptLink {
            stage_id: row.try_get("stage_id")?,
            stage_name: row.try_get("stage_name")?,
            attempt: row.try_get("attempt")?,
            open: row.try_get("open")?,
            chunks: row.try_get("chunks")?,
        };
        grouped.entry(request_id).or_default().push(link);
    }
    Ok(grouped)
}

/// The transcript page's data: the stage label/state and the tail window
/// (chronological order within the window, which holds the *newest*
/// chunks). `None` when neither an operation row nor any transcript
/// chunk exists for `(request_id, stage_id)` — the route 404s rather
/// than render an empty claim.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TranscriptTail {
    pub(crate) stage_name: String,
    pub(crate) attempt: i64,
    pub(crate) open: bool,
    /// Total persisted chunks (the window may be smaller).
    pub(crate) total_chunks: i64,
    /// The newest `TAIL_CHUNK_LIMIT` chunks in chronological order.
    pub(crate) chunks: Vec<(i64, String)>,
}

/// Reads the bounded transcript tail plus the stage's open/closed state.
pub(crate) async fn transcript_tail(
    pool: &PgPool,
    request_id: &str,
    stage_id: &str,
) -> Result<Option<TranscriptTail>, sqlx::Error> {
    if !transcript_capability(pool).await? {
        return Ok(None);
    }
    let stage = sqlx::query(STAGE_STATE_SQL)
        .bind(request_id)
        .bind(stage_id)
        .fetch_optional(pool)
        .await?;
    let rows = sqlx::query(TAIL_SQL)
        .bind(request_id)
        .bind(stage_id)
        .bind(TAIL_CHUNK_LIMIT)
        .fetch_all(pool)
        .await?;
    if stage.is_none() && rows.is_empty() {
        return Ok(None);
    }
    let total_chunks = rows.first().map_or(Ok(0), |row| row.try_get("total"))?;
    let mut chunks = Vec::with_capacity(rows.len());
    for row in rows.iter().rev() {
        chunks.push((row.try_get("seq")?, row.try_get::<String, _>("content")?));
    }
    let (stage_name, attempt, open) = match &stage {
        Some(row) => (
            row.try_get("stage_name")?,
            row.try_get("attempt")?,
            row.try_get("open")?,
        ),
        // A transcript without an operation row (possible orderings
        // around attempt bookkeeping) still renders; it cannot be
        // declared closed, so it keeps refreshing.
        None => ("stage".to_owned(), 0, true),
    };
    Ok(Some(TranscriptTail {
        stage_name,
        attempt,
        open,
        total_chunks,
        chunks,
    }))
}

// ---------------------------------------------------------------------------
// Pure line presentation (ticket §2.5): minimal parsing of the two pinned
// harness narrations — assistant text as text, tool use summarized one
// per line, raw JSON behind <details>, unparseable lines raw, never an
// error.
// ---------------------------------------------------------------------------

/// Display cap per summarized line — presentation only; storage is
/// already redacted and bounded upstream.
const LINE_DISPLAY_CHARS: usize = 400;

/// One display line within an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptLine {
    /// CSS class: `text` (assistant prose), `tool` (tool-use summary),
    /// `meta` (recognized non-content event), or `raw` (unparseable).
    pub(crate) kind: &'static str,
    pub(crate) text: String,
}

/// One source transcript line: its display lines plus — when the line
/// parsed as JSON — the original raw line behind a `<details>` element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptEntry {
    pub(crate) lines: Vec<TranscriptLine>,
    pub(crate) raw_json: Option<String>,
}

fn clip(text: &str) -> String {
    if text.chars().count() <= LINE_DISPLAY_CHARS {
        text.to_owned()
    } else {
        let clipped: String = text.chars().take(LINE_DISPLAY_CHARS).collect();
        format!("{clipped}…")
    }
}

fn text_lines(kind: &'static str, text: &str, into: &mut Vec<TranscriptLine>) {
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        into.push(TranscriptLine {
            kind,
            text: clip(line),
        });
    }
}

/// Tool-use summary: tool name + the first line of its input. Prefers
/// the conventional `command` string; falls back to the compact input.
fn tool_line(name: &str, input: &serde_json::Value) -> TranscriptLine {
    let detail = input
        .get("command")
        .and_then(serde_json::Value::as_str)
        .map_or_else(|| input.to_string(), ToOwned::to_owned);
    let first = detail.lines().next().unwrap_or("");
    TranscriptLine {
        kind: "tool",
        text: clip(&format!("{name}: {first}")),
    }
}

/// Classifies one source line (pure, infallible). Claude Code
/// `stream-json` assistant messages and Codex CLI JSONL `msg` events get
/// friendly lines; any other valid JSON object becomes a labeled `meta`
/// line (raw behind `<details>`); anything unparseable renders raw.
pub(crate) fn classify_line(line: &str) -> TranscriptEntry {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return TranscriptEntry {
            lines: vec![TranscriptLine {
                kind: "raw",
                text: clip(line),
            }],
            raw_json: None,
        };
    };
    if !value.is_object() {
        return TranscriptEntry {
            lines: vec![TranscriptLine {
                kind: "raw",
                text: clip(line),
            }],
            raw_json: None,
        };
    }
    let mut lines = Vec::new();
    // Claude Code stream-json: assistant messages carry a content array
    // of text and tool_use items.
    if value.get("type").and_then(serde_json::Value::as_str) == Some("assistant") {
        let content = value
            .pointer("/message/content")
            .and_then(serde_json::Value::as_array);
        for item in content.into_iter().flatten() {
            match item.get("type").and_then(serde_json::Value::as_str) {
                Some("text") => {
                    if let Some(text) = item.get("text").and_then(serde_json::Value::as_str) {
                        text_lines("text", text, &mut lines);
                    }
                }
                Some("tool_use") => {
                    let name = item
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("tool");
                    let input = item.get("input").cloned().unwrap_or(serde_json::json!({}));
                    lines.push(tool_line(name, &input));
                }
                _ => {}
            }
        }
    }
    // Codex CLI JSONL: events under a `msg` object with a `type` tag.
    if let Some(message) = value.get("msg").filter(|message| message.is_object()) {
        match message.get("type").and_then(serde_json::Value::as_str) {
            Some("agent_message") => {
                if let Some(text) = message.get("message").and_then(serde_json::Value::as_str) {
                    text_lines("text", text, &mut lines);
                }
            }
            Some("exec_command_begin") => {
                let command = message
                    .get("command")
                    .and_then(serde_json::Value::as_array)
                    .map(|argv| {
                        argv.iter()
                            .filter_map(serde_json::Value::as_str)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                lines.push(tool_line(
                    "exec",
                    &serde_json::json!({ "command": command }),
                ));
            }
            _ => {}
        }
    }
    if lines.is_empty() {
        // A valid JSON object we do not summarize: a labeled meta line,
        // full line behind <details>.
        let label = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .or_else(|| {
                value
                    .pointer("/msg/type")
                    .and_then(serde_json::Value::as_str)
            })
            .unwrap_or("json");
        lines.push(TranscriptLine {
            kind: "meta",
            text: clip(label),
        });
    }
    TranscriptEntry {
        lines,
        raw_json: Some(line.to_owned()),
    }
}

/// Renders the tail window into display entries, newest source line
/// first (tail-first, ticket §2.5): the operator sees the latest
/// activity without scrolling, and each refresh keeps it on top.
pub(crate) fn tail_entries(chunks: &[(i64, String)]) -> Vec<TranscriptEntry> {
    chunks
        .iter()
        .flat_map(|(_, content)| content.lines())
        .filter(|line| !line.trim().is_empty())
        .map(classify_line)
        .rev()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_assistant_text_renders_as_text_lines() {
        let entry = classify_line(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Reading the ticket.\nThen editing."}]}}"#,
        );
        assert_eq!(
            entry.lines,
            vec![
                TranscriptLine {
                    kind: "text",
                    text: "Reading the ticket.".to_owned()
                },
                TranscriptLine {
                    kind: "text",
                    text: "Then editing.".to_owned()
                },
            ]
        );
        assert!(entry.raw_json.is_some(), "raw JSON stays reachable");
    }

    #[test]
    fn claude_tool_use_summarizes_name_and_first_input_line() {
        let entry = classify_line(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{"command":"cargo test\ncargo fmt"}}]}}"#,
        );
        assert_eq!(entry.lines.len(), 1, "one line per tool use");
        assert_eq!(entry.lines[0].kind, "tool");
        assert_eq!(entry.lines[0].text, "Bash: cargo test");
    }

    #[test]
    fn codex_agent_message_and_exec_summarize() {
        let message =
            classify_line(r#"{"id":"1","msg":{"type":"agent_message","message":"Done."}}"#);
        assert_eq!(
            message.lines,
            vec![TranscriptLine {
                kind: "text",
                text: "Done.".to_owned()
            }]
        );
        let exec = classify_line(
            r#"{"id":"2","msg":{"type":"exec_command_begin","command":["bash","-lc","ls"]}}"#,
        );
        assert_eq!(exec.lines[0].kind, "tool");
        assert_eq!(exec.lines[0].text, "exec: bash -lc ls");
    }

    #[test]
    fn unrecognized_json_is_a_labeled_meta_line_with_raw_behind_details() {
        let entry = classify_line(r#"{"type":"system","subtype":"init"}"#);
        assert_eq!(entry.lines[0].kind, "meta");
        assert_eq!(entry.lines[0].text, "system");
        assert_eq!(
            entry.raw_json.as_deref(),
            Some(r#"{"type":"system","subtype":"init"}"#)
        );
    }

    #[test]
    fn unparseable_lines_render_raw_and_never_error() {
        for line in ["plain progress text", "{cut-off json", "[1,2,3]"] {
            let entry = classify_line(line);
            assert_eq!(entry.lines[0].kind, "raw");
            assert_eq!(entry.lines[0].text, line);
            assert_eq!(entry.raw_json, None);
        }
    }

    #[test]
    fn tail_entries_render_newest_line_first() {
        let chunks = vec![
            (0_i64, "first\nsecond".to_owned()),
            (1_i64, "third".to_owned()),
        ];
        let entries = tail_entries(&chunks);
        let texts: Vec<&str> = entries
            .iter()
            .map(|entry| entry.lines[0].text.as_str())
            .collect();
        assert_eq!(texts, ["third", "second", "first"], "tail-first");
    }

    #[test]
    fn over_long_lines_are_clipped_for_display_only() {
        let long = "y".repeat(LINE_DISPLAY_CHARS + 50);
        let entry = classify_line(&long);
        assert_eq!(
            entry.lines[0].text.chars().count(),
            LINE_DISPLAY_CHARS + 1,
            "clipped with an ellipsis"
        );
    }

    #[test]
    fn links_sql_is_one_batched_capability_gated_select() {
        assert!(LINKS_SQL.starts_with("SELECT "));
        assert!(!LINKS_SQL.contains(';'), "a single statement");
        assert!(LINKS_SQL.contains("FROM stage_transcripts"));
        assert!(LINKS_SQL.contains("WHERE t.request_id = ANY($1)"));
        assert!(
            LINKS_SQL.contains("LEFT JOIN execution_operations"),
            "a transcript without an operation row still links"
        );
        for sql in [LINKS_SQL, TAIL_SQL, STAGE_STATE_SQL, CAPABILITY_SQL] {
            assert!(sql.starts_with("SELECT "), "SELECT-only read model");
            for verb in ["INSERT", "UPDATE", "DELETE", "ALTER", "DROP"] {
                assert!(!sql.contains(verb), "{verb} must not appear");
            }
        }
    }

    #[test]
    fn tail_sql_is_bounded_and_tail_first() {
        assert!(TAIL_SQL.contains("ORDER BY seq DESC"), "newest chunks");
        assert!(TAIL_SQL.contains("LIMIT $3"), "bounded page size");
    }
}
