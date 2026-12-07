//! MAMBO-5-08 — the operator MCP server: the factory's observation
//! surface as Model Context Protocol tools over stdio.
//!
//! One brain, read-only by construction. Every tool is presentation over
//! the `runs`/`dashboard`/`evidence` read libraries (or a SELECT
//! mirroring one of their queries); the crate connects through a
//! read-only pool (`default_transaction_read_only = on`) under a
//! credential that carries SELECT grants only, named by
//! [`READER_URL_ENV`]. No write verbs exist anywhere in this crate — a
//! source guard test enforces that the way the dashboard's does.
//!
//! Boundedness is a hard invariant: every tool result honours a row or
//! byte ceiling (see [`limits`]) and carries `truncated: true` whenever
//! anything was cut. Unknown identifiers are typed not-found refusals —
//! never empty successes — so an agent cannot mistake absence for an
//! empty factory.

pub mod limits;
pub mod rearm;
mod tools;

use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ListToolsResult,
    PaginatedRequestParams, ServerCapabilities, ServerConfig, Tool, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use runs::RunsStore;
use serde_json::{Value, json};
use sqlx::PgPool;

/// The environment variable naming the read-only database URL. The role
/// behind it must be a reader (SELECT grants only) — never the writer
/// credential. The pool additionally pins
/// `default_transaction_read_only = on` as defence in depth.
pub const READER_URL_ENV: &str = "FACTORY_READER_DATABASE_URL";

/// The environment variable naming the routing-table path (optional).
/// When set, `get_run`/`get_costs` report the configured budget and
/// daily-ceiling figures; when absent those fields are `null`. The table
/// is read for its budget numbers only — never for routing identity.
pub const ROUTING_TABLE_PATH_ENV: &str = "SALSA_ROUTING_TABLE_PATH";

/// The replacement for any secret that would otherwise appear in error
/// text.
const REDACTED: &str = "[redacted]";

/// JSON object arguments, as the MCP wire carries them.
pub type JsonObject = serde_json::Map<String, Value>;

/// A typed tool-level refusal. Rendered as a structured MCP tool error
/// (`isError: true`) so callers always receive a machine-readable code
/// and a human-readable line — never an empty success.
#[derive(Debug)]
pub enum ToolFailure {
    /// The named entity does not exist (`kind`: `run`, `escalation`,
    /// `artifact`, `evidence-record`, `transcript`).
    NotFound { kind: &'static str, detail: String },
    /// The arguments are malformed for this tool.
    InvalidParams { detail: String },
    /// The artifact exists but is not UTF-8 text; this server refuses
    /// binary content instead of corrupting or silently truncating it.
    NotText { kind: String, detail: String },
    /// The database could not serve the read.
    Unavailable { detail: String },
}

impl ToolFailure {
    /// The stable machine-readable failure code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "not-found",
            Self::InvalidParams { .. } => "invalid-params",
            Self::NotText { .. } => "not-text",
            Self::Unavailable { .. } => "unavailable",
        }
    }
}

/// The operator server: a read-only pool plus the `runs` read library,
/// with optional budget figures from the routing table.
pub struct Operator {
    pub(crate) store: RunsStore,
    pub(crate) pool: PgPool,
    routing: Option<model_gateway::RoutingTable>,
    /// Secret values (the reader URL) scrubbed from every failure detail.
    secrets: Vec<String>,
}

impl Operator {
    /// Builds the server over an existing read-only pool. `secrets` are
    /// values (such as the connection URL) that must never appear in any
    /// tool output.
    #[must_use]
    pub fn new(
        pool: PgPool,
        routing: Option<model_gateway::RoutingTable>,
        secrets: Vec<String>,
    ) -> Self {
        Self {
            store: RunsStore::new(pool.clone()),
            pool,
            routing,
            secrets,
        }
    }

    /// Builds the server from the environment: [`READER_URL_ENV`]
    /// (required) through the dashboard's read-only pool, plus
    /// [`ROUTING_TABLE_PATH_ENV`] (optional) for budget figures.
    ///
    /// # Errors
    ///
    /// Returns a human-readable line (no secrets) when the reader URL is
    /// absent or the pool cannot be configured.
    pub fn from_env() -> Result<Self, String> {
        let url = std::env::var(READER_URL_ENV)
            .map_err(|_| format!("{READER_URL_ENV} must name the read-only database URL"))?;
        let pool = dashboard::read_only_pool(&url)
            .map_err(|error| redact_with(&error.to_string(), std::slice::from_ref(&url)))?;
        let routing = std::env::var(ROUTING_TABLE_PATH_ENV)
            .ok()
            .and_then(|path| model_gateway::RoutingTable::load(path).ok());
        Ok(Self::new(pool, routing, vec![url]))
    }

    /// The configured daily ceiling, when a routing table is loaded.
    pub(crate) fn daily_ceiling_usd(&self) -> Option<f64> {
        self.routing
            .as_ref()
            .map(model_gateway::RoutingTable::daily_ceiling_usd)
    }

    /// The configured default per-request budget for a workflow type,
    /// when a routing table is loaded.
    pub(crate) fn request_budget_usd(&self, workflow_type: &str) -> Option<f64> {
        let routing = self.routing.as_ref()?;
        match workflow_type {
            "plan" => Some(routing.planning_budget_default_usd()),
            "execute" => Some(routing.execution_budget_default_usd()),
            _ => None,
        }
    }

    /// Scrubs configured secrets from text bound for the caller.
    fn redact(&self, text: &str) -> String {
        redact_with(text, &self.secrets)
    }

    /// Routes one tool call. `None` means the tool name is unknown
    /// (a protocol-level error, not a tool-level refusal).
    pub async fn dispatch(
        &self,
        name: &str,
        args: &JsonObject,
    ) -> Option<Result<Value, ToolFailure>> {
        let outcome = match name {
            "list_runs" => self.list_runs(args).await,
            "get_run" => self.get_run(args).await,
            "list_escalations" => self.list_escalations(args).await,
            "get_escalation" => self.get_escalation(args).await,
            "get_evidence" => self.get_evidence(args).await,
            "get_evidence_record" => self.get_evidence_record(args).await,
            "get_artifact" => self.get_artifact(args).await,
            "get_transcript" => self.get_transcript(args).await,
            "get_costs" => self.get_costs(args).await,
            _ => return None,
        };
        Some(outcome)
    }

    /// The structured error payload for a refusal, secrets scrubbed.
    #[must_use]
    pub fn failure_payload(&self, failure: &ToolFailure) -> Value {
        let (kind, detail) = match failure {
            ToolFailure::NotFound { kind, detail } => (Some((*kind).to_owned()), detail),
            ToolFailure::NotText { kind, detail } => (Some(kind.clone()), detail),
            ToolFailure::InvalidParams { detail } | ToolFailure::Unavailable { detail } => {
                (None, detail)
            }
        };
        json!({
            "error": {
                "code": failure.code(),
                "kind": kind,
                "detail": self.redact(detail),
            }
        })
    }
}

fn redact_with(text: &str, secrets: &[String]) -> String {
    let mut out = text.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret, REDACTED);
        }
    }
    out
}

// ---------------------------------------------------------------------
// Tool catalog. Descriptions carry the operational contract: what the
// numbers mean and which invariants the operator can rely on.
// ---------------------------------------------------------------------

/// `get_escalation`'s description — the re-arm decision tree in prose,
/// kept next to the code that computes it (unit-tested for the three
/// path markers so prose and code cannot silently diverge).
pub const GET_ESCALATION_DESCRIPTION: &str = "One escalation's full diagnosis for a run: the \
gate, iteration count, defect strings with their failure taxonomy, the human disposition when \
one exists, and the computed rearm_eligibility with a one-line reason. The decision tree: \
`retry` only when every defect is the literal Tooling taxonomy — an environment fault, where \
REJECT then `salsa execute --retry` re-arms the plan (gap #62); `resubmit-only` when any \
defect is a Budget* refusal — spend ceilings are policy and never re-armable (gap #85); \
`accept-resume` when the gate is pre-test (code/review/fix) and a completed candidate patch \
exists — ACCEPT resumes at the deterministic test stage over the recorded patch (SALSA-3-39); \
otherwise `none`. Typed not-found when the run or its escalation does not exist.";

/// The catalog of every tool this server serves, in call-plan order.
/// All tools are read-only and annotated as such; all results are
/// bounded and carry `truncated: true` whenever anything was cut.
#[must_use]
pub fn catalog() -> Vec<Tool> {
    fn object_schema(properties: Value, required: &[&str]) -> JsonObject {
        let schema = json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        });
        schema.as_object().expect("object literal").clone()
    }
    fn tool(name: &'static str, description: &str, schema: JsonObject) -> Tool {
        Tool::new(name, description.to_owned(), schema)
            .annotate(ToolAnnotations::new().read_only(true))
    }
    vec![
        tool(
            "list_runs",
            "Recent factory runs, newest activity first: queue (in-flight | \
             awaiting-ratification | escalated | terminal), sub-status, current stage, \
             timestamps, and evidence record count. Every run is in exactly one queue. \
             Bounded: at most 200 rows (`limit`, default 50); `truncated: true` when runs \
             were cut. Read-only, like every tool on this server.",
            object_schema(
                json!({
                    "limit": { "type": "integer", "minimum": 1, "maximum": 200,
                               "description": "Row ceiling (default 50, hard cap 200)." },
                    "queue": { "type": "string",
                               "enum": ["in-flight", "awaiting-ratification", "escalated", "terminal"],
                               "description": "Restrict to one operator queue." },
                }),
                &[],
            ),
        ),
        tool(
            "get_run",
            "One run's progress model and spend position. Progress: per-stage attempts \
             against the frozen contract budgets, the currently open stage, and a liveness \
             tier over durable signals only — `live`, `quiet` after 600s of silence, \
             `stalled` after 4500s (the stage wall-clock timeout); only in-flight runs can \
             be quiet or stalled. Spend: the run's attributed totals, the configured \
             per-request budget when a routing table is available, per-stage splits, and \
             the UTC-day ledger position against the daily ceiling. Typed not-found for an \
             unknown run — never an empty success.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the run." },
                }),
                &["request_id"],
            ),
        ),
        tool(
            "list_escalations",
            "Escalations needing (or having had) a human decision: gate, iteration count, \
             bounded defect strings with failure taxonomy, and disposition state. \
             `open_only` (default true) restricts to the escalated queue. Bounded: at most \
             100 runs are examined per call; `truncated: true` when the scan or any defect \
             text was cut.",
            object_schema(
                json!({
                    "open_only": { "type": "boolean",
                                   "description": "Only runs currently in the escalated queue (default true)." },
                }),
                &[],
            ),
        ),
        tool(
            "get_escalation",
            GET_ESCALATION_DESCRIPTION,
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the escalated run." },
                }),
                &["request_id"],
            ),
        ),
        tool(
            "get_evidence",
            "The hash-chained evidence records for a run, oldest first: seq, record hash, \
             schema version, kind, outcome status, and byte size per record. Use \
             `since_seq` to page forward. Bounded: at most 100 rows (`limit`, default 50); \
             `truncated: true` when rows were cut. Typed not-found for an unknown run.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the run." },
                    "since_seq": { "type": "integer",
                                   "description": "Only records with seq strictly greater than this." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 100,
                               "description": "Row ceiling (default 50, hard cap 100)." },
                }),
                &["request_id"],
            ),
        ),
        tool(
            "get_evidence_record",
            "One evidence record's full envelope by chain seq, as parsed JSON when it fits \
             the 256 KiB byte ceiling (raw bounded text with `truncated: true` otherwise). \
             The chain hashes come back verbatim so an operator can verify linkage. Typed \
             not-found for an unknown seq.",
            object_schema(
                json!({
                    "seq": { "type": "integer",
                             "description": "The record's factory-wide chain sequence number." },
                }),
                &["seq"],
            ),
        ),
        tool(
            "get_artifact",
            "One content-addressed artifact's text by sha256 digest, with its media type \
             and total size. Bounded: `max_bytes` (default 64 KiB) clamps to the 256 KiB \
             ceiling; `truncated: true` when bytes were cut. Refuses non-UTF-8 content \
             with a typed `not-text` error naming the media type — binary is never \
             truncated silently. Typed not-found for an unknown digest.",
            object_schema(
                json!({
                    "digest": { "type": "string",
                                "description": "Artifact digest, shape sha256:<64 hex>." },
                    "max_bytes": { "type": "integer", "minimum": 1, "maximum": 262144,
                                   "description": "Byte ceiling (default 65536, hard cap 262144)." },
                }),
                &["digest"],
            ),
        ),
        tool(
            "get_transcript",
            "The newest stage transcript tail for a run, read through the same shared, \
             already-redacted dashboard path (SALSA-3-42) — byte-for-byte what the \
             dashboard shows, secrets scrubbed at capture time. Bounded: `tail_lines` \
             (default 200, hard cap 400) over the newest 200 persisted chunks, under a \
             256 KiB byte ceiling; `truncated: true` when any bound cut content. Typed \
             not-found when the run or its transcript does not exist.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the run." },
                    "tail_lines": { "type": "integer", "minimum": 1, "maximum": 400,
                                    "description": "Trailing line count (default 200, hard cap 400)." },
                }),
                &["request_id"],
            ),
        ),
        tool(
            "get_costs",
            "Spend positions from the attribution ledger. With `request_id`: that run's \
             totals and per-stage splits. Without: the factory-wide rollup by ticket, \
             stage, and model group (at most 50 ticket groups; `truncated: true` beyond). \
             Always includes the UTC-day ledger position (`utc_date` optional, default \
             today) against the configured daily ceiling when one is known — the exact \
             quantity admission refuses against.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of one run (optional)." },
                    "utc_date": { "type": "string",
                                  "description": "UTC day for the ledger position, shape YYYY-MM-DD (optional)." },
                }),
                &[],
            ),
        ),
    ]
}

// ---------------------------------------------------------------------
// MCP wiring.
// ---------------------------------------------------------------------

impl ServerHandler for Operator {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "mcp-operator",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(
                "Read-only observation tools over the MAMBO software factory's durable \
                 state (runs, escalations, evidence, artifacts, transcripts, costs). \
                 Every result is bounded and marks truncation explicitly; unknown \
                 identifiers come back as typed not-found errors. This server holds a \
                 reader credential and can take no action on the factory: dispositions, \
                 ratification, and re-arming remain human CLI acts.",
            )
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        Ok(ListToolsResult::with_all_items(catalog()))
    }

    fn get_tool(&self, name: &str) -> Option<Tool> {
        catalog().into_iter().find(|tool| tool.name == name)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let arguments = request.arguments.unwrap_or_default();
        match self.dispatch(request.name.as_ref(), &arguments).await {
            Some(Ok(value)) => Ok(CallToolResult::structured(value).into()),
            Some(Err(failure)) => {
                Ok(CallToolResult::structured_error(self.failure_payload(&failure)).into())
            }
            None => Err(McpError::invalid_params(
                format!("unknown tool `{}`", request.name),
                None,
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_serves_nine_read_only_tools_with_schemas() {
        let tools = catalog();
        assert_eq!(tools.len(), 9);
        let mut names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 9, "tool names must be unique");
        for tool in &tools {
            assert!(
                tool.annotations
                    .as_ref()
                    .and_then(|annotations| annotations.read_only_hint)
                    .unwrap_or(false),
                "{} must be annotated read-only",
                tool.name
            );
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(
                !description.is_empty(),
                "{} must carry its operational contract",
                tool.name
            );
            assert_eq!(
                tool.input_schema.get("type").and_then(Value::as_str),
                Some("object"),
                "{} schema must be an object",
                tool.name
            );
        }
    }

    #[test]
    fn escalation_description_carries_the_three_rearm_paths() {
        for marker in [
            "gap #62",
            "gap #85",
            "SALSA-3-39",
            "retry",
            "resubmit-only",
            "accept-resume",
            "Tooling",
        ] {
            assert!(
                GET_ESCALATION_DESCRIPTION.contains(marker),
                "escalation contract must mention {marker}"
            );
        }
    }

    #[test]
    fn bounded_tools_declare_truncation_in_their_contract() {
        for tool in catalog() {
            let description = tool.description.as_deref().unwrap_or_default();
            if tool.name.starts_with("list_")
                || ["get_evidence", "get_artifact", "get_transcript"].contains(&tool.name.as_ref())
            {
                assert!(
                    description.contains("truncated: true"),
                    "{} must document its truncation marker",
                    tool.name
                );
            }
        }
    }

    #[test]
    fn redaction_scrubs_configured_secrets() {
        let scrubbed = redact_with(
            "connection to postgres://reader:hunter2@db/x refused",
            &["postgres://reader:hunter2@db/x".to_owned()],
        );
        assert!(!scrubbed.contains("hunter2"));
        assert!(scrubbed.contains(REDACTED));
    }
}
