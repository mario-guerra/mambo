//! SALSA-3-19: read-only operator dashboard.
//!
//! A server-rendered HTML view over the typed `runs` read model — the same
//! library surface `salsa runs` consumes (SALSA-3-18 handoff: library DTOs
//! only, never CLI text). Three pages (runs index, per-run timeline, spend
//! roll-up) plus a DB-independent `/health`; GET-only, loopback-only by
//! default, and strictly read-only at the PostgreSQL session level
//! (`default_transaction_read_only = on`, the ratified SALSA-3-20
//! precedent — no reader role exists).
//!
//! Snapshot consistency (discovery §3, "snapshot-by-construction"): every
//! data page issues exactly one unfiltered [`RunsStore::list`] call and
//! derives both the four queue-depth header counts and any filtered rows
//! from that single result vector, so the header and the body can never
//! disagree. Pages that pair a second read (`show`, `spend`) are
//! all-or-nothing: either read failing yields a generic 500, never a
//! partial page.

use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use askama::Template;
use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use chrono::{DateTime, SecondsFormat, Utc};
use runs::{
    EscalationDisposition, Queue, RunDetail, RunSpend, RunSummary, RunsError, RunsFilter,
    RunsStore, SpendReport, TimelineEvent,
};
use serde::Deserialize;
use sqlx::PgPool;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use uuid::Uuid;

/// Default bind address — loopback only (ticket §6: never exposed beyond
/// the operator's machine). Overridden by `SALSA_DASHBOARD_BIND_ADDR`.
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1";

/// Default port (free in the compose port table). Overridden by
/// `SALSA_DASHBOARD_PORT`.
pub const DEFAULT_PORT: u16 = 8088;

// ---------------------------------------------------------------------------
// Read-only pool (alerter precedent, crates/alerter/src/lib.rs — the
// approved SALSA-3-20 mechanism: `factory_writer` credential, but every
// transaction the pool opens is rejected for writes by PostgreSQL itself).
// ---------------------------------------------------------------------------

/// Builds the lazy, session-read-only connection pool
/// (`default_transaction_read_only = on`). Lazy connection keeps boot
/// DB-independent (SALSA-3-16 offline-boot precedent): `/health` answers
/// before — and regardless of — the first database connection.
///
/// # Errors
///
/// Returns the (redaction-safe, URL-free) parse error when `database_url`
/// is not a valid PostgreSQL URL.
pub fn read_only_pool(database_url: &str) -> Result<PgPool, sqlx::Error> {
    let options = PgConnectOptions::from_str(database_url)?
        .options([("default_transaction_read_only", "on")]);
    Ok(PgPoolOptions::new()
        .acquire_timeout(Duration::from_secs(10))
        .connect_lazy_with(options))
}

// ---------------------------------------------------------------------------
// State and router.
// ---------------------------------------------------------------------------

/// Shared handler state: the typed read model, nothing else.
#[derive(Clone)]
pub struct DashboardState {
    store: Arc<RunsStore>,
}

impl DashboardState {
    #[must_use]
    pub fn new(store: RunsStore) -> Self {
        Self {
            store: Arc::new(store),
        }
    }
}

/// The complete route table (discovery §4). Every route is registered with
/// [`get`] only, so axum's `MethodRouter` default fallback answers 405 to
/// POST/PUT/PATCH/DELETE and the GET handlers serve HEAD with an empty
/// body — no mutation surface exists.
pub fn router(state: DashboardState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/", get(index))
        .route("/runs/{request_id}", get(run_detail))
        .route("/spend", get(spend))
        .with_state(state)
}

/// Serves the dashboard until the listener fails (operator stops the
/// process / compose stops the container).
///
/// # Errors
///
/// Propagates listener bind/accept failures.
pub async fn serve(state: DashboardState, address: std::net::SocketAddr) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(address).await?;
    axum::serve(listener, router(state)).await
}

// ---------------------------------------------------------------------------
// Handlers.
// ---------------------------------------------------------------------------

/// DB-independent liveness: a static 200 that never touches state
/// (SALSA-3-16 boot-regression pattern — health answers while the
/// database is down).
async fn health() -> &'static str {
    "ok"
}

#[derive(Deserialize)]
struct IndexParams {
    queue: Option<String>,
}

/// Runs index. The optional `?queue=` filter is parsed *before* any
/// database access: an unknown value is a 400 that provably never touched
/// the store. One unfiltered `list` serves both the header counts and the
/// filtered rows (same-instant invariant).
async fn index(State(state): State<DashboardState>, Query(params): Query<IndexParams>) -> Response {
    let filter = match params.queue.as_deref() {
        None => None,
        Some(value) => match parse_queue(value) {
            Some(queue) => Some(queue),
            None => return bad_request_page(),
        },
    };
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let depths = QueueDepths::tally(&summaries);
    let rows: Vec<RunRowView> = summaries
        .iter()
        .filter(|summary| filter.is_none_or(|queue| queue == summary.queue))
        .map(RunRowView::from_summary)
        .collect();
    render(&IndexTemplate {
        depths,
        filter_label: filter.map_or("all", Queue::as_str),
        rows,
    })
}

/// Per-run timeline. Sequential paired reads, `list` first (header counts),
/// then `show`; either failing is an all-or-nothing 500. `show`'s contract
/// treats the id as canonical UUID text and asks adapters to pre-validate
/// (a malformed id would raise a cast error): a non-UUID path segment is
/// by definition outside the run universe, hence 404.
async fn run_detail(
    State(state): State<DashboardState>,
    Path(request_id): Path<String>,
) -> Response {
    if Uuid::parse_str(&request_id).is_err() {
        return not_found_page();
    }
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let detail = match state.store.show(&request_id).await {
        Ok(Some(detail)) => detail,
        Ok(None) => return not_found_page(),
        Err(error) => return database_error_page(&error),
    };
    render(&DetailTemplate {
        depths: QueueDepths::tally(&summaries),
        run: DetailView::from_detail(&detail),
    })
}

/// Spend roll-up. Same sequential pairing as the detail page: `list` for
/// the header counts, then `spend`; all-or-nothing 500.
async fn spend(State(state): State<DashboardState>) -> Response {
    let summaries = match state.store.list(&RunsFilter::default()).await {
        Ok(summaries) => summaries,
        Err(error) => return database_error_page(&error),
    };
    let report = match state.store.spend().await {
        Ok(report) => report,
        Err(error) => return database_error_page(&error),
    };
    render(&SpendTemplate {
        depths: QueueDepths::tally(&summaries),
        report: SpendReportView::from_report(&report),
    })
}

// ---------------------------------------------------------------------------
// Queue parsing and depths.
// ---------------------------------------------------------------------------

const ALL_QUEUES: [Queue; 4] = [
    Queue::InFlight,
    Queue::AwaitingRatification,
    Queue::Escalated,
    Queue::Terminal,
];

/// Inverse of [`Queue::as_str`] — the only accepted `?queue=` spellings
/// are the four frozen wire values.
fn parse_queue(value: &str) -> Option<Queue> {
    ALL_QUEUES.into_iter().find(|queue| queue.as_str() == value)
}

/// The four queue-depth header counts, tallied from one `list` result.
struct QueueDepths {
    in_flight: usize,
    awaiting_ratification: usize,
    escalated: usize,
    terminal: usize,
}

impl QueueDepths {
    fn tally(summaries: &[RunSummary]) -> Self {
        let mut depths = Self {
            in_flight: 0,
            awaiting_ratification: 0,
            escalated: 0,
            terminal: 0,
        };
        for summary in summaries {
            match summary.queue {
                Queue::InFlight => depths.in_flight += 1,
                Queue::AwaitingRatification => depths.awaiting_ratification += 1,
                Queue::Escalated => depths.escalated += 1,
                Queue::Terminal => depths.terminal += 1,
            }
        }
        depths
    }
}

// ---------------------------------------------------------------------------
// View models — pre-formatted strings only; askama auto-escapes every
// interpolation (`.html` templates) and `|urlencode_strict` percent-encodes
// the one value that becomes a path segment.
// ---------------------------------------------------------------------------

fn ts(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn opt_ts(at: Option<&DateTime<Utc>>) -> String {
    at.map_or_else(|| "-".to_owned(), ts)
}

fn opt_text(value: Option<&str>) -> String {
    value.map_or_else(|| "-".to_owned(), str::to_owned)
}

fn cost(cost_usd: f64) -> String {
    format!("{cost_usd:.2}")
}

/// One index row.
struct RunRowView {
    request_id: String,
    workflow_type: String,
    ticket_path: String,
    risk_tier: String,
    queue: &'static str,
    sub_status: String,
    first_activity_at: String,
    last_activity_at: String,
    evidence_record_count: i64,
}

impl RunRowView {
    fn from_summary(summary: &RunSummary) -> Self {
        Self {
            request_id: summary.request_id.clone(),
            workflow_type: summary.workflow_type.clone(),
            ticket_path: summary.ticket_path.clone(),
            risk_tier: summary.risk_tier.clone(),
            queue: summary.queue.as_str(),
            sub_status: summary.sub_status.label().to_owned(),
            first_activity_at: ts(&summary.first_activity_at),
            last_activity_at: ts(&summary.last_activity_at),
            evidence_record_count: summary.evidence_record_count,
        }
    }
}

/// One `name: value` pair inside a rendered timeline event.
struct EventField {
    name: &'static str,
    value: String,
}

/// One timeline event, flattened for rendering.
struct EventView {
    kind: &'static str,
    at: String,
    fields: Vec<EventField>,
}

fn field(name: &'static str, value: String) -> EventField {
    EventField { name, value }
}

fn spend_fields(fields: &mut Vec<EventField>, spend: &RunSpend) {
    fields.push(field("cost_usd", cost(spend.cost_usd)));
    fields.push(field("input_tokens", spend.input_tokens.to_string()));
    fields.push(field(
        "cached_input_tokens",
        spend.cached_input_tokens.to_string(),
    ));
    fields.push(field("output_tokens", spend.output_tokens.to_string()));
    fields.push(field("invocations", spend.invocations.to_string()));
}

fn joined(values: &[String]) -> String {
    if values.is_empty() {
        "-".to_owned()
    } else {
        values.join(", ")
    }
}

impl EventView {
    #[allow(clippy::too_many_lines)]
    fn from_event(event: &TimelineEvent) -> Self {
        match event {
            TimelineEvent::Stage {
                at,
                stage_id,
                name,
                stage_kind,
                verdict,
                verdict_kind,
                attempts,
                started_at,
                ended_at,
                execution_plane,
                defects,
                artifacts,
                model_invocations,
                spend,
                schema_version,
            } => {
                let mut fields = vec![
                    field("stage_id", stage_id.clone()),
                    field("name", name.clone()),
                    field("stage_kind", stage_kind.clone()),
                    field("verdict", verdict.clone()),
                    field("verdict_kind", verdict_kind.clone()),
                    field("attempts", attempts.to_string()),
                    field("started_at", ts(started_at)),
                    field("ended_at", ts(ended_at)),
                    field("execution_plane", opt_text(execution_plane.as_deref())),
                    field("schema_version", schema_version.clone()),
                    field("artifacts", joined(artifacts)),
                    field("defects", joined(defects)),
                    field("model_invocations", model_invocations.len().to_string()),
                ];
                if let Some(spend) = spend {
                    spend_fields(&mut fields, spend);
                }
                Self {
                    kind: "stage",
                    at: ts(at),
                    fields,
                }
            }
            TimelineEvent::Approval {
                at,
                approval_id,
                gate,
                state,
                approver,
                approved_digest,
                consumer_key,
                state_changed_by,
                granted_at,
                state_changed_at,
            } => Self {
                kind: "approval",
                at: ts(at),
                fields: vec![
                    field("approval_id", approval_id.clone()),
                    field("gate", gate.clone()),
                    field("state", state.clone()),
                    field("approver", opt_text(approver.as_deref())),
                    field("approved_digest", opt_text(approved_digest.as_deref())),
                    field("consumer_key", opt_text(consumer_key.as_deref())),
                    field("state_changed_by", opt_text(state_changed_by.as_deref())),
                    field("granted_at", ts(granted_at)),
                    field("state_changed_at", opt_ts(state_changed_at.as_ref())),
                ],
            },
            TimelineEvent::Consumption {
                at,
                approval_id,
                gate,
                approved_digest,
                consumer_key,
                consumed_at,
            } => Self {
                kind: "consumption",
                at: ts(at),
                fields: vec![
                    field("approval_id", approval_id.clone()),
                    field("gate", gate.clone()),
                    field("approved_digest", approved_digest.clone()),
                    field("consumer_key", consumer_key.clone()),
                    field("consumed_at", ts(consumed_at)),
                ],
            },
            TimelineEvent::Escalation {
                at,
                gate,
                iterations,
                defects,
                disposition,
            } => {
                let mut fields = vec![
                    field("gate", gate.clone()),
                    field("iterations", iterations.to_string()),
                    field("defects", joined(defects)),
                ];
                match disposition {
                    Some(EscalationDisposition {
                        text,
                        author,
                        ruling,
                        defect_digests,
                    }) => {
                        fields.push(field("disposition_text", text.clone()));
                        fields.push(field("disposition_author", author.clone()));
                        fields.push(field("disposition_ruling", ruling.clone()));
                        fields.push(field("disposition_defect_digests", joined(defect_digests)));
                    }
                    None => fields.push(field("disposition", "-".to_owned())),
                }
                Self {
                    kind: "escalation",
                    at: ts(at),
                    fields,
                }
            }
            TimelineEvent::Disposition {
                at,
                artifact_digest,
                author,
                resolves_evidence_seq,
                resolves_record_hash,
            } => Self {
                kind: "disposition",
                at: ts(at),
                fields: vec![
                    field("artifact_digest", artifact_digest.clone()),
                    field("author", author.clone()),
                    field("resolves_evidence_seq", resolves_evidence_seq.to_string()),
                    field("resolves_record_hash", resolves_record_hash.clone()),
                ],
            },
            TimelineEvent::UnreadableRecord {
                at,
                seq,
                record_hash,
                detail,
            } => Self {
                kind: "unreadable-record",
                at: ts(at),
                fields: vec![
                    field("seq", seq.to_string()),
                    field("record_hash", record_hash.clone()),
                    field("detail", detail.clone()),
                ],
            },
            TimelineEvent::UnattributedStageSpend {
                at,
                stage_id,
                spend,
            } => {
                let mut fields = vec![field("stage_id", stage_id.clone())];
                spend_fields(&mut fields, spend);
                Self {
                    kind: "unattributed-stage-spend",
                    at: ts(at),
                    fields,
                }
            }
        }
    }
}

/// The detail page's view: the summary row, the ordered timeline, and the
/// request spend total (library-produced aggregate rendered verbatim —
/// never re-summed, lib.rs invariant).
struct DetailView {
    summary: RunRowView,
    events: Vec<EventView>,
    spend: SpendTotalsView,
}

impl DetailView {
    fn from_detail(detail: &RunDetail) -> Self {
        Self {
            summary: RunRowView::from_summary(&detail.summary),
            events: detail.events.iter().map(EventView::from_event).collect(),
            spend: SpendTotalsView::from_spend(&detail.spend),
        }
    }
}

/// One [`RunSpend`] aggregate, pre-formatted.
struct SpendTotalsView {
    cost_usd: String,
    input_tokens: i64,
    cached_input_tokens: i64,
    output_tokens: i64,
    invocations: i64,
}

impl SpendTotalsView {
    fn from_spend(spend: &RunSpend) -> Self {
        Self {
            cost_usd: cost(spend.cost_usd),
            input_tokens: spend.input_tokens,
            cached_input_tokens: spend.cached_input_tokens,
            output_tokens: spend.output_tokens,
            invocations: spend.invocations,
        }
    }
}

struct RequestSpendView {
    request_id: String,
    totals: SpendTotalsView,
}

struct SpendGroupView {
    ticket_path: String,
    totals: SpendTotalsView,
    requests: Vec<RequestSpendView>,
}

struct SpendReportView {
    groups: Vec<SpendGroupView>,
    total: SpendTotalsView,
}

impl SpendReportView {
    fn from_report(report: &SpendReport) -> Self {
        Self {
            groups: report
                .groups
                .iter()
                .map(|group| SpendGroupView {
                    ticket_path: group.ticket_path.clone(),
                    totals: SpendTotalsView::from_spend(&group.totals),
                    requests: group
                        .requests
                        .iter()
                        .map(|request| RequestSpendView {
                            request_id: request.request_id.clone(),
                            totals: SpendTotalsView::from_spend(&request.totals),
                        })
                        .collect(),
                })
                .collect(),
            total: SpendTotalsView::from_spend(&report.total),
        }
    }
}

// ---------------------------------------------------------------------------
// Templates.
// ---------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "index.html")]
struct IndexTemplate {
    depths: QueueDepths,
    filter_label: &'static str,
    rows: Vec<RunRowView>,
}

#[derive(Template)]
#[template(path = "detail.html")]
struct DetailTemplate {
    depths: QueueDepths,
    run: DetailView,
}

#[derive(Template)]
#[template(path = "spend.html")]
struct SpendTemplate {
    depths: QueueDepths,
    report: SpendReportView,
}

// ---------------------------------------------------------------------------
// Responses.
// ---------------------------------------------------------------------------

fn render<T: Template>(template: &T) -> Response {
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(error) => {
            eprintln!("dashboard: template rendering failed: {error}");
            internal_error_page()
        }
    }
}

fn status_page(status: StatusCode, body: &'static str) -> Response {
    (status, Html(body)).into_response()
}

fn bad_request_page() -> Response {
    status_page(
        StatusCode::BAD_REQUEST,
        "<!doctype html><html><body><h1>400 — unknown queue filter</h1>\
         <p>Valid values: in-flight, awaiting-ratification, escalated, \
         terminal.</p><p><a href=\"/\">Back to runs</a></p></body></html>",
    )
}

fn not_found_page() -> Response {
    status_page(
        StatusCode::NOT_FOUND,
        "<!doctype html><html><body><h1>404 — run not found</h1>\
         <p><a href=\"/\">Back to runs</a></p></body></html>",
    )
}

/// Generic 500 — the database detail goes to stderr, never to the page.
fn internal_error_page() -> Response {
    status_page(
        StatusCode::INTERNAL_SERVER_ERROR,
        "<!doctype html><html><body><h1>500 — dashboard unavailable</h1>\
         <p>The read model could not be served. Check the dashboard \
         logs.</p></body></html>",
    )
}

fn database_error_page(error: &RunsError) -> Response {
    eprintln!("dashboard: read model error: {error}");
    internal_error_page()
}

// ---------------------------------------------------------------------------
// Unit tests (DB-free). Router-level tests live alongside because they
// need the private templates; gated PostgreSQL tests are in
// `tests/dashboard_postgres.rs`.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use chrono::TimeZone;
    use tower::ServiceExt;

    fn summary(request_id: &str, queue: Queue) -> RunSummary {
        RunSummary {
            request_id: request_id.to_owned(),
            workflow_type: "feature".to_owned(),
            ticket_path: "docs/tickets/phase-3/SALSA-3-19-dashboard.md".to_owned(),
            risk_tier: "tier-2".to_owned(),
            queue,
            sub_status: runs::SubStatus::Completed,
            first_activity_at: Utc.timestamp_opt(1_766_992_800, 0).unwrap(),
            last_activity_at: Utc.timestamp_opt(1_766_992_900, 0).unwrap(),
            evidence_record_count: 3,
        }
    }

    #[test]
    fn parse_queue_accepts_exactly_the_four_frozen_spellings() {
        assert_eq!(parse_queue("in-flight"), Some(Queue::InFlight));
        assert_eq!(
            parse_queue("awaiting-ratification"),
            Some(Queue::AwaitingRatification)
        );
        assert_eq!(parse_queue("escalated"), Some(Queue::Escalated));
        assert_eq!(parse_queue("terminal"), Some(Queue::Terminal));
        assert_eq!(parse_queue("in_flight"), None);
        assert_eq!(parse_queue("In-Flight"), None);
        assert_eq!(parse_queue(""), None);
        assert_eq!(parse_queue("all"), None);
    }

    #[test]
    fn tally_counts_every_queue_including_zero() {
        let summaries = vec![
            summary("a", Queue::Terminal),
            summary("b", Queue::InFlight),
            summary("c", Queue::Terminal),
            summary("d", Queue::AwaitingRatification),
        ];
        let depths = QueueDepths::tally(&summaries);
        assert_eq!(depths.in_flight, 1);
        assert_eq!(depths.awaiting_ratification, 1);
        assert_eq!(depths.escalated, 0);
        assert_eq!(depths.terminal, 2);
    }

    #[test]
    fn filtering_preserves_list_order_and_drops_nothing_else() {
        let summaries = [
            summary("newest", Queue::Terminal),
            summary("middle", Queue::InFlight),
            summary("oldest", Queue::Terminal),
        ];
        let filter = Some(Queue::Terminal);
        let kept: Vec<&str> = summaries
            .iter()
            .filter(|s| filter.is_none_or(|queue| queue == s.queue))
            .map(|s| s.request_id.as_str())
            .collect();
        assert_eq!(kept, ["newest", "oldest"]);
    }

    /// Encoding safety (discovery §4): the row link is produced by askama's
    /// `|urlencode_strict`, and interpolated text is HTML-escaped.
    #[test]
    fn index_template_percent_encodes_links_and_escapes_html() {
        let mut row = summary("weird/id?x=1 y#frag", Queue::InFlight);
        row.ticket_path = "<script>alert(1)</script>".to_owned();
        let html = IndexTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            rows: vec![RunRowView::from_summary(&row)],
        }
        .render()
        .expect("index template renders");
        assert!(
            html.contains("href=\"/runs/weird%2Fid%3Fx%3D1%20y%23frag\""),
            "strict percent-encoding of the path segment, got: {html}"
        );
        // askama's Html escaper emits numeric character references.
        assert!(
            html.contains("&#60;script&#62;alert(1)&#60;/script&#62;"),
            "HTML-escaped ticket path"
        );
        assert!(!html.contains("<script>alert(1)</script>"));
    }

    /// A plain UUID is untouched by `|urlencode_strict` (all unreserved
    /// characters) — links to real runs are the id verbatim.
    #[test]
    fn index_template_leaves_uuid_links_verbatim() {
        let row = summary("0193c9e4-7f3a-7000-8000-0123456789ab", Queue::Terminal);
        let html = IndexTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            rows: vec![RunRowView::from_summary(&row)],
        }
        .render()
        .expect("index template renders");
        assert!(html.contains("href=\"/runs/0193c9e4-7f3a-7000-8000-0123456789ab\""));
    }

    /// Template encoding and axum `Path` decoding are inverses: the href
    /// generated for a hostile id round-trips through a real axum router
    /// back to the original string.
    #[tokio::test]
    async fn generated_href_round_trips_through_axum_path_decoding() {
        let original = "weird/id?x=1 y#frag";
        let row = summary(original, Queue::InFlight);
        let html = IndexTemplate {
            depths: QueueDepths::tally(std::slice::from_ref(&row)),
            filter_label: "all",
            rows: vec![RunRowView::from_summary(&row)],
        }
        .render()
        .expect("index template renders");
        let needle = "href=\"/runs/";
        let start = html.find(needle).expect("row link present") + needle.len();
        let end = html[start..].find('"').expect("closing quote") + start;
        let uri = format!("/runs/{}", &html[start..end]);

        let echo = Router::new().route(
            "/runs/{request_id}",
            get(|Path(request_id): Path<String>| async move { request_id }),
        );
        let response = echo
            .oneshot(Request::get(&uri).body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), 1024).await.unwrap();
        assert_eq!(std::str::from_utf8(&body).unwrap(), original);
    }

    // -- Router tests against an unreachable lazy pool: anything that
    //    answers below proves it never needed the database. -------------

    fn offline_router() -> Router {
        let pool = read_only_pool("postgres://factory_boot_probe@127.0.0.1:1/void")
            .expect("parseable URL");
        router(DashboardState::new(RunsStore::new(pool)))
    }

    async fn send(router: Router, request: Request<Body>) -> (StatusCode, String) {
        let response = router.oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn mutation_methods_are_rejected_on_every_route() {
        for path in ["/", "/health", "/runs/some-id", "/spend"] {
            for method in ["POST", "PUT", "PATCH", "DELETE"] {
                let request = Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap();
                let (status, _) = send(offline_router(), request).await;
                assert_eq!(
                    status,
                    StatusCode::METHOD_NOT_ALLOWED,
                    "{method} {path} must be 405"
                );
            }
        }
    }

    #[tokio::test]
    async fn health_is_database_independent_and_serves_head() {
        let (status, body) = send(
            offline_router(),
            Request::get("/health").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, "ok");

        let (status, body) = send(
            offline_router(),
            Request::builder()
                .method("HEAD")
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.is_empty(), "HEAD responses carry no body");
    }

    #[tokio::test]
    async fn invalid_queue_filter_is_a_400_before_any_database_access() {
        let (status, body) = send(
            offline_router(),
            Request::get("/?queue=bogus").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(body.contains("unknown queue filter"));
    }

    #[tokio::test]
    async fn malformed_run_id_is_a_404_before_any_database_access() {
        let (status, _) = send(
            offline_router(),
            Request::get("/runs/not-a-uuid")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn database_failures_are_all_or_nothing_500s() {
        for uri in [
            "/",
            "/?queue=terminal",
            "/runs/0193c9e4-7f3a-7000-8000-0123456789ab",
            "/spend",
        ] {
            let (status, body) = send(
                offline_router(),
                Request::get(uri).body(Body::empty()).unwrap(),
            )
            .await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "GET {uri}");
            assert!(
                body.contains("dashboard unavailable"),
                "generic page without database detail: {body}"
            );
            assert!(!body.contains("postgres"), "no connection detail leaks");
        }
    }

    #[tokio::test]
    async fn unknown_paths_are_404() {
        let (status, _) = send(
            offline_router(),
            Request::get("/nope").body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
