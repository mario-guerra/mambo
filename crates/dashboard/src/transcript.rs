//! SALSA-3-42 live agent transcript tail — the `stage_transcripts` reads
//! plus the pure line presentation, extended (MAMBO-8163-02-F3) with the
//! cursor page the JSON route tails with.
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

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Transcript tail window: the page renders at most this many of the
/// most recent chunks (tail-first), keeping the page bounded no matter
/// how loud the stage was.
pub const TAIL_CHUNK_LIMIT: i64 = 200;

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
/// JOIN: a transcript whose operation row is missing still links, with
/// NULL label columns — program-chain stages write no operation rows, so
/// the view layer resolves their labels from the chain's stage records
/// instead of this query inventing a name or a closed state).
/// `stage_transcripts` ids are TEXT by schema design; the operation ids
/// are UUID, so the join casts the UUID side — a cast that never fails.
const LINKS_SQL: &str = "SELECT t.request_id, t.stage_id, \
     o.stage_name AS stage_name, \
     o.attempt::bigint AS attempt, \
     (o.state <> 'completed') AS open, \
     COUNT(*)::bigint AS chunks, \
     (EXTRACT(epoch FROM MIN(t.captured_at)) * 1000000)::bigint AS first_captured_at_us, \
     (EXTRACT(epoch FROM MAX(t.captured_at)) * 1000000)::bigint AS last_captured_at_us \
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
pub async fn transcript_capability(pool: &PgPool) -> Result<bool, sqlx::Error> {
    let row = sqlx::query(CAPABILITY_SQL).fetch_one(pool).await?;
    Ok(row.try_get("has_stage_transcripts")? && row.try_get("has_execution_operations")?)
}

/// The cursor page read (MAMBO-8163-02-F3): the chunks strictly after the
/// cursor, oldest first, bounded by the same 200-chunk page limit. The
/// absent cursor is the `i64::MIN` sentinel bound into the one SQL text,
/// so "start of the transcript" and "after seq N" are the same statement
/// (`seq >= 0` by schema, so every chunk is past the sentinel).
const PAGE_SQL: &str = "SELECT seq, content FROM stage_transcripts \
     WHERE request_id = $1 AND stage_id = $2 AND seq > $3 \
     ORDER BY seq ASC LIMIT 200";

/// The stage's label and terminal marker plus its total chunk count, in
/// exactly one row: the single-row anchor keeps the count even when the
/// stage wrote no `execution_operations` row (planning-plane transcripts)
/// or the cursor page came back empty. `state = 'completed'` is the
/// schema's terminal marker — the page's fullness never decides closure.
const PAGE_STATE_SQL: &str = "SELECT o.stage_name, o.attempt::bigint AS attempt, \
     (o.state <> 'completed') AS open, \
     (SELECT COUNT(*)::bigint FROM stage_transcripts t \
       WHERE t.request_id = $1 AND t.stage_id = $2) AS total_chunks \
     FROM (SELECT 1) AS anchor \
     LEFT JOIN LATERAL ( \
       SELECT stage_name, attempt, state FROM execution_operations \
       WHERE request_id::text = $1 AND stage_id::text = $2 \
       ORDER BY attempt DESC LIMIT 1 \
     ) o ON TRUE";

/// One transcript link on the run detail page. The three labeled fields
/// come from the stage's `execution_operations` row and are `None` when
/// no such row exists (program-chain stages): the view layer then
/// resolves the label from the evidence chain's stage records rather
/// than this read asserting facts it does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptLink {
    pub stage_id: String,
    pub stage_name: Option<String>,
    pub attempt: Option<i64>,
    pub open: Option<bool>,
    pub chunks: i64,
    /// When the first chunk of this stage's transcript was captured —
    /// the rows render in this order, so the instant makes it visible.
    pub first_captured_at: DateTime<Utc>,
    /// When the newest chunk was captured: the transcript's own liveness
    /// signal, genuine agent output rather than an inferred state.
    pub last_captured_at: DateTime<Utc>,
}

/// Fetches the transcript links for `request_ids`, grouped by run id.
/// One batched SELECT for the whole set after the capability probe; zero
/// queries when the set is empty; empty map when the schema predates the
/// transcript surface.
pub async fn transcript_links(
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
            first_captured_at: instant(row.try_get("first_captured_at_us")?, &request_id)?,
            last_captured_at: instant(row.try_get("last_captured_at_us")?, &request_id)?,
        };
        grouped.entry(request_id).or_default().push(link);
    }
    Ok(grouped)
}

/// Decodes an epoch-microseconds aggregate back into an instant (the
/// `heartbeat` read's precedent — the pool is built without the chrono
/// codec). Out-of-range values (impossible for real clocks) are a decode
/// error, never a silently wrong timestamp.
fn instant(epoch_us: i64, request_id: &str) -> Result<DateTime<Utc>, sqlx::Error> {
    DateTime::from_timestamp_micros(epoch_us).ok_or_else(|| {
        sqlx::Error::Decode(
            format!("captured_at out of chrono range for request {request_id}").into(),
        )
    })
}

/// The newest transcript chunk instant per run — one batched aggregate
/// over exactly the given run ids. A streaming agent writes chunks long
/// before its phase envelope lands, so this instant is the earliest
/// honest liveness signal the dashboard has. Capability-gated like every
/// other transcript read: schemas without the table yield an empty map.
const PULSE_SQL: &str = "SELECT request_id, \
     (EXTRACT(epoch FROM MAX(captured_at)) * 1000000)::bigint AS last_captured_at_us \
     FROM stage_transcripts WHERE request_id = ANY($1) GROUP BY request_id";

const PULSE_CAPABILITY_SQL: &str =
    "SELECT (pg_catalog.to_regclass('public.stage_transcripts') IS NOT NULL) AS has";

/// Fetches the newest transcript-chunk instant for each of `request_ids`
/// that has any persisted chunks. Zero queries when the set is empty.
pub async fn transcript_pulse(
    pool: &PgPool,
    request_ids: &[String],
) -> Result<HashMap<String, DateTime<Utc>>, sqlx::Error> {
    if request_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let probe = sqlx::query(PULSE_CAPABILITY_SQL).fetch_one(pool).await?;
    if !probe.try_get::<bool, _>("has")? {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(PULSE_SQL)
        .bind(request_ids)
        .fetch_all(pool)
        .await?;
    let mut pulses = HashMap::with_capacity(rows.len());
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let at = instant(row.try_get("last_captured_at_us")?, &request_id)?;
        pulses.insert(request_id, at);
    }
    Ok(pulses)
}

/// The transcript page's data: the stage label/state and the tail window
/// (chronological order within the window, which holds the *newest*
/// chunks). `None` when neither an operation row nor any transcript
/// chunk exists for `(request_id, stage_id)` — the route 404s rather
/// than render an empty claim.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptTail {
    pub stage_name: String,
    pub attempt: i64,
    pub open: bool,
    /// Total persisted chunks (the window may be smaller).
    pub total_chunks: i64,
    /// The newest `TAIL_CHUNK_LIMIT` chunks in chronological order.
    pub chunks: Vec<(i64, String)>,
}

/// Reads the bounded transcript tail plus the stage's open/closed state.
pub async fn transcript_tail(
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
// Incremental cursor paging (MAMBO-8163-02-F3): the JSON route's page, its
// runtime/container identity, and the pure parameter parsing.
// ---------------------------------------------------------------------------

/// The runtime vocabulary for a stage: execution stages run in the Docker
/// sandbox plane, planning stages in the engine
/// (`docs/design/dashboard-v2-spec.md` §2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageRuntime {
    Engine,
    Sandbox,
}

impl StageRuntime {
    /// The wire value the transcript route reports.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Engine => "engine",
            Self::Sandbox => "sandbox",
        }
    }
}

/// The stage names that execute in the sandbox plane; everything else is
/// a planning stage. The single vocabulary for the dashboard — the
/// overview's live-stage rows classify through this function too.
const EXECUTION_STAGES: [&str; 8] = [
    "scaffold",
    "code",
    "verify",
    "review",
    "fix",
    "test",
    "security-review",
    "package-pr",
];

/// Classifies a stage name into its runtime.
#[must_use]
pub fn runtime_for_stage(stage_name: &str) -> StageRuntime {
    if EXECUTION_STAGES.contains(&stage_name) {
        StageRuntime::Sandbox
    } else {
        StageRuntime::Engine
    }
}

/// The engine's container identity for planning stages: the model gateway,
/// never a per-stage sandbox (`docs/design/dashboard-v2-spec.md` §2.5).
pub const ENGINE_CONTAINER_NAME: &str = "mambo-engine (model-gateway)";

/// Deterministic container identity for a stage, mirroring
/// `crates/sandbox/src/names.rs` — the single source the sandbox plane
/// launches with (`mambo-plane-a-{request_id}-{stage_id}` and its
/// `mambo-plane-a-proxy-…` twin). The dashboard never talks to Docker (no
/// socket is mounted), so the identity is derived, never discovered.
#[must_use]
pub fn container_names(
    request_id: &Uuid,
    stage_id: &str,
    runtime: StageRuntime,
) -> (String, Option<String>) {
    match runtime {
        StageRuntime::Engine => (ENGINE_CONTAINER_NAME.to_owned(), None),
        StageRuntime::Sandbox => {
            let suffix = format!("{request_id}-{stage_id}");
            (
                format!("mambo-plane-a-{suffix}"),
                Some(format!("mambo-plane-a-proxy-{suffix}")),
            )
        }
    }
}

/// A rejected query parameter: the route answers 400 before any database
/// access, never treating a malformed value as an absent one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadRequest;

/// Parses the optional `?after_seq=` cursor. Absent is `None`; any present
/// value that is not a base-10 `i64` (including the empty string) is
/// rejected — a malformed cursor is never silently treated as absent.
///
/// # Errors
///
/// [`BadRequest`] when a value is present but not an `i64`.
pub fn parse_after_seq(raw: Option<&str>) -> Result<Option<i64>, BadRequest> {
    match raw {
        None => Ok(None),
        Some(value) => value.parse::<i64>().map(Some).map_err(|_| BadRequest),
    }
}

/// One cursor page of a stage's transcript: the chunks after the cursor in
/// chronological order plus what the route reports about them.
#[derive(Debug, Clone, PartialEq)]
pub struct TranscriptPage {
    pub stage_name: String,
    pub attempt: i64,
    /// The stage's terminal marker (`execution_operations.state` reached
    /// `completed`), never the page's fullness.
    pub stage_closed: bool,
    /// Total persisted chunks for the stage (the page may be smaller).
    pub total_chunks: i64,
    /// The page's chunks in ascending `seq` order.
    pub chunks: Vec<(i64, String)>,
    /// Highest `seq` on the page, else the echoed cursor.
    pub next_seq: Option<i64>,
}

/// Reads one cursor page of a stage's transcript. `None` when neither an
/// operation row nor any persisted chunk exists for
/// `(request_id, stage_id)` — the route 404s rather than render an empty
/// claim. Three SELECT-only round trips at most: the capability probe, the
/// stage/total read, and the page itself.
pub async fn transcript_tail_page(
    pool: &PgPool,
    request_id: &str,
    stage_id: &str,
    after_seq: Option<i64>,
) -> Result<Option<TranscriptPage>, sqlx::Error> {
    if !transcript_capability(pool).await? {
        return Ok(None);
    }
    let state = sqlx::query(PAGE_STATE_SQL)
        .bind(request_id)
        .bind(stage_id)
        .fetch_one(pool)
        .await?;
    let stage_name: Option<String> = state.try_get("stage_name")?;
    let total_chunks: i64 = state.try_get("total_chunks")?;
    if stage_name.is_none() && total_chunks == 0 {
        return Ok(None);
    }
    let rows = sqlx::query(PAGE_SQL)
        .bind(request_id)
        .bind(stage_id)
        .bind(after_seq.unwrap_or(i64::MIN))
        .fetch_all(pool)
        .await?;
    let mut chunks = Vec::with_capacity(rows.len());
    for row in &rows {
        chunks.push((row.try_get("seq")?, row.try_get::<String, _>("content")?));
    }
    // The cursor the client polls with next: the page's highest `seq`, or
    // the cursor it sent when the page is empty (the tail page).
    let next_seq = chunks.iter().map(|(seq, _)| *seq).max().or(after_seq);
    let (stage_name, attempt, open) = match stage_name {
        Some(stage_name) => (
            stage_name,
            state.try_get::<i64, _>("attempt")?,
            state.try_get::<bool, _>("open")?,
        ),
        // A transcript without an operation row (planning-plane stages
        // write none) still pages; it cannot be declared closed.
        None => ("stage".to_owned(), 0, true),
    };
    Ok(Some(TranscriptPage {
        stage_name,
        attempt,
        stage_closed: !open,
        total_chunks,
        chunks,
        next_seq,
    }))
}

/// One pre-classified display line of a cursor page: the `seq` of the
/// chunk it came from, its display class, and its display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedLine {
    pub seq: i64,
    pub kind: &'static str,
    pub text: String,
}

/// Classifies a page of chunks with the same display classifier the
/// transcript pages render: one entry per non-empty source line, in page
/// order, carrying the `seq` of its chunk. Pure and infallible.
#[must_use]
pub fn classified_lines(chunks: &[(i64, String)]) -> Vec<ClassifiedLine> {
    let mut out = Vec::new();
    for (seq, content) in chunks {
        for source in content.lines().filter(|line| !line.trim().is_empty()) {
            for line in classify_line(source).lines {
                out.push(ClassifiedLine {
                    seq: *seq,
                    kind: line.kind,
                    text: line.text,
                });
            }
        }
    }
    out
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

/// Display cap for a full-output disclosure — presentation only.
const OUTPUT_DISPLAY_CHARS: usize = 20_000;

/// One display line within an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptLine {
    /// CSS class: `text` (assistant prose), `think` (reasoning),
    /// `tool` (tool-use summary), `result` (command/tool outcome),
    /// `error` (failed outcome), `meta` (recognized non-content
    /// event), `milestone` (session verdict), or `raw` (unparseable).
    pub(crate) kind: &'static str,
    pub(crate) text: String,
}

impl TranscriptLine {
    /// Pre-escaped inline HTML for the line: HTML-escapes everything,
    /// then renders `` `code` `` spans and `**bold**` runs — just
    /// enough that agent narration (summaries, file names, headings)
    /// reads as written instead of as literal markdown.
    pub(crate) fn html(&self) -> String {
        let segments: Vec<&str> = self.text.split('`').collect();
        // An odd segment count means every backtick is paired.
        let all_paired = segments.len() % 2 == 1;
        let mut out = String::new();
        for (index, segment) in segments.iter().enumerate() {
            let inside_code = index % 2 == 1;
            if inside_code && (all_paired || index + 1 < segments.len()) {
                out.push_str("<code>");
                out.push_str(&escape_html(segment));
                out.push_str("</code>");
            } else {
                if inside_code {
                    // Unpaired trailing backtick stays literal.
                    out.push('`');
                }
                out.push_str(&bold_spans(&escape_html(segment)));
            }
        }
        out
    }

    /// Markdown-style list lines get hanging-bullet presentation.
    pub(crate) fn is_bullet(&self) -> bool {
        let trimmed = self.text.trim_start();
        (self.kind == "text" || self.kind == "think")
            && (trimmed.starts_with("- ") || trimmed.starts_with("* "))
    }
}

fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Replaces paired `**…**` runs in already-escaped text with
/// `<strong>` elements; unpaired markers stay literal.
fn bold_spans(escaped: &str) -> String {
    let mut out = String::with_capacity(escaped.len());
    let mut rest = escaped;
    loop {
        let Some(start) = rest.find("**") else {
            out.push_str(rest);
            return out;
        };
        let after = &rest[start + 2..];
        let Some(length) = after.find("**") else {
            out.push_str(rest);
            return out;
        };
        if length == 0 {
            out.push_str(&rest[..start + 2]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..start]);
        out.push_str("<strong>");
        out.push_str(&after[..length]);
        out.push_str("</strong>");
        rest = &after[length + 2..];
    }
}

/// One source transcript line: its display lines plus — when the line
/// parsed as JSON — the pretty-printed source behind a `<details>`
/// element, and, for multi-line tool results, the full readable output
/// body behind its own `<details>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptEntry {
    pub(crate) lines: Vec<TranscriptLine>,
    pub(crate) raw_json: Option<String>,
    pub(crate) output: Option<String>,
}

fn clip(text: &str) -> String {
    if text.chars().count() <= LINE_DISPLAY_CHARS {
        text.to_owned()
    } else {
        let clipped: String = text.chars().take(LINE_DISPLAY_CHARS).collect();
        format!("{clipped}…")
    }
}

fn clip_output(text: &str) -> String {
    if text.chars().count() <= OUTPUT_DISPLAY_CHARS {
        text.to_owned()
    } else {
        let clipped: String = text.chars().take(OUTPUT_DISPLAY_CHARS).collect();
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
/// `stream-json` assistant messages, Codex CLI JSONL `msg` events, and
/// `mambo-agent` typed JSONL events get friendly lines; any other valid
/// JSON object becomes a labeled `meta` line (raw behind `<details>`);
/// anything unparseable renders raw.
pub(crate) fn classify_line(line: &str) -> TranscriptEntry {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
        return TranscriptEntry {
            lines: vec![TranscriptLine {
                kind: "raw",
                text: clip(line),
            }],
            raw_json: None,
            output: None,
        };
    };
    if !value.is_object() {
        return TranscriptEntry {
            lines: vec![TranscriptLine {
                kind: "raw",
                text: clip(line),
            }],
            raw_json: None,
            output: None,
        };
    }
    let mut lines = Vec::new();
    let mut output_blocks: Vec<String> = Vec::new();
    // Claude Code stream-json: assistant messages carry a content array
    // of text, thinking, and tool_use items.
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
                Some("thinking") => {
                    if let Some(text) = item.get("thinking").and_then(serde_json::Value::as_str) {
                        text_lines("think", text, &mut lines);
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
    // Claude Code stream-json: user messages carry tool results.
    if value.get("type").and_then(serde_json::Value::as_str) == Some("user") {
        let content = value
            .pointer("/message/content")
            .and_then(serde_json::Value::as_array);
        for item in content.into_iter().flatten() {
            if item.get("type").and_then(serde_json::Value::as_str) != Some("tool_result") {
                continue;
            }
            let is_error = item
                .get("is_error")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let body = tool_result_text(item);
            let first = body.lines().find(|line| !line.trim().is_empty());
            lines.push(TranscriptLine {
                kind: if is_error { "error" } else { "result" },
                text: clip(&format!("→ {}", first.unwrap_or("(no output)"))),
            });
            // Multi-line results get their full readable body behind a
            // disclosure, so operators never dig output out of escaped
            // JSON strings.
            if body.lines().filter(|line| !line.trim().is_empty()).count() > 1 {
                output_blocks.push(clip_output(body.trim_end()));
            }
        }
    }
    // Claude Code stream-json: the terminal result record of a session.
    if value.get("type").and_then(serde_json::Value::as_str) == Some("result") {
        let subtype = value
            .get("subtype")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("done");
        let mut summary = format!("session result: {subtype}");
        if let Some(turns) = value.get("num_turns").and_then(serde_json::Value::as_i64) {
            summary.push_str(&format!(" · {turns} turns"));
        }
        if let Some(cost) = value
            .get("total_cost_usd")
            .and_then(serde_json::Value::as_f64)
        {
            summary.push_str(&format!(" · ${cost:.2}"));
        }
        lines.push(TranscriptLine {
            // The session verdict is the one record an operator must
            // not scroll past: it gets milestone prominence.
            kind: if subtype == "success" {
                "milestone"
            } else {
                "error"
            },
            text: clip(&summary),
        });
    }
    // Codex CLI JSONL: events under a `msg` object with a `type` tag.
    if let Some(message) = value.get("msg").filter(|message| message.is_object()) {
        match message.get("type").and_then(serde_json::Value::as_str) {
            Some("agent_message") => {
                if let Some(text) = message.get("message").and_then(serde_json::Value::as_str) {
                    text_lines("text", text, &mut lines);
                }
            }
            Some("agent_reasoning") => {
                if let Some(text) = message.get("text").and_then(serde_json::Value::as_str) {
                    text_lines("think", text, &mut lines);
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
            Some("exec_command_end") => {
                let exit = message.get("exit_code").and_then(serde_json::Value::as_i64);
                let (kind, text) = match exit {
                    Some(0) => ("result", "→ exit 0".to_owned()),
                    Some(code) => ("error", format!("→ exit {code}")),
                    None => ("result", "→ exited".to_owned()),
                };
                lines.push(TranscriptLine {
                    kind,
                    text: clip(&text),
                });
            }
            _ => {}
        }
    }
    // mambo-agent typed JSONL events (MAMBO-40175-03-F4): all seven event
    // kinds map onto the existing display categories. Only reached when
    // the Claude/Codex branches claimed nothing, so their legacy
    // classification is unchanged.
    if lines.is_empty()
        && let Some(agent_lines) = mambo_agent_lines(&value, &mut output_blocks)
    {
        lines = agent_lines;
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
        // Pretty-print the source JSON for the disclosure; the
        // minified wire line is unreadable.
        raw_json: Some(serde_json::to_string_pretty(&value).unwrap_or_else(|_| line.to_owned())),
        output: if output_blocks.is_empty() {
            None
        } else {
            Some(output_blocks.join("\n\n"))
        },
    }
}

/// Renders the `mambo-agent` typed JSONL events (`crates/mambo-agent/src/events.rs`)
/// into existing display categories (MAMBO-40175-03-F4):
///
/// - `session_start` -> `milestone`
/// - `assistant` -> `text`
/// - `tool_call` -> `tool`
/// - `tool_result` -> `result`
/// - `compaction` -> `meta`
/// - `session_end` -> `milestone`
/// - `error` -> `error`
///
/// Returns `None` for any other `type`, leaving the existing `meta`
/// fallback. Missing or ill-typed payload fields degrade to safe defaults
/// so malformed lines never panic.
fn mambo_agent_lines(
    value: &serde_json::Value,
    output_blocks: &mut Vec<String>,
) -> Option<Vec<TranscriptLine>> {
    let kind = value.get("type").and_then(serde_json::Value::as_str)?;
    let text = |key: &str| value.get(key).and_then(serde_json::Value::as_str);
    let int = |key: &str| value.get(key).and_then(serde_json::Value::as_i64);
    match kind {
        "session_start" => {
            let model = text("model")
                .filter(|model| !model.is_empty())
                .unwrap_or("unknown model");
            let mut summary = format!("session start: {model}");
            if let Some(max_turns) = int("max_turns") {
                summary.push_str(&format!(" · max {max_turns} turns"));
            }
            if let Some(max_context) = int("max_context_tokens") {
                summary.push_str(&format!(" · {max_context} context tokens"));
            }
            Some(vec![TranscriptLine {
                kind: "milestone",
                text: clip(&summary),
            }])
        }
        "assistant" => {
            // Claude Code's `assistant` record carries `message.content`
            // and was claimed above; mambo-agent's is flat (`text`,
            // `turn`). A `message` key means this is not the mambo shape.
            if value.get("message").is_some() {
                return None;
            }
            let mut lines = Vec::new();
            if let Some(body) = text("text") {
                text_lines("text", body, &mut lines);
            }
            if lines.is_empty() {
                lines.push(TranscriptLine {
                    kind: "text",
                    text: "(no text)".to_owned(),
                });
            }
            Some(lines)
        }
        "tool_call" => {
            let tool = text("tool")
                .filter(|name| !name.is_empty())
                .unwrap_or("tool");
            let arguments = text("arguments_preview")
                .filter(|preview| !preview.trim().is_empty())
                .unwrap_or("{}");
            let first = arguments.lines().next().unwrap_or("");
            Some(vec![TranscriptLine {
                kind: "tool",
                text: clip(&format!("{tool}: {first}")),
            }])
        }
        "tool_result" => {
            let ok = value
                .get("ok")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let truncated = value
                .get("truncated")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let preview = text("preview").unwrap_or("");
            let first = preview
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("(no output)");
            let mut summary = if ok {
                format!("→ {first}")
            } else {
                format!("→ failed: {first}")
            };
            if truncated {
                summary.push_str(" · truncated");
            }
            if preview
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count()
                > 1
            {
                output_blocks.push(clip_output(preview.trim_end()));
            }
            Some(vec![TranscriptLine {
                kind: "result",
                text: clip(&summary),
            }])
        }
        "compaction" => {
            let mut summary = String::from("compaction");
            if let Some(epoch) = int("epoch") {
                summary.push_str(&format!(": epoch {epoch}"));
            }
            if let (Some(before), Some(after)) = (int("before_tokens"), int("after_tokens")) {
                summary.push_str(&format!(" · {before} → {after} tokens"));
            }
            if let Some(kept) = int("kept_turns") {
                summary.push_str(&format!(" · {kept} turns kept"));
            }
            Some(vec![TranscriptLine {
                kind: "meta",
                text: clip(&summary),
            }])
        }
        "session_end" => {
            let reason = text("reason")
                .filter(|reason| !reason.is_empty())
                .unwrap_or("completed");
            let mut summary = format!("session end: {reason}");
            if let Some(turn) = int("turn") {
                summary.push_str(&format!(" · {turn} turns"));
            }
            Some(vec![TranscriptLine {
                kind: "milestone",
                text: clip(&summary),
            }])
        }
        "error" => {
            let code = text("code")
                .filter(|code| !code.is_empty())
                .unwrap_or("error");
            let message = text("message").unwrap_or("");
            let first = message
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("(no message)");
            Some(vec![TranscriptLine {
                kind: "error",
                text: clip(&format!("{code}: {first}")),
            }])
        }
        _ => None,
    }
}

/// The first non-empty textual body of a Claude `tool_result` item:
/// either a plain string or an array of text content items.
fn tool_result_text(item: &serde_json::Value) -> String {
    match item.get("content") {
        Some(serde_json::Value::String(text)) => text.clone(),
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|entry| entry.get("text").and_then(serde_json::Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// One numbered display entry: `line_no` is CHRONOLOGICAL within the
/// window (1 = oldest shown line), stable across refreshes while the
/// window start is unchanged, so the newest-first page reads
/// "highest number on top".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NumberedEntry {
    pub(crate) line_no: usize,
    pub(crate) lines: Vec<TranscriptLine>,
    pub(crate) raw_json: Option<String>,
    pub(crate) output: Option<String>,
}

impl NumberedEntry {
    /// The entry's dominant kind (its first line), used as the card's
    /// accent class.
    pub(crate) fn kind_class(&self) -> &'static str {
        self.lines.first().map_or("raw", |line| line.kind)
    }
}

/// A collapsed run of consecutive non-content session events (harness
/// bookkeeping: init, token counts, UI invalidations). Rendered as one
/// muted disclosure row instead of one card per event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MetaGroup {
    pub(crate) count: usize,
    pub(crate) first_no: usize,
    pub(crate) last_no: usize,
    /// e.g. `system ×12, token_count ×3` in chronological first-seen
    /// order.
    pub(crate) summary: String,
    /// The grouped raw lines, chronological.
    pub(crate) raws: Vec<String>,
}

/// One rendered block: exactly one of `entry` or `meta_group`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TranscriptBlock {
    pub(crate) entry: Option<NumberedEntry>,
    pub(crate) meta_group: Option<MetaGroup>,
}

fn flush_meta_group(
    blocks: &mut Vec<TranscriptBlock>,
    pending: &mut Vec<(usize, TranscriptEntry)>,
) {
    if pending.is_empty() {
        return;
    }
    // `pending` was accumulated newest-first; present chronologically.
    pending.reverse();
    let first_no = pending.first().map_or(0, |(no, _)| *no);
    let last_no = pending.last().map_or(0, |(no, _)| *no);
    let mut labels: Vec<(String, usize)> = Vec::new();
    let mut raws = Vec::new();
    for (_, entry) in pending.iter() {
        let label = entry
            .lines
            .first()
            .map_or_else(|| "json".to_owned(), |line| line.text.clone());
        match labels.iter_mut().find(|(seen, _)| *seen == label) {
            Some((_, count)) => *count += 1,
            None => labels.push((label, 1)),
        }
        if let Some(raw) = &entry.raw_json {
            raws.push(raw.clone());
        }
    }
    let summary = labels
        .iter()
        .map(|(label, count)| {
            if *count == 1 {
                label.clone()
            } else {
                format!("{label} ×{count}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    blocks.push(TranscriptBlock {
        entry: None,
        meta_group: Some(MetaGroup {
            count: pending.len(),
            first_no,
            last_no,
            summary,
            raws,
        }),
    });
    pending.clear();
}

/// Renders the tail window into display blocks, newest source line
/// first (tail-first, ticket §2.5): the operator sees the latest
/// activity without scrolling, and each refresh keeps it on top.
/// Consecutive non-content session events collapse into one muted
/// group row; every other line becomes a numbered card.
pub(crate) fn tail_blocks(chunks: &[(i64, String)]) -> Vec<TranscriptBlock> {
    let classified: Vec<TranscriptEntry> = chunks
        .iter()
        .flat_map(|(_, content)| content.lines())
        .filter(|line| !line.trim().is_empty())
        .map(classify_line)
        .collect();
    let mut blocks = Vec::new();
    let mut pending: Vec<(usize, TranscriptEntry)> = Vec::new();
    for (index, entry) in classified.into_iter().enumerate().rev() {
        let line_no = index + 1;
        let is_meta = !entry.lines.is_empty() && entry.lines.iter().all(|line| line.kind == "meta");
        if is_meta {
            pending.push((line_no, entry));
            continue;
        }
        flush_meta_group(&mut blocks, &mut pending);
        blocks.push(TranscriptBlock {
            entry: Some(NumberedEntry {
                line_no,
                lines: entry.lines,
                raw_json: entry.raw_json,
                output: entry.output,
            }),
            meta_group: None,
        });
    }
    flush_meta_group(&mut blocks, &mut pending);
    blocks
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
    fn unrecognized_json_is_a_labeled_meta_line_with_pretty_raw_behind_details() {
        let entry = classify_line(r#"{"type":"system","subtype":"init"}"#);
        assert_eq!(entry.lines[0].kind, "meta");
        assert_eq!(entry.lines[0].text, "system");
        let raw = entry.raw_json.expect("raw JSON stays reachable");
        assert!(
            raw.contains('\n') && raw.contains("  \"type\": \"system\""),
            "raw JSON is pretty-printed: {raw}"
        );
    }

    #[test]
    fn inline_markdown_renders_escaped_bold_code_and_bullets() {
        let line = TranscriptLine {
            kind: "text",
            text: "**Summary:** all `cargo test` <green> & **done**".to_owned(),
        };
        assert_eq!(
            line.html(),
            "<strong>Summary:</strong> all <code>cargo test</code> \
             &lt;green&gt; &amp; <strong>done</strong>"
        );
        let unpaired = TranscriptLine {
            kind: "text",
            text: "odd `tick and **half bold".to_owned(),
        };
        assert_eq!(unpaired.html(), "odd `tick and **half bold");
        let bullet = TranscriptLine {
            kind: "text",
            text: "- 131 passing offline tests".to_owned(),
        };
        assert!(bullet.is_bullet());
        let prose = TranscriptLine {
            kind: "tool",
            text: "- not a bullet in tool lines".to_owned(),
        };
        assert!(!prose.is_bullet());
    }

    #[test]
    fn multi_line_tool_results_surface_their_full_readable_output() {
        let entry = classify_line(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"✓ Compiled successfully\n  Linting ...\n  Collecting page data ..."}]}}"#,
        );
        assert_eq!(entry.lines[0].text, "→ ✓ Compiled successfully");
        assert_eq!(
            entry.output.as_deref(),
            Some("✓ Compiled successfully\n  Linting ...\n  Collecting page data ..."),
            "full body readable with real newlines"
        );
        let single = classify_line(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"ok"}]}}"#,
        );
        assert_eq!(
            single.output, None,
            "single-line results need no disclosure"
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
    fn tail_blocks_render_newest_line_first_with_chronological_numbers() {
        let chunks = vec![
            (0_i64, "first\nsecond".to_owned()),
            (1_i64, "third".to_owned()),
        ];
        let blocks = tail_blocks(&chunks);
        let rendered: Vec<(usize, &str)> = blocks
            .iter()
            .filter_map(|block| block.entry.as_ref())
            .map(|entry| (entry.line_no, entry.lines[0].text.as_str()))
            .collect();
        assert_eq!(
            rendered,
            [(3, "third"), (2, "second"), (1, "first")],
            "newest on top, numbered chronologically"
        );
    }

    #[test]
    fn consecutive_meta_events_collapse_into_one_group() {
        let content = [
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"id":"1","msg":{"type":"token_count"}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Working."}]}}"#,
        ]
        .join("\n");
        let blocks = tail_blocks(&[(0_i64, content)]);
        assert_eq!(blocks.len(), 2, "one card + one collapsed group");
        let entry = blocks[0].entry.as_ref().expect("newest is the text card");
        assert_eq!(entry.line_no, 4);
        assert_eq!(entry.lines[0].text, "Working.");
        let group = blocks[1].meta_group.as_ref().expect("metas grouped");
        assert_eq!(group.count, 3);
        assert_eq!((group.first_no, group.last_no), (1, 3));
        assert_eq!(group.summary, "system ×2, token_count");
        assert_eq!(group.raws.len(), 3, "raw lines stay reachable");
    }

    #[test]
    fn claude_thinking_and_tool_results_summarize() {
        let think = classify_line(
            r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"Weighing options."}]}}"#,
        );
        assert_eq!(think.lines[0].kind, "think");
        assert_eq!(think.lines[0].text, "Weighing options.");
        let ok = classify_line(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"all 12 tests passed\nmore detail"}]}}"#,
        );
        assert_eq!(ok.lines[0].kind, "result");
        assert_eq!(ok.lines[0].text, "→ all 12 tests passed");
        let err = classify_line(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","is_error":true,"content":[{"type":"text","text":"command not found"}]}]}}"#,
        );
        assert_eq!(err.lines[0].kind, "error");
        assert_eq!(err.lines[0].text, "→ command not found");
    }

    #[test]
    fn claude_session_result_and_codex_exec_end_summarize() {
        let result = classify_line(
            r#"{"type":"result","subtype":"success","num_turns":73,"total_cost_usd":2.53}"#,
        );
        assert_eq!(result.lines[0].kind, "milestone");
        assert_eq!(
            result.lines[0].text,
            "session result: success · 73 turns · $2.53"
        );
        let reasoning = classify_line(
            r#"{"id":"1","msg":{"type":"agent_reasoning","text":"Check the seam."}}"#,
        );
        assert_eq!(reasoning.lines[0].kind, "think");
        let ok = classify_line(r#"{"id":"2","msg":{"type":"exec_command_end","exit_code":0}}"#);
        assert_eq!(ok.lines[0].kind, "result");
        assert_eq!(ok.lines[0].text, "→ exit 0");
        let failed =
            classify_line(r#"{"id":"3","msg":{"type":"exec_command_end","exit_code":101}}"#);
        assert_eq!(failed.lines[0].kind, "error");
        assert_eq!(failed.lines[0].text, "→ exit 101");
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

    #[test]
    fn parse_after_seq_accepts_absent_and_integers_and_rejects_malformed() {
        assert_eq!(parse_after_seq(None), Ok(None));
        for (raw, expected) in [
            ("0", 0),
            ("42", 42),
            ("-5", -5),
            (&i64::MAX.to_string(), i64::MAX),
            (&i64::MIN.to_string(), i64::MIN),
        ] {
            assert_eq!(
                parse_after_seq(Some(raw)),
                Ok(Some(expected)),
                "{raw:?} is a valid cursor"
            );
        }
        for malformed in ["abc", "", "1.5", " 5", "5 ", "12abc", "+", "1e3"] {
            assert_eq!(
                parse_after_seq(Some(malformed)),
                Err(BadRequest),
                "{malformed:?} must be rejected, never treated as absent"
            );
        }
    }

    #[test]
    fn runtime_for_stage_classifies_execution_and_planning_stages() {
        for stage in [
            "scaffold",
            "code",
            "verify",
            "review",
            "fix",
            "test",
            "security-review",
            "package-pr",
        ] {
            assert_eq!(
                runtime_for_stage(stage),
                StageRuntime::Sandbox,
                "{stage} runs in the sandbox plane"
            );
        }
        for stage in [
            "product",
            "architect",
            "critique",
            "happy-gate",
            "tickets",
            "plan",
            "decompose",
            "prd",
            "intake-classify",
            "context-snapshot",
            // The route's label for a transcript with no operation row.
            "stage",
        ] {
            assert_eq!(
                runtime_for_stage(stage),
                StageRuntime::Engine,
                "{stage} runs in the engine"
            );
        }
        assert_eq!(StageRuntime::Engine.as_str(), "engine");
        assert_eq!(StageRuntime::Sandbox.as_str(), "sandbox");
    }

    #[test]
    fn container_names_mirror_the_sandbox_names_and_the_engine_identity() {
        let request_id =
            Uuid::parse_str("019b0000-0000-7000-8000-0000000000d1").expect("uuid fixture");
        assert_eq!(
            container_names(
                &request_id,
                "019b0000-0000-7000-8000-0000000000e2",
                StageRuntime::Sandbox
            ),
            (
                format!("mambo-plane-a-{request_id}-019b0000-0000-7000-8000-0000000000e2"),
                Some(format!(
                    "mambo-plane-a-proxy-{request_id}-019b0000-0000-7000-8000-0000000000e2"
                )),
            ),
            "sandbox stages carry the names.rs container and proxy twin"
        );
        assert_eq!(
            container_names(
                &request_id,
                "019b0000-0000-7000-8000-0000000000e2",
                StageRuntime::Engine
            ),
            (ENGINE_CONTAINER_NAME.to_owned(), None),
            "engine stages report the model-gateway container and no proxy"
        );
    }

    #[test]
    fn classified_lines_carry_the_chunk_seq_kind_and_text() {
        let chunks = vec![
            (
                7_i64,
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Reading the ticket.\nThen editing."},{"type":"tool_use","name":"Bash","input":{"command":"cargo test"}}]}}"#
                    .to_owned(),
            ),
            (9_i64, "plain progress text\n\n".to_owned()),
        ];
        assert_eq!(
            classified_lines(&chunks),
            vec![
                ClassifiedLine {
                    seq: 7,
                    kind: "text",
                    text: "Reading the ticket.".to_owned(),
                },
                ClassifiedLine {
                    seq: 7,
                    kind: "text",
                    text: "Then editing.".to_owned(),
                },
                ClassifiedLine {
                    seq: 7,
                    kind: "tool",
                    text: "Bash: cargo test".to_owned(),
                },
                ClassifiedLine {
                    seq: 9,
                    kind: "raw",
                    text: "plain progress text".to_owned(),
                },
            ],
            "the display classifier runs per source line, tagged with its chunk's seq"
        );
    }

    #[test]
    fn page_sql_is_cursor_scoped_ascending_and_bounded_by_the_tail_limit() {
        assert!(
            PAGE_SQL.contains("AND seq > $3 ORDER BY seq ASC LIMIT 200"),
            "the cursor predicate is fixed: {PAGE_SQL}"
        );
        assert!(
            PAGE_SQL.contains(&format!("LIMIT {TAIL_CHUNK_LIMIT}")),
            "the page bound is the transcript tail limit"
        );
        for sql in [PAGE_SQL, PAGE_STATE_SQL] {
            assert!(sql.starts_with("SELECT "), "SELECT-only read model");
            for verb in ["INSERT", "UPDATE", "DELETE", "ALTER", "DROP"] {
                assert!(!sql.contains(verb), "{verb} must not appear in {sql}");
            }
        }
        assert!(
            PAGE_STATE_SQL.contains("(o.state <> 'completed') AS open"),
            "stage closure comes from the stage's terminal marker"
        );
    }

    // -----------------------------------------------------------------------
    // mambo-agent typed JSONL event classification (MAMBO-40175-03-F4).
    // The payloads mirror `crates/mambo-agent/src/events.rs` serialization.
    // -----------------------------------------------------------------------

    #[test]
    fn mambo_agent_events_classify_to_the_recorded_categories() {
        let chunk = [
            r#"{"type":"session_start","ts":"2027-01-01T00:00:00Z","model":"test-model","max_turns":120,"max_context_tokens":100000,"turn":0}"#,
            r#"{"type":"assistant","ts":"2027-01-01T00:00:01Z","turn":1,"text":"Reading the ticket.\nThen editing.","tool_call_ids":["call_1"]}"#,
            r#"{"type":"tool_call","ts":"2027-01-01T00:00:02Z","turn":1,"call_id":"call_1","tool":"read_file","arguments_preview":"{\"path\":\"a\"}"}"#,
            r#"{"type":"tool_result","ts":"2027-01-01T00:00:03Z","call_id":"call_1","ok":true,"bytes":12,"truncated":false,"preview":"file content"}"#,
            r#"{"type":"compaction","ts":"2027-01-01T00:00:04Z","turn":4,"epoch":2,"before_tokens":90000,"after_tokens":20000,"kept_turns":3}"#,
            r#"{"type":"session_end","ts":"2027-01-01T00:00:05Z","turn":6,"reason":"completed"}"#,
            r#"{"type":"error","ts":"2027-01-01T00:00:06Z","code":"doom_loop","message":"repeated tool call"}"#,
        ]
        .join("\n");
        let classified = classified_lines(&[(3_i64, chunk)]);
        let kinds: Vec<&str> = classified.iter().map(|line| line.kind).collect();
        assert_eq!(
            kinds,
            vec![
                "milestone",
                "text",
                "text",
                "tool",
                "result",
                "meta",
                "milestone",
                "error"
            ],
            "all seven mambo-agent event kinds map to their recorded categories"
        );
        assert!(
            classified.iter().all(|line| line.seq == 3),
            "every classified line keeps its chunk seq"
        );
        let texts: Vec<&str> = classified.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "session start: test-model · max 120 turns · 100000 context tokens",
                "Reading the ticket.",
                "Then editing.",
                "read_file: {\"path\":\"a\"}",
                "→ file content",
                "compaction: epoch 2 · 90000 → 20000 tokens · 3 turns kept",
                "session end: completed · 6 turns",
                "doom_loop: repeated tool call",
            ]
        );
    }

    #[test]
    fn mambo_agent_tool_results_stay_result_with_outcome_truncation_and_full_output() {
        let failed = classify_line(
            r#"{"type":"tool_result","ts":"2027-01-01T00:00:03Z","call_id":"call_1","ok":false,"bytes":64,"truncated":true,"preview":"line one\nline two"}"#,
        );
        assert_eq!(
            failed.lines[0].kind, "result",
            "the recorded target for tool_result is result regardless of ok"
        );
        assert_eq!(failed.lines[0].text, "→ failed: line one · truncated");
        assert_eq!(
            failed.output.as_deref(),
            Some("line one\nline two"),
            "multi-line previews keep their readable body behind a disclosure"
        );
        assert!(failed.raw_json.is_some(), "raw JSON stays reachable");

        let empty = classify_line(r#"{"type":"tool_result","ok":true}"#);
        assert_eq!(empty.lines[0].kind, "result");
        assert_eq!(empty.lines[0].text, "→ (no output)");
        assert_eq!(empty.output, None, "single-line results need no disclosure");
    }

    #[test]
    fn mambo_agent_malformed_payloads_degrade_without_panicking_and_keep_their_category() {
        for (line, expected_kind, expected_text) in [
            (
                r#"{"type":"session_start"}"#,
                "milestone",
                "session start: unknown model",
            ),
            (r#"{"type":"assistant","turn":2}"#, "text", "(no text)"),
            (
                r#"{"type":"assistant","turn":2,"text":"   "}"#,
                "text",
                "(no text)",
            ),
            (
                r#"{"type":"tool_call","tool":7,"arguments_preview":null}"#,
                "tool",
                "tool: {}",
            ),
            (
                r#"{"type":"tool_call","tool":"run_command"}"#,
                "tool",
                "run_command: {}",
            ),
            (
                r#"{"type":"tool_result","ok":"yes","preview":["x"]}"#,
                "result",
                "→ (no output)",
            ),
            (
                r#"{"type":"compaction","epoch":null}"#,
                "meta",
                "compaction",
            ),
            (
                r#"{"type":"session_end","turn":"six"}"#,
                "milestone",
                "session end: completed",
            ),
            (
                r#"{"type":"error","code":42,"message":null}"#,
                "error",
                "error: (no message)",
            ),
            (
                r#"{"type":"error","message":"transport exhausted"}"#,
                "error",
                "error: transport exhausted",
            ),
            (
                r#"{"type":"future_event","payload":1}"#,
                "meta",
                "future_event",
            ),
            (r#"{"type":7}"#, "meta", "json"),
        ] {
            let entry = classify_line(line);
            assert_eq!(entry.lines.len(), 1, "{line} renders exactly one line");
            assert_eq!(entry.lines[0].kind, expected_kind, "{line}");
            assert_eq!(entry.lines[0].text, expected_text, "{line}");
            assert!(entry.raw_json.is_some(), "{line} keeps raw JSON reachable");
        }
    }

    #[test]
    fn legacy_claude_assistant_without_recognized_content_still_falls_back_to_meta() {
        let entry = classify_line(
            r#"{"type":"assistant","message":{"content":[{"type":"image","source":"x"}]}}"#,
        );
        assert_eq!(
            entry.lines[0].kind, "meta",
            "the mambo-agent branch must not claim a Claude-shaped assistant record"
        );
        assert_eq!(entry.lines[0].text, "assistant");
    }
}
