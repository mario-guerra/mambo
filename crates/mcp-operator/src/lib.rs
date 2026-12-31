//! MAMBO-5-08 / MAMBO-5-09 — the operator MCP server: the factory's
//! observation surface plus the governed write verbs, as Model Context
//! Protocol tools over stdio.
//!
//! One brain. The read tools are presentation over the
//! `runs`/`dashboard`/`evidence` read libraries (or a SELECT mirroring
//! one of their queries) through a read-only pool
//! (`default_transaction_read_only = on`) under a SELECT-only
//! credential, named by [`READER_URL_ENV`]. The write verbs
//! (MAMBO-5-09) call the SAME extracted `mambo-cli` library functions
//! the `mambo` CLI runs, under tiered governance: a mandatory typed
//! principal ([`PRINCIPAL_ENV`]), the fail-closed
//! `config/operator-verbs.v1.toml` verb policy, and a single-use
//! confirm token for irreversible verbs. This crate still contains no
//! raw mutation SQL — the source guard keeps enforcing that; durable
//! effects happen inside the shared library over the writer credential
//! ([`WRITER_URL_ENV`]).
//!
//! Boundedness is a hard invariant: every tool result honours a row or
//! byte ceiling (see [`limits`]) and carries `truncated: true` whenever
//! anything was cut. Unknown identifiers are typed not-found refusals —
//! never empty successes — so an agent cannot mistake absence for an
//! empty factory. Every write attempt — refused or accepted — is
//! recorded with principal, verb, arguments digest, and reason.

pub mod governance;
pub mod limits;
pub mod rearm;
mod tools;
mod writes;

pub use writes::{WriteConfig, WriteSurface};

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

/// The environment variable naming the writer database URL (MAMBO-5-09):
/// the write verbs and the operator action audit run over it. Shared
/// with the CLI ([`mambo_cli::DATABASE_URL_ENV`]).
pub const WRITER_URL_ENV: &str = mambo_cli::DATABASE_URL_ENV;

/// The environment variable naming the mandatory typed principal
/// (MAMBO-5-09 §2.8): `operator/<name>` for humans,
/// `operator-agent/<name>` for agents. The server refuses to start
/// without it. Shared with the CLI's own principal variable.
pub const PRINCIPAL_ENV: &str = mambo_cli::plan::OPERATOR_PRINCIPAL_ENV;

/// The environment variable naming the local publication target path,
/// exactly as the CLI reads it (SALSA-3-08).
pub const LOCAL_PUBLISH_REPO_ENV: &str = "MAMBO_LOCAL_PUBLISH_REPO";

/// The environment variable naming the routing-table path (optional).
/// When set, `get_run`/`get_costs` report the configured budget and
/// daily-ceiling figures; when absent those fields are `null`. The table
/// is read for its budget numbers only — never for routing identity.
pub const ROUTING_TABLE_PATH_ENV: &str = "MAMBO_ROUTING_TABLE_PATH";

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
    /// A governed write verb refused: policy, tier, confirm-token,
    /// eligibility, or the shared library's own refusal (MAMBO-5-09).
    /// Already audit-recorded when the writer pool could record it.
    Refused { detail: String },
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
            Self::Refused { .. } => "refused",
        }
    }
}

/// The operator server: a read-only pool plus the `runs` read library,
/// with optional budget figures from the routing table.
pub struct Operator {
    pub(crate) store: RunsStore,
    pub(crate) pool: PgPool,
    routing: Option<model_gateway::RoutingTable>,
    /// Secret values (connection URLs, the intake token) scrubbed from
    /// every failure detail.
    secrets: Vec<String>,
    /// The governed write surface (MAMBO-5-09); `None` serves reads only.
    pub(crate) writes: Option<WriteSurface>,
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
            writes: None,
        }
    }

    /// Arms the governed write surface (MAMBO-5-09): types the principal,
    /// mints the single-use confirm token (printed to the server's own
    /// stderr), and registers the write secrets for redaction.
    ///
    /// # Errors
    ///
    /// Returns a human-readable line when the principal is not a typed
    /// operator principal or the confirm token cannot be minted.
    pub fn with_writes(mut self, config: WriteConfig, writer: PgPool) -> Result<Self, String> {
        self.secrets.push(config.writer_url.clone());
        if let Some(token) = &config.intake_token {
            self.secrets.push(token.clone());
        }
        self.writes = Some(WriteSurface::new(config, writer)?);
        Ok(self)
    }

    /// The live confirm token, for the host process that constructed this
    /// server in-process (the integration harness). No MCP tool exposes
    /// it; a connected client can never reach this.
    #[must_use]
    pub fn confirm_token_for_host(&self) -> Option<String> {
        self.writes
            .as_ref()
            .map(WriteSurface::confirm_token_for_host)
    }

    /// Builds the server from the environment: [`READER_URL_ENV`]
    /// (required) through the dashboard's read-only pool,
    /// [`ROUTING_TABLE_PATH_ENV`] (optional) for budget figures, plus the
    /// MAMBO-5-09 write surface — [`PRINCIPAL_ENV`] (required; the server
    /// refuses to start untyped) and [`WRITER_URL_ENV`] (required so every
    /// write attempt can be audit-recorded). The remaining write
    /// configuration is captured here once: the verb and identity policy
    /// paths under the resolved checkout root, intake URL/token/slug, and
    /// the local publication target.
    ///
    /// # Errors
    ///
    /// Returns a human-readable line (no secrets) when a required
    /// variable is absent, the principal is not typed, or a pool cannot
    /// be configured.
    pub fn from_env() -> Result<Self, String> {
        let url = std::env::var(READER_URL_ENV)
            .map_err(|_| format!("{READER_URL_ENV} must name the read-only database URL"))?;
        let pool = dashboard::read_only_pool(&url)
            .map_err(|error| redact_with(&error.to_string(), std::slice::from_ref(&url)))?;
        let checkout_root = std::env::current_dir()
            .ok()
            .and_then(|cwd| mambo_cli::identity_check::repository_root(&cwd).ok());
        let config_root = checkout_root
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("."));
        let routing = std::env::var(ROUTING_TABLE_PATH_ENV)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .and_then(|value| {
                let path =
                    model_gateway::RoutingTable::resolve_path(&config_root, Some(value.as_str()));
                model_gateway::RoutingTable::load(path).ok()
            });
        // MAMBO-5-09 §2.8: the principal is mandatory and typed — the
        // server starts only with it set.
        let principal = std::env::var(PRINCIPAL_ENV).map_err(|_| {
            format!(
                "{PRINCIPAL_ENV} must be set (operator/<name> for humans, \
                 operator-agent/<name> for agents); this server refuses to \
                 start untyped"
            )
        })?;
        governance::parse_principal(&principal)?;
        let writer_url = std::env::var(WRITER_URL_ENV).map_err(|_| {
            format!(
                "{WRITER_URL_ENV} must name the writer database URL so write \
                 attempts can be audit-recorded"
            )
        })?;
        let writer = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect_lazy(&writer_url)
            .map_err(|error| redact_with(&error.to_string(), std::slice::from_ref(&writer_url)))?;
        let config = WriteConfig {
            principal,
            verb_policy_path: config_root.join("config/operator-verbs.v1.toml"),
            identity_policy_path: config_root.join("config/identity.v1.toml"),
            checkout_root,
            writer_url,
            intake_url: std::env::var(mambo_cli::plan::INTAKE_URL_ENV)
                .unwrap_or_else(|_| mambo_cli::plan::DEFAULT_INTAKE_URL.to_owned()),
            intake_token: std::env::var(mambo_cli::plan::OPERATOR_TOKEN_ENV).ok(),
            repository_slug: std::env::var(mambo_cli::plan::REPOSITORY_SLUG_ENV)
                .unwrap_or_else(|_| mambo_cli::plan::DEFAULT_REPOSITORY_SLUG.to_owned()),
            local_publish_repository: std::env::var(LOCAL_PUBLISH_REPO_ENV).ok(),
            stage_contract_root: mambo_cli::execute::stage_contract_root(),
        };
        Self::new(pool, routing, vec![url]).with_writes(config, writer)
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
            // MAMBO-5-09: the governed write verbs.
            "submit_work" => self.submit_work(args).await,
            "ratify_prd" => self.ratify_prd(args).await,
            "ratify_dag" => self.ratify_dag(args).await,
            "retry_program_rework" => self.retry_program_rework(args).await,
            "dispatch_execution" => self.dispatch_execution(args).await,
            "retry_execution" => self.retry_execution(args).await,
            "resolve_escalation" => self.resolve_escalation(args).await,
            "publish_run" => self.publish_run(args).await,
            "merge_run" => self.merge_run(args).await,
            "kill_run" => self.kill_run(args).await,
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
            ToolFailure::InvalidParams { detail }
            | ToolFailure::Unavailable { detail }
            | ToolFailure::Refused { detail } => (None, detail),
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
`retry` when every defect is the literal Tooling taxonomy — an environment fault, where \
REJECT then `mambo execute --retry` re-arms the plan (gap #62) — or when every defect is a \
Budget* stop, where REJECT, a raised stage budget in `contracts/stages/<stage>.v0.json`, then \
`--retry` re-arms the plan and the dispatch verifies the raise (gap #93); `resubmit-only` \
when a Budget* refusal is mixed with non-budget defects — there spend ceilings are policy and \
never re-armable (gap #85); `accept-resume` when the gate is pre-test (code/review/fix) and a \
completed candidate patch exists — ACCEPT resumes at the deterministic test stage over the \
recorded patch (SALSA-3-39); otherwise `none`. Typed not-found when the run or its \
escalation does not exist.";

/// The schema fragment every write verb shares for the optional
/// single-use confirm token (MAMBO-5-09 §2.10). The value is compared
/// and consumed server-side; it never appears in any output.
const CONFIRM_TOKEN_SCHEMA: &str = "The single-use confirm token the server printed to its \
     own stderr, required when the verb policy marks this verb `confirm` and the principal's \
     tier alone does not authorize it. Consumed on success; never echoed back.";

/// The catalog of every tool this server serves, in call-plan order:
/// first the nine read-only observation tools (bounded, `truncated:
/// true` whenever anything was cut), then the eight governed write verbs
/// (MAMBO-5-09), annotated non-read-only.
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
    fn write_tool(
        name: &'static str,
        destructive: bool,
        description: &str,
        schema: JsonObject,
    ) -> Tool {
        Tool::new(name, description.to_owned(), schema).annotate(
            ToolAnnotations::new()
                .read_only(false)
                .destructive(destructive)
                .open_world(false),
        )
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
        // -------------------------------------------------------------
        // MAMBO-5-09: the governed write verbs. Same shared library as
        // the `mambo` CLI; every attempt is audit-recorded.
        // -------------------------------------------------------------
        write_tool(
            "submit_work",
            false,
            "Submits committed work from this server's checkout through `mambo submit` \
             or `mambo program`. The path must exist inside the checkout root and match \
             HEAD byte-for-byte (uncommitted or out-of-tree paths refuse). `work_type` \
             defaults to auto: paths under docs/epics route as programs and all others as \
             tickets. Returns the minted request id, workflow type, and intake admission \
             facts. A program-only `budget_usd` override is human-tier and requires a \
             prior evidence request id plus substantive projection rationale. Governed \
             by the operator-verbs.v1 policy (fail-closed) and audit-recorded.",
            object_schema(
                json!({
                    "ticket_path": { "type": "string",
                                     "description": "Work file path, relative to the checkout root (or absolute inside it)." },
                    "work_type": { "type": "string", "enum": ["auto", "ticket", "program"],
                                   "description": "Submission route (default auto; docs/epics paths become programs)." },
                    "budget_usd": { "type": "number", "exclusiveMinimum": 0,
                                    "description": "Human-authorized program planning budget override in USD." },
                    "budget_basis_request_id": { "type": "string",
                                                  "description": "Prior program run whose evidence supports the projection; required with budget_usd." },
                    "budget_rationale_markdown": { "type": "string",
                                                   "description": "Accountable projection and authorization rationale; required with budget_usd." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["ticket_path"],
            ),
        ),
        write_tool(
            "ratify_prd",
            false,
            "Records the accountable Gate P disposition for a program PRD through the \
             same driver as `mambo approve prd`. `accept` reserves and consumes the \
             digest-bound approval and dispatches decomposition; `reject` stores the \
             rationale as the rejection note and dispatches the single bounded PRD rework. \
             Fail-closed, governed by operator-verbs.v1, and audit-recorded.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the program run." },
                    "decision": { "type": "string", "enum": ["accept", "reject"],
                                  "description": "Gate P disposition." },
                    "rationale_markdown": { "type": "string",
                                            "description": "Substantive accountable rationale; rejection uses it as the PRD rework note." },
                    "asserted_digest": { "type": "string",
                                         "description": "Optional expected PRD digest for an accept." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["request_id", "decision", "rationale_markdown"],
            ),
        ),
        write_tool(
            "ratify_dag",
            false,
            "Records the accountable Gate D disposition for a program ticket DAG through \
             the same driver as `mambo approve dag`. `accept` reserves and consumes the \
             digest-bound approval, records program authority, and publishes the ticket \
             branch; `reject` stores the rationale as the rejection note and dispatches \
             the single bounded decomposition rework. Fail-closed, governed by \
             operator-verbs.v1, and audit-recorded.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the program run." },
                    "decision": { "type": "string", "enum": ["accept", "reject"],
                                  "description": "Gate D disposition." },
                    "rationale_markdown": { "type": "string",
                                            "description": "Substantive accountable rationale; rejection uses it as the decomposition rework note." },
                    "asserted_digest": { "type": "string",
                                         "description": "Optional expected tree-index digest for an accept." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["request_id", "decision", "rationale_markdown"],
            ),
        ),
        write_tool(
            "retry_program_rework",
            false,
            "Re-arms the same single bounded decomposition rework after it terminally \
             failed before model invocation with `dispatch-timeout`. The deterministic \
             run key and payload are retained, so this grants no second semantic rework. \
             Any non-tooling terminal, missing dispatch evidence, changed run state, or \
             already-live run refuses. Governed and audit-recorded.",
            object_schema(
                json!({
                    "program_request_id": { "type": "string",
                                            "description": "Canonical UUID text of the program whose bounded decomposition rework died." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["program_request_id"],
            ),
        ),
        write_tool(
            "dispatch_execution",
            false,
            "Dispatches the next eligible member of a converged plan, exactly as `mambo \
             execute`: deterministic member identity, exact pre-reserved dispatch approval, \
             one ExecutionRequest run enqueued on the run-state engine. Refuses non-eligible \
             lineages \
             with the sequencer's own diagnosis. Governed and audit-recorded.",
            object_schema(
                json!({
                    "planning_request_id": { "type": "string",
                                             "description": "Canonical UUID text of the converged planning run." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["planning_request_id"],
            ),
        ),
        write_tool(
            "retry_execution",
            false,
            "Re-arms a converged plan after a dead execution (gap #62), exactly as `mambo \
             execute --retry` — with eligibility enforced server-side by the SAME decision \
             function behind get_escalation's rearm_eligibility: the literal Tooling taxonomy \
             re-arms, and an exclusively Budget* defect set re-arms once the exhausted \
             stage's budget is verifiably raised in its stage contract (gap #93) — without \
             the raise the dispatch refuses, naming the stage, the exhausted figure, and the \
             file to edit. A budget refusal mixed with non-budget defects names the gap #85 \
             resubmission path; a pre-test gate with a completed patch names the SALSA-3-39 \
             accept-resume path. Governed and audit-recorded.",
            object_schema(
                json!({
                    "planning_request_id": { "type": "string",
                                             "description": "Canonical UUID text of the planning run whose execution died." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["planning_request_id"],
            ),
        ),
        write_tool(
            "resolve_escalation",
            false,
            "Records the accountable disposition of an escalated run, exactly as `mambo \
             escalation resolve`: the mandatory rationale_markdown (non-trivial; empty or \
             placeholder bodies refuse) is CAS-persisted as the disposition artifact with \
             this server's principal as approver, then the v3 resolution record — carrying \
             the mandatory one-line summary — is appended under the chain-head lock. An \
             accept of a resumable escalation submits its resume. Agent principals are \
             bounded by the policy's grant and daily-acceptance ceilings. Governed and \
             audit-recorded.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the escalated run." },
                    "decision": { "type": "string", "enum": ["accept", "reject"],
                                  "description": "The accountable verdict." },
                    "rationale_markdown": { "type": "string",
                                            "description": "The disposition document (markdown). Mandatory and substantive." },
                    "summary": { "type": "string", "minLength": 1, "maxLength": 200,
                                 "description": "MAMBO-8-03, mandatory: your own one-line reason for this ruling, recorded in the evidence envelope itself. ONE physical line of plain text (no newlines, no markdown), 1-200 characters, non-blank. It must say more than the ruling word — \"reject\" or \"Decision: reject\" is refused; state what was wrong, or what made this acceptable. Never derived from rationale_markdown: the document keeps the full accounting, this line states the reason." },
                    "grant_review_loops": { "type": "integer", "minimum": 1, "maximum": 3,
                                            "description": "Review-loop grant for an accept (gap #73), bounded for agents." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["request_id", "decision", "rationale_markdown", "summary"],
            ),
        ),
        write_tool(
            "publish_run",
            true,
            "Publishes an accepted run, exactly as `mambo publish`. dry_run defaults to \
             TRUE and renders the publication intent without writing anything; a real \
             publication (dry_run=false) is a separate policy verb (publish_run_real). \
             An agent principal may publish for real without a confirm token only for \
             target = local and a run whose recorded risk tier is T0, T1, or T2; target = \
             github and T3 runs refuse server-side for agents and require human tier. \
             Governed and audit-recorded.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the accepted run." },
                    "dry_run": { "type": "boolean",
                                 "description": "Default TRUE. Set false to execute the real publication pipeline." },
                    "target": { "type": "string", "enum": ["local", "github"],
                                "description": "Publication target (default local, ADR-0010's golden path)." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["request_id"],
            ),
        ),
        write_tool(
            "merge_run",
            true,
            "Decides and, when the frozen `config/merge-bars.v1.toml` permits, merges a \
             published run exactly as `mambo merge`. dry_run defaults to FALSE; with \
             dry_run=true the engine evaluates and renders the verdict without recording, \
             merging, or enqueueing anything. Returns structured merged / held-for-human / \
             refused facts: a HoldForHuman verdict or T3 tier returns held without \
             merging, and this tool never exposes or invokes `merge approve`. Governed by \
             operator-verbs.v1 (merge_run) and audit-recorded on every call; an audit-write \
             failure refuses instead of reporting success.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the published run." },
                    "dry_run": { "type": "boolean",
                                 "description": "Default FALSE. Set true to evaluate and render the verdict without recording or merging." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["request_id"],
            ),
        ),
        write_tool(
            "kill_run",
            true,
            "The kill switch, exactly as `mambo kill`: cancels the run's workflows, stops \
             its containers, appends the killed terminal evidence, and settles its \
             reservation — fail-closed. rationale_markdown is mandatory and non-trivial; \
             it is audit-recorded with the acting principal. Two-keyed by default: a human \
             principal, or an agent holding the single-use confirm token. The principal \
             must hold `approve` in the identity policy of record.",
            object_schema(
                json!({
                    "request_id": { "type": "string",
                                    "description": "Canonical UUID text of the run to kill." },
                    "rationale_markdown": { "type": "string",
                                            "description": "Why this run must stop (markdown). Mandatory and substantive." },
                    "confirm_token": { "type": "string", "description": CONFIRM_TOKEN_SCHEMA },
                }),
                &["request_id", "rationale_markdown"],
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
                "Observation tools plus governed write verbs over the MAMBO software \
                 factory. Reads (list_runs, get_run, list_escalations, get_escalation, \
                 get_evidence, get_evidence_record, get_artifact, get_transcript, \
                 get_costs) are bounded, mark truncation explicitly, and refuse unknown \
                 identifiers as typed not-found errors. Writes (submit_work, \
                 retry_program_rework, dispatch_execution, retry_execution, \
                 resolve_escalation, publish_run, merge_run, \
                 kill_run) run the same shared library as the mambo CLI under tiered \
                 governance: a typed principal, the fail-closed operator-verbs.v1 \
                 policy, and a single-use confirm token (printed to the server's own \
                 stderr) for irreversible verbs — publish_run defaults to dry_run=true. \
                 Every write attempt, refused or accepted, is audit-recorded with \
                 principal, verb, arguments digest, and reason.",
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

    /// The nine observation tools (MAMBO-5-08).
    const READ_TOOLS: [&str; 9] = [
        "list_runs",
        "get_run",
        "list_escalations",
        "get_escalation",
        "get_evidence",
        "get_evidence_record",
        "get_artifact",
        "get_transcript",
        "get_costs",
    ];

    /// The governed write verbs (MAMBO-5-09 + Gate D foreman ratification
    /// + MAMBO-4757-01 merge_run).
    const WRITE_TOOLS: [&str; 10] = [
        "submit_work",
        "ratify_prd",
        "ratify_dag",
        "retry_program_rework",
        "dispatch_execution",
        "retry_execution",
        "resolve_escalation",
        "publish_run",
        "merge_run",
        "kill_run",
    ];

    #[test]
    fn catalog_serves_seventeen_tools_with_schemas_and_honest_annotations() {
        let tools = catalog();
        assert_eq!(tools.len(), READ_TOOLS.len() + WRITE_TOOLS.len());
        let mut names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), tools.len(), "tool names must be unique");
        for tool in &tools {
            let read_only = tool
                .annotations
                .as_ref()
                .and_then(|annotations| annotations.read_only_hint)
                .unwrap_or(false);
            if READ_TOOLS.contains(&tool.name.as_ref()) {
                assert!(read_only, "{} must be annotated read-only", tool.name);
            } else {
                assert!(
                    WRITE_TOOLS.contains(&tool.name.as_ref()),
                    "{} is neither a read nor a write tool",
                    tool.name
                );
                assert!(
                    !read_only,
                    "{} is a write verb and must not claim read-only",
                    tool.name
                );
            }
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
    fn irreversible_write_verbs_are_annotated_destructive_and_token_gated() {
        let tools = catalog();
        for name in ["publish_run", "merge_run", "kill_run"] {
            let tool = tools
                .iter()
                .find(|tool| tool.name == name)
                .expect("catalogued");
            assert_eq!(
                tool.annotations
                    .as_ref()
                    .and_then(|annotations| annotations.destructive_hint),
                Some(true),
                "{name} must be annotated destructive"
            );
        }
        for tool in &tools {
            if WRITE_TOOLS.contains(&tool.name.as_ref()) {
                let properties = tool
                    .input_schema
                    .get("properties")
                    .and_then(Value::as_object)
                    .expect("object properties");
                assert!(
                    properties.contains_key("confirm_token"),
                    "{} must accept the confirm token",
                    tool.name
                );
            }
        }
        let publish = tools
            .iter()
            .find(|tool| tool.name == "publish_run")
            .expect("catalogued");
        let description = publish.description.as_deref().unwrap_or_default();
        assert!(
            description
                .to_lowercase()
                .contains("dry_run defaults to true"),
            "publish_run must document its dry-run default: {description}"
        );
    }

    #[test]
    fn escalation_description_carries_the_three_rearm_paths() {
        for marker in [
            "gap #62",
            "gap #85",
            "gap #93",
            "SALSA-3-39",
            "retry",
            "resubmit-only",
            "accept-resume",
            "Tooling",
            "Budget*",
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
