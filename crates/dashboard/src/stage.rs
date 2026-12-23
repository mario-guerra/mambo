//! MAMBO-5-10 per-stage inspection — the attempt-rollup reads plus the
//! pure artifact presentation.
//!
//! Every fact the per-stage view renders is already durable: verdict,
//! attempt, state, and output digest sets in `execution_operations`;
//! per-attempt spend in `model_gateway_attribution`; reviewer prose and
//! findings in `artifacts`. This module reads them: SELECT-only batched
//! queries on the dashboard's session-read-only pool, capability-gated on
//! the orchestration table existing (`to_regclass`, the transcript-module
//! precedent), so schemas predating the execution plane render the
//! existing layout unchanged. Everything else is pure in its arguments:
//! the minimal markdown renderer and the drift-tolerant findings parser
//! never error — malformed input renders an honest note, never a crash.

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};

use crate::transcript::TranscriptLine;

/// Capability probe (transcript-module precedent): the orchestration
/// table must exist before any attempt read — scratch schemas predating
/// the execution plane take the empty path, never an error.
const CAPABILITY_SQL: &str = "SELECT \
     (pg_catalog.to_regclass('public.execution_operations') IS NOT NULL) \
     AS has_execution_operations";

/// The one batched attempt-rollup query per page render: every durable
/// `execution_operations` row for the bound run ids in dispatch order,
/// each joined to its attributed spend (summed per `stage_id` — the
/// attribution ids are TEXT by schema design, the operation ids UUID, so
/// the join casts the UUID side; a cast that never fails). Timestamps
/// travel as epoch microseconds (heartbeat-module precedent: the sqlx
/// build here carries no chrono bridge) and the output digest set as
/// JSON text.
const ATTEMPTS_SQL: &str = "SELECT o.request_id::text AS request_id, \
     o.stage_id::text AS stage_id, o.stage_name, \
     o.attempt::bigint AS attempt, (o.state <> 'completed') AS open, \
     o.stage_verdict, o.output_digest_set::text AS outputs_json, \
     (EXTRACT(epoch FROM o.created_at) * 1000000)::bigint AS dispatched_at_us, \
     (EXTRACT(epoch FROM o.completed_at) * 1000000)::bigint AS completed_at_us, \
     a.cost_usd \
     FROM execution_operations o \
     LEFT JOIN (SELECT stage_id, SUM(cost_usd)::double precision AS cost_usd \
                FROM model_gateway_attribution WHERE request_id = ANY($1) \
                GROUP BY stage_id) a \
       ON a.stage_id = o.stage_id::text \
     WHERE o.request_id::text = ANY($1) \
     ORDER BY o.created_at ASC, o.stage_name ASC, o.attempt ASC";

/// Artifact metadata by digest — size and media type only, never the
/// bytes (the ticket forbids rendering bundle contents; sizes are enough
/// for the listing).
const ARTIFACT_META_SQL: &str = "SELECT digest, size_bytes, media_type \
     FROM artifacts WHERE digest = ANY($1)";

/// One output artifact reference from an operation row's digest set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputRef {
    pub(crate) name: String,
    pub(crate) digest: String,
}

/// One durable stage attempt: the `execution_operations` row joined to
/// its attributed spend and parsed output references.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AttemptRollup {
    pub(crate) stage_id: String,
    pub(crate) stage_name: String,
    pub(crate) attempt: i64,
    pub(crate) open: bool,
    pub(crate) verdict: Option<String>,
    pub(crate) dispatched_at: DateTime<Utc>,
    pub(crate) completed_at: Option<DateTime<Utc>>,
    /// Summed attribution spend for this attempt's `stage_id`; `None`
    /// when no model call has been attributed (deterministic stages,
    /// attempts that have not called out yet).
    pub(crate) cost_usd: Option<f64>,
    pub(crate) outputs: Vec<OutputRef>,
}

/// Parses an `output_digest_set` JSON array (`[{"name", "digest"}, …]`)
/// tolerantly: entries missing either key are skipped, never an error.
fn parse_outputs(outputs_json: Option<&str>) -> Vec<OutputRef> {
    let Some(text) = outputs_json else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(OutputRef {
                name: entry.get("name")?.as_str()?.to_owned(),
                digest: entry.get("digest")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

fn decode_instant(micros: i64, what: &str) -> Result<DateTime<Utc>, sqlx::Error> {
    DateTime::from_timestamp_micros(micros)
        .ok_or_else(|| sqlx::Error::Decode(format!("{what} out of chrono range").into()))
}

/// Fetches the attempt rollups for `request_ids`, grouped by run id in
/// dispatch order. One batched SELECT for the whole set after the
/// capability probe; zero queries when the set is empty; empty map when
/// the schema predates the execution plane.
pub(crate) async fn attempt_rollups(
    pool: &PgPool,
    request_ids: &[String],
) -> Result<HashMap<String, Vec<AttemptRollup>>, sqlx::Error> {
    if request_ids.is_empty() {
        return Ok(HashMap::new());
    }
    let capability = sqlx::query(CAPABILITY_SQL).fetch_one(pool).await?;
    if !capability.try_get::<bool, _>("has_execution_operations")? {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(ATTEMPTS_SQL)
        .bind(request_ids)
        .fetch_all(pool)
        .await?;
    let mut grouped: HashMap<String, Vec<AttemptRollup>> = HashMap::new();
    for row in &rows {
        let request_id: String = row.try_get("request_id")?;
        let dispatched_at =
            decode_instant(row.try_get("dispatched_at_us")?, "operation created_at")?;
        let completed_at = row
            .try_get::<Option<i64>, _>("completed_at_us")?
            .map(|micros| decode_instant(micros, "operation completed_at"))
            .transpose()?;
        let rollup = AttemptRollup {
            stage_id: row.try_get("stage_id")?,
            stage_name: row.try_get("stage_name")?,
            attempt: row.try_get("attempt")?,
            open: row.try_get("open")?,
            verdict: row.try_get("stage_verdict")?,
            dispatched_at,
            completed_at,
            cost_usd: row.try_get("cost_usd")?,
            outputs: parse_outputs(row.try_get::<Option<String>, _>("outputs_json")?.as_deref()),
        };
        grouped.entry(request_id).or_default().push(rollup);
    }
    Ok(grouped)
}

/// Stored artifact metadata for the per-stage output listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ArtifactMeta {
    pub(crate) size_bytes: i64,
    pub(crate) media_type: String,
}

/// Fetches size/media-type metadata for `digests`, keyed by digest. One
/// batched SELECT; zero queries when the set is empty. Content bytes are
/// never read here.
pub(crate) async fn artifact_metas(
    pool: &PgPool,
    digests: &[String],
) -> Result<HashMap<String, ArtifactMeta>, sqlx::Error> {
    if digests.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(ARTIFACT_META_SQL)
        .bind(digests)
        .fetch_all(pool)
        .await?;
    let mut metas = HashMap::with_capacity(rows.len());
    for row in &rows {
        metas.insert(
            row.try_get("digest")?,
            ArtifactMeta {
                size_bytes: row.try_get("size_bytes")?,
                media_type: row.try_get("media_type")?,
            },
        );
    }
    Ok(metas)
}

// ---------------------------------------------------------------------------
// Stage kind and harness — from the frozen contracts and the harness
// registry, both embedded at build time (read-only; the files themselves
// are never touched).
// ---------------------------------------------------------------------------

/// The frozen execution-stage contracts (`kind` field).
const EXECUTION_CONTRACTS: [(&str, &str); 4] = [
    (
        "code",
        include_str!("../../../contracts/stages/code.v0.json"),
    ),
    (
        "review",
        include_str!("../../../contracts/stages/review.v0.json"),
    ),
    ("fix", include_str!("../../../contracts/stages/fix.v0.json")),
    (
        "test",
        include_str!("../../../contracts/stages/test.v0.json"),
    ),
];

/// The per-stage harness registry (SALSA-3-32). Parsed minimally below —
/// the dashboard takes no TOML dependency.
const HARNESS_REGISTRY: &str = include_str!("../../../config/harness.v1.toml");

/// The contract `kind` for an execution stage (`probabilistic` or
/// `deterministic`), parsed once from the embedded frozen contracts.
/// `None` for stages outside the execution pipeline.
pub(crate) fn stage_kind(stage: &str) -> Option<&'static str> {
    static KINDS: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    KINDS
        .get_or_init(|| {
            EXECUTION_CONTRACTS
                .iter()
                .filter_map(|(name, text)| {
                    let contract: serde_json::Value = serde_json::from_str(text).ok()?;
                    let kind = match contract.get("kind")?.as_str()? {
                        "probabilistic" => "probabilistic",
                        "deterministic" => "deterministic",
                        _ => return None,
                    };
                    Some((*name, kind))
                })
                .collect()
        })
        .get(stage)
        .copied()
}

/// Whether the stage runs with no agent at all (`deterministic` kind).
pub(crate) fn is_deterministic(stage: &str) -> bool {
    stage_kind(stage) == Some("deterministic")
}

/// The configured harness for a probabilistic execution stage. Honors
/// `MAMBO_HARNESS_PATH` when set (resolving relative paths against
/// `MAMBO_DASHBOARD_CONFIG_ROOT` or `.`), falling back to the embedded
/// `config/harness.v1.toml` when unset or unreadable. The deterministic
/// `test` stage launches no agent — `None`. Minimal line scan: comments
/// stripped, quoted values unwrapped; registry drift degrades to the
/// `codex` compatibility default, never an error.
pub(crate) fn harness_label(stage: &str) -> Option<String> {
    if stage_kind(stage) != Some("probabilistic") {
        return None;
    }
    let configured = std::env::var("MAMBO_HARNESS_PATH").ok().and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return None;
        }
        let path = std::path::PathBuf::from(trimmed);
        let resolved = if path.is_relative() {
            let root = std::env::var("MAMBO_DASHBOARD_CONFIG_ROOT")
                .ok()
                .map(|root| root.trim().to_owned())
                .filter(|root| !root.is_empty())
                .map_or_else(|| std::path::PathBuf::from("."), std::path::PathBuf::from);
            root.join(path)
        } else {
            path
        };
        std::fs::read_to_string(resolved).ok()
    });
    harness_label_from_registry(stage, configured.as_deref().unwrap_or(HARNESS_REGISTRY))
}

fn harness_label_from_registry(stage: &str, registry: &str) -> Option<String> {
    if stage_kind(stage) != Some("probabilistic") {
        return None;
    }
    let mut in_stages = false;
    for line in registry.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_stages = line == "[stages]";
            continue;
        }
        if !in_stages {
            continue;
        }
        if let Some((key, value)) = line.split_once('=')
            && key.trim() == stage
        {
            return Some(value.trim().trim_matches('"').to_owned());
        }
    }
    Some("codex".to_owned())
}

/// The frozen `fix` contract's cost budget (`budgets.cost_usd`), parsed
/// once from the embedded contract — the denominator of the "remaining"
/// figure on the review banner. Zero only if the contract ever dropped
/// the field (it is frozen; this is a defensive default, never a claim).
pub(crate) fn fix_cost_budget() -> f64 {
    static BUDGET: OnceLock<f64> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        EXECUTION_CONTRACTS
            .iter()
            .find(|(name, _)| *name == "fix")
            .and_then(|(_, text)| {
                let contract: serde_json::Value = serde_json::from_str(text).ok()?;
                contract.get("budgets")?.get("cost_usd")?.as_f64()
            })
            .unwrap_or(0.0)
    })
}

// ---------------------------------------------------------------------------
// Pure artifact presentation: minimal markdown for review.v1 prose and
// the drift-tolerant findings table for review-findings.v1.
// ---------------------------------------------------------------------------

/// Renders inline markdown (code spans, bold) in one already-plain line,
/// HTML-escaped first — the transcript module's established inline rules.
fn inline_html(text: &str) -> String {
    TranscriptLine {
        kind: "text",
        text: text.to_owned(),
    }
    .html()
}

/// Minimal markdown → HTML for `review.v1` prose: ATX headings (mapped
/// below the page's own heading levels), bullet lists, fenced code
/// blocks, inline code and bold. Everything is HTML-escaped before any
/// markup is added; unknown constructs render as plain paragraphs. No
/// markdown dependency — the ticket permits none.
pub(crate) fn markdown_html(source: &str) -> String {
    let mut out = String::with_capacity(source.len() + source.len() / 4);
    let mut in_fence = false;
    let mut in_list = false;
    let close_list = |out: &mut String, in_list: &mut bool| {
        if *in_list {
            out.push_str("</ul>\n");
            *in_list = false;
        }
    };
    for line in source.lines() {
        if line.trim_start().starts_with("```") {
            close_list(&mut out, &mut in_list);
            out.push_str(if in_fence {
                "</pre>\n"
            } else {
                "<pre class=\"md-code mono\">"
            });
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            out.push_str(&escape_text(line));
            out.push('\n');
            continue;
        }
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            if !in_list {
                out.push_str("<ul>\n");
                in_list = true;
            }
            out.push_str("<li>");
            out.push_str(&inline_html(rest));
            out.push_str("</li>\n");
            continue;
        }
        close_list(&mut out, &mut in_list);
        if trimmed.is_empty() {
            continue;
        }
        let (tag, text) = if let Some(rest) = trimmed.strip_prefix("### ") {
            ("h5", rest)
        } else if let Some(rest) = trimmed.strip_prefix("## ") {
            ("h4", rest)
        } else if let Some(rest) = trimmed.strip_prefix("# ") {
            ("h3", rest)
        } else {
            ("p", trimmed)
        };
        out.push('<');
        out.push_str(tag);
        out.push('>');
        out.push_str(&inline_html(text));
        out.push_str("</");
        out.push_str(tag);
        out.push_str(">\n");
    }
    if in_fence {
        out.push_str("</pre>\n");
    }
    if in_list {
        out.push_str("</ul>\n");
    }
    out
}

/// Plain HTML escaping for fenced code lines (no inline markup inside).
fn escape_text(text: &str) -> String {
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

/// One row of the findings table, pre-formatted with `-` fallbacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FindingRowView {
    pub(crate) severity: String,
    pub(crate) severity_class: &'static str,
    pub(crate) location: String,
    pub(crate) summary: String,
}

/// The findings table for one `review-findings.v1` artifact: the
/// reviewer verdict when the payload carries one, the rows, and the
/// honest malformed flag (the template renders a note, never an error).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FindingsView {
    pub(crate) malformed: bool,
    pub(crate) verdict: String,
    pub(crate) verdict_class: &'static str,
    pub(crate) rows: Vec<FindingRowView>,
}

fn severity_class(severity: &str) -> &'static str {
    match severity.to_ascii_lowercase().as_str() {
        "blocking" | "critical" | "high" | "error" => "rejected",
        "medium" | "moderate" | "warning" | "warn" => "warn",
        _ => "",
    }
}

fn str_field<'a>(entry: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| entry.get(*key).and_then(serde_json::Value::as_str))
}

/// One finding entry → one row, tolerating both observed schemas
/// (round 1: severity/file/message; round 2: title/location/blocking)
/// and anything in between: whichever keys exist render, absent keys
/// fall back to `-`, non-object entries render as their JSON text.
fn finding_row(entry: &serde_json::Value) -> FindingRowView {
    if !entry.is_object() {
        return FindingRowView {
            severity: "-".to_owned(),
            severity_class: "",
            location: "-".to_owned(),
            summary: entry.to_string(),
        };
    }
    let severity = str_field(entry, &["severity"]).map_or_else(
        || match entry.get("blocking").and_then(serde_json::Value::as_bool) {
            Some(true) => "blocking".to_owned(),
            Some(false) => "advisory".to_owned(),
            None => "-".to_owned(),
        },
        str::to_owned,
    );
    let location = str_field(entry, &["file", "location", "path"])
        .map_or_else(|| "-".to_owned(), str::to_owned);
    let summary = str_field(entry, &["message", "title", "summary", "description"])
        .map_or_else(|| "-".to_owned(), str::to_owned);
    FindingRowView {
        severity_class: severity_class(&severity),
        severity,
        location,
        summary,
    }
}

/// Parses one `review-findings.v1` payload tolerantly: a top-level array
/// of findings, or an object with a `findings` array and an optional
/// `verdict`. Unparseable bytes set the honest malformed flag; an empty
/// findings list renders as the empty state — never an error.
pub(crate) fn findings_view(content: &[u8]) -> FindingsView {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(content) else {
        return FindingsView {
            malformed: true,
            verdict: String::new(),
            verdict_class: "",
            rows: Vec::new(),
        };
    };
    let (verdict, entries) = match &value {
        serde_json::Value::Array(entries) => (String::new(), Some(entries)),
        serde_json::Value::Object(map) => (
            map.get("verdict")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            map.get("findings").and_then(serde_json::Value::as_array),
        ),
        _ => (String::new(), None),
    };
    let verdict_class = crate::present::verdict_class(&verdict.to_ascii_lowercase());
    FindingsView {
        malformed: false,
        verdict,
        verdict_class,
        rows: entries
            .into_iter()
            .flatten()
            .map(finding_row)
            .collect::<Vec<_>>(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attempts_sql_is_one_batched_select_in_dispatch_order() {
        assert!(ATTEMPTS_SQL.starts_with("SELECT "));
        assert!(!ATTEMPTS_SQL.contains(';'), "a single statement");
        assert!(ATTEMPTS_SQL.contains("FROM execution_operations o"));
        assert!(ATTEMPTS_SQL.contains("WHERE o.request_id::text = ANY($1)"));
        assert!(
            ATTEMPTS_SQL.contains("ORDER BY o.created_at ASC"),
            "dispatch order"
        );
        assert!(
            ATTEMPTS_SQL.contains("FROM model_gateway_attribution WHERE request_id = ANY($1)"),
            "the spend join is bounded to the same id set"
        );
    }

    /// An empty id set issues zero queries: the call succeeds against an
    /// unreachable pool (heartbeat-module precedent).
    #[tokio::test]
    async fn empty_id_set_never_touches_the_pool() {
        let pool = crate::read_only_pool("postgres://factory_boot_probe@127.0.0.1:1/void")
            .expect("parseable URL");
        assert!(
            attempt_rollups(&pool, &[])
                .await
                .expect("no query, no failure")
                .is_empty()
        );
        assert!(
            artifact_metas(&pool, &[])
                .await
                .expect("no query, no failure")
                .is_empty()
        );
    }

    #[test]
    fn outputs_parse_tolerantly() {
        assert!(parse_outputs(None).is_empty());
        assert!(parse_outputs(Some("not json")).is_empty());
        assert!(parse_outputs(Some("{}")).is_empty());
        let parsed = parse_outputs(Some(
            r#"[{"name":"review.v1","digest":"sha256:ab"},{"digest":"x"},{"name":7},42]"#,
        ));
        assert_eq!(
            parsed,
            vec![OutputRef {
                name: "review.v1".to_owned(),
                digest: "sha256:ab".to_owned(),
            }],
            "entries missing either key are skipped, never an error"
        );
    }

    #[test]
    fn stage_kinds_come_from_the_frozen_contracts() {
        assert_eq!(stage_kind("code"), Some("probabilistic"));
        assert_eq!(stage_kind("review"), Some("probabilistic"));
        assert_eq!(stage_kind("fix"), Some("probabilistic"));
        assert_eq!(stage_kind("test"), Some("deterministic"));
        assert_eq!(stage_kind("architect"), None);
        assert!(is_deterministic("test"));
        assert!(!is_deterministic("review"));
        assert!(!is_deterministic("unknown"));
    }

    /// The registry declares claude for code and fix; review falls back
    /// to the codex compatibility default; the deterministic test stage
    /// launches no agent at all.
    #[test]
    fn harness_labels_follow_the_embedded_registry() {
        assert_eq!(harness_label("code").as_deref(), Some("claude"));
        assert_eq!(harness_label("fix").as_deref(), Some("claude"));
        assert_eq!(harness_label("review").as_deref(), Some("codex"));
        assert_eq!(harness_label("test"), None);
        assert_eq!(harness_label("architect"), None);
    }

    #[test]
    fn fix_budget_comes_from_the_frozen_contract() {
        assert!((fix_cost_budget() - 40.0).abs() < f64::EPSILON);
    }

    #[test]
    fn markdown_renders_headings_bullets_fences_and_escapes_html() {
        let html = markdown_html(
            "# Review\n\nLooks **good** with `one` nit.\n\n- first <nit>\n- second\n\n```\nlet x = 1 < 2;\n```\ntail",
        );
        assert!(html.contains("<h3>Review</h3>"), "{html}");
        assert!(
            html.contains("<p>Looks <strong>good</strong> with <code>one</code> nit.</p>"),
            "{html}"
        );
        assert!(html.contains("<ul>\n<li>first &lt;nit&gt;</li>"), "{html}");
        assert!(html.contains("<li>second</li>\n</ul>"), "{html}");
        assert!(
            html.contains("<pre class=\"md-code mono\">let x = 1 &lt; 2;\n</pre>"),
            "{html}"
        );
        assert!(html.contains("<p>tail</p>"), "{html}");
    }

    #[test]
    fn markdown_maps_deeper_headings_below_the_page_sections() {
        let html = markdown_html("## Scope\n### Detail");
        assert!(html.contains("<h4>Scope</h4>"), "{html}");
        assert!(html.contains("<h5>Detail</h5>"), "{html}");
    }

    #[test]
    fn markdown_closes_an_unterminated_fence() {
        let html = markdown_html("```\ncode");
        assert!(html.ends_with("</pre>\n"), "{html}");
    }

    /// AC2 fixture 1 — the round-1 schema (severity/file/message).
    #[test]
    fn findings_render_the_round_one_schema() {
        let view = findings_view(
            br#"{"verdict":"HOLD","findings":[
                {"severity":"blocking","file":"src/lib.rs","message":"verdict is inverted"},
                {"severity":"advisory","file":"README.md","message":"typo"}
            ]}"#,
        );
        assert!(!view.malformed);
        assert_eq!(view.verdict, "HOLD");
        assert_eq!(view.verdict_class, "hold");
        assert_eq!(view.rows.len(), 2);
        assert_eq!(view.rows[0].severity, "blocking");
        assert_eq!(view.rows[0].severity_class, "rejected");
        assert_eq!(view.rows[0].location, "src/lib.rs");
        assert_eq!(view.rows[0].summary, "verdict is inverted");
        assert_eq!(view.rows[1].severity_class, "");
    }

    /// AC2 fixture 2 — the round-2 schema (title/location/blocking).
    #[test]
    fn findings_render_the_round_two_schema() {
        let view = findings_view(
            br#"{"verdict":"GO","findings":[
                {"title":"missing test","location":"crates/x/src/lib.rs:42","blocking":false},
                {"title":"data race","location":"crates/y","blocking":true}
            ]}"#,
        );
        assert!(!view.malformed);
        assert_eq!(view.verdict, "GO");
        assert_eq!(view.verdict_class, "pass");
        assert_eq!(view.rows[0].severity, "advisory");
        assert_eq!(view.rows[0].location, "crates/x/src/lib.rs:42");
        assert_eq!(view.rows[0].summary, "missing test");
        assert_eq!(view.rows[1].severity, "blocking");
        assert_eq!(view.rows[1].severity_class, "rejected");
    }

    /// AC2 fixture 3 — malformed bytes set the honest flag; absent keys
    /// fall back to `-`; a bare array parses; empty findings render the
    /// empty state. Never an error.
    #[test]
    fn findings_tolerate_malformed_absent_and_empty_payloads() {
        assert!(findings_view(b"not json {").malformed);
        let bare = findings_view(br#"[{"note":"keys from neither schema"},"text"]"#);
        assert!(!bare.malformed);
        assert_eq!(bare.rows[0].severity, "-");
        assert_eq!(bare.rows[0].location, "-");
        assert_eq!(bare.rows[0].summary, "-");
        assert_eq!(bare.rows[1].summary, "\"text\"");
        let empty = findings_view(br#"{"verdict":"GO","findings":[]}"#);
        assert!(!empty.malformed);
        assert!(empty.rows.is_empty());
        let scalar = findings_view(b"42");
        assert!(!scalar.malformed);
        assert!(scalar.rows.is_empty());
    }

    #[test]
    fn harness_label_parses_openrouter_registry_override() {
        let openrouter_registry = include_str!("../../../config/harness.openrouter.toml");
        for stage in ["code", "fix", "review"] {
            assert_eq!(
                harness_label_from_registry(stage, openrouter_registry).as_deref(),
                Some("claude")
            );
        }
        assert_eq!(
            harness_label_from_registry("test", openrouter_registry),
            None
        );
    }
}
