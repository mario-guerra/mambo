//! `mambo runs` — the operator runs index (SALSA-3-17) plus the
//! per-request timeline (`runs show`) and spend roll-ups (`runs spend`)
//! (SALSA-3-18).
//!
//! A thin adapter over the reusable [`::runs`] library: parse arguments,
//! resolve `FACTORY_WRITER_DATABASE_URL`, call the library, render. Every
//! derivation rule lives in the library — this module adds no
//! classification logic and never re-sorts the library's deterministic
//! ordering.
//!
//! Output contract:
//! - plain: one `key=value` line per run with all nine fields; an empty
//!   index prints nothing and exits 0.
//! - `--json`: exactly one line — the compact JSON array of run summaries
//!   (`[]` when empty) — then one trailing newline; no diagnostics on
//!   stdout.
//! - `show`/`spend` plain and JSON grammars per the frozen SALSA-3-18
//!   contract (implementation-delta report §8).

use std::process::ExitCode;

use ::runs::{
    Queue, RunDetail, RunSpend, RunSummary, RunsFilter, RunsStore, SpendReport, TimelineEvent,
};
use chrono::{DateTime, SecondsFormat, Utc};
use clap::ValueEnum;
use uuid::Uuid;

use crate::DATABASE_URL_ENV;

/// CLI-side spelling of [`Queue`]; clap derives the kebab-case value names
/// (`in-flight`, `awaiting-ratification`, `escalated`, `terminal`), which
/// match the library's frozen `Queue::as_str` spellings. The library crate
/// stays clap-free.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(crate) enum QueueArg {
    InFlight,
    AwaitingRatification,
    Escalated,
    Terminal,
}

impl QueueArg {
    pub(crate) const fn into_queue(self) -> Queue {
        match self {
            Self::InFlight => Queue::InFlight,
            Self::AwaitingRatification => Queue::AwaitingRatification,
            Self::Escalated => Queue::Escalated,
            Self::Terminal => Queue::Terminal,
        }
    }
}

/// Renders one run as the plain-output `key=value` line.
pub(crate) fn plain_line(summary: &RunSummary) -> String {
    format!(
        "request_id={} workflow_type={} ticket_path={} risk_tier={} queue={} sub_status={} first_activity_at={} last_activity_at={} evidence_record_count={}",
        summary.request_id,
        summary.workflow_type,
        summary.ticket_path,
        summary.risk_tier,
        summary.queue,
        summary.sub_status,
        summary
            .first_activity_at
            .to_rfc3339_opts(SecondsFormat::AutoSi, true),
        summary
            .last_activity_at
            .to_rfc3339_opts(SecondsFormat::AutoSi, true),
        summary.evidence_record_count,
    )
}

pub(crate) fn runs_command(queue: Option<QueueArg>, orphans: bool, json_output: bool) -> ExitCode {
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("runs failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("runs failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let filter = RunsFilter {
        queue: queue.map(QueueArg::into_queue),
        orphans,
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("database connection failed: {error}"))?;
        let result = RunsStore::new(pool.clone()).list(&filter).await;
        pool.close().await;
        result.map_err(|error| error.to_string())
    });
    match result {
        Ok(summaries) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string(&summaries).expect("run summaries serialize")
                );
            } else {
                for summary in &summaries {
                    println!("{}", plain_line(summary));
                }
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("runs failed: {message}");
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------------------
// SALSA-3-18: `mambo runs show <request-id>` and `mambo runs spend`.
// ---------------------------------------------------------------------------

/// Replaces every control character (U+0000–U+001F, U+007F) with U+FFFD.
/// Applied to every rendered value that is not a closed enum, digest, UUID,
/// timestamp, or number — terminal-injection hygiene for plain output.
pub(crate) fn sanitize(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_ascii_control() { '\u{FFFD}' } else { c })
        .collect()
}

fn ts(at: &DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Missing optional scalars render as the token value `-`.
fn opt_ts(at: Option<&DateTime<Utc>>) -> String {
    at.map_or_else(|| "-".to_owned(), ts)
}

fn opt_text(value: Option<&str>) -> String {
    value.map_or_else(|| "-".to_owned(), sanitize)
}

/// The five spend tokens on total/group/request lines (`cost_usd=` leads).
/// Costs `{:.2}`.
pub(crate) fn cost_tokens(spend: &RunSpend) -> String {
    format!(
        "cost_usd={:.2} input_tokens={} cached_input_tokens={} output_tokens={} invocations={}",
        spend.cost_usd,
        spend.input_tokens,
        spend.cached_input_tokens,
        spend.output_tokens,
        spend.invocations,
    )
}

/// The five spend tokens on event lines (`spend_usd=` leads). Costs `{:.2}`.
fn spend_usd_tokens(spend: &RunSpend) -> String {
    format!(
        "spend_usd={:.2} input_tokens={} cached_input_tokens={} output_tokens={} invocations={}",
        spend.cost_usd,
        spend.input_tokens,
        spend.cached_input_tokens,
        spend.output_tokens,
        spend.invocations,
    )
}

/// One event's primary line plus its two-space-indented continuation lines
/// (frozen grammar, implementation-delta report §8.2).
fn render_event(event: &TimelineEvent, lines: &mut Vec<String>) {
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
            model_invocations: _,
            spend,
            schema_version,
        } => {
            let spend_part = spend.as_ref().map_or_else(
                || {
                    "spend_usd=- input_tokens=- cached_input_tokens=- output_tokens=- invocations=-"
                        .to_owned()
                },
                spend_usd_tokens,
            );
            lines.push(format!(
                "event=stage at={} stage_id={} name={} stage_kind={} verdict={} verdict_kind={} attempts={} started_at={} ended_at={} execution_plane={} schema_version={} {}",
                ts(at),
                stage_id,
                sanitize(name),
                stage_kind,
                verdict,
                verdict_kind,
                attempts,
                ts(started_at),
                ts(ended_at),
                opt_text(execution_plane.as_deref()),
                schema_version,
                spend_part,
            ));
            // v1/v2 artifacts are `mambo artifact get` inputs; v0 artifacts
            // are legacy free text and labeled apart (§6.7).
            let label = if schema_version == "evidence-envelope.v0" {
                "v0_artifact"
            } else {
                "artifact"
            };
            for artifact in artifacts {
                lines.push(format!("  {label}={}", sanitize(artifact)));
            }
            for defect in defects {
                lines.push(format!("  defect={}", sanitize(defect)));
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
        } => {
            lines.push(format!(
                "event=approval at={} approval_id={} gate={} state={} approver={} approved_digest={} consumer_key={} state_changed_by={} granted_at={} state_changed_at={}",
                ts(at),
                approval_id,
                sanitize(gate),
                sanitize(state),
                opt_text(approver.as_deref()),
                opt_text(approved_digest.as_deref()),
                opt_text(consumer_key.as_deref()),
                opt_text(state_changed_by.as_deref()),
                ts(granted_at),
                opt_ts(state_changed_at.as_ref()),
            ));
        }
        TimelineEvent::Consumption {
            at,
            approval_id,
            gate,
            approved_digest,
            consumer_key,
            consumed_at,
        } => {
            lines.push(format!(
                "event=consumption at={} approval_id={} gate={} approved_digest={} consumer_key={} consumed_at={}",
                ts(at),
                approval_id,
                sanitize(gate),
                approved_digest,
                sanitize(consumer_key),
                ts(consumed_at),
            ));
        }
        TimelineEvent::Escalation {
            at,
            gate,
            iterations,
            defects,
            disposition,
        } => {
            lines.push(format!(
                "event=escalation at={} gate={} iterations={} disposition_ruling={} disposition_author={}",
                ts(at),
                sanitize(gate),
                iterations,
                disposition
                    .as_ref()
                    .map_or_else(|| "-".to_owned(), |d| d.ruling.clone()),
                opt_text(disposition.as_ref().map(|d| d.author.as_str())),
            ));
            for defect in defects {
                lines.push(format!("  defect={}", sanitize(defect)));
            }
            if let Some(disposition) = disposition {
                lines.push(format!(
                    "  disposition_text={}",
                    sanitize(&disposition.text)
                ));
                for digest in &disposition.defect_digests {
                    lines.push(format!("  disposition_defect_digest={digest}"));
                }
            }
        }
        TimelineEvent::Disposition {
            at,
            artifact_digest,
            author,
            resolves_evidence_seq,
            resolves_record_hash,
            record_status,
            summary,
        } => {
            lines.push(format!(
                "event=disposition at={} status={} artifact_digest={} author={} resolves_evidence_seq={} resolves_record_hash={}",
                ts(at),
                sanitize(record_status),
                artifact_digest,
                sanitize(author),
                resolves_evidence_seq,
                resolves_record_hash,
            ));
            // MAMBO-8-03: the ruling's own reason, as written. Pre-v3
            // records stated none and the line is simply absent — the
            // view never fabricates one.
            if let Some(summary) = summary {
                lines.push(format!("  disposition_summary={}", sanitize(summary)));
            }
        }
        TimelineEvent::UnreadableRecord {
            at,
            seq,
            record_hash,
            detail,
        } => {
            lines.push(format!(
                "event=unreadable-record at={} seq={} record_hash={}",
                ts(at),
                seq,
                record_hash,
            ));
            lines.push(format!("  detail={}", sanitize(detail)));
        }
        TimelineEvent::UnattributedStageSpend {
            at,
            stage_id,
            spend,
        } => {
            // stage_id last — it is arbitrary TEXT (may contain spaces).
            lines.push(format!(
                "event=unattributed-stage-spend at={} {} stage_id={}",
                ts(at),
                spend_usd_tokens(spend),
                sanitize(stage_id),
            ));
        }
        TimelineEvent::Resume { at, basis, pin } => {
            lines.push(format!(
                "event=resume at={} basis={} pin={}",
                ts(at),
                sanitize(basis),
                opt_text(pin.as_deref()),
            ));
        }
    }
}

/// The complete frozen plain rendering for `runs show`: header, events in
/// library order (never re-sorted), `total` line.
fn render_show_plain(detail: &RunDetail) -> Vec<String> {
    let mut lines = vec![plain_line(&detail.summary)];
    for event in &detail.events {
        render_event(event, &mut lines);
    }
    lines.push(format!("total {}", cost_tokens(&detail.spend)));
    lines
}

/// The complete frozen plain rendering for `runs spend`: groups in library
/// order (`unknown` last), request lines indented, grand total last.
/// Ticket paths and request ids are final tokens (they may contain spaces).
fn render_spend_plain(report: &SpendReport) -> Vec<String> {
    let mut lines = Vec::new();
    for group in &report.groups {
        lines.push(format!(
            "group {} ticket={}",
            cost_tokens(&group.totals),
            sanitize(&group.ticket_path),
        ));
        for request in &group.requests {
            lines.push(format!(
                "  request {} request_id={}",
                cost_tokens(&request.totals),
                sanitize(&request.request_id),
            ));
        }
    }
    lines.push(format!("total {}", cost_tokens(&report.total)));
    lines
}

pub(crate) fn show_command(request_id: &Uuid, json_output: bool) -> ExitCode {
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("runs failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("runs failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("database connection failed: {error}"))?;
        let result = RunsStore::new(pool.clone())
            .show(&request_id.to_string())
            .await;
        pool.close().await;
        result.map_err(|error| error.to_string())
    });
    match result {
        Ok(Some(detail)) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string(&detail).expect("run detail serializes")
                );
            } else {
                for line in render_show_plain(&detail) {
                    println!("{line}");
                }
            }
            ExitCode::SUCCESS
        }
        Ok(None) => {
            eprintln!("runs failed: request not found: {request_id}");
            ExitCode::from(crate::NOT_FOUND_EXIT_CODE)
        }
        Err(message) => {
            eprintln!("runs failed: {message}");
            ExitCode::FAILURE
        }
    }
}

pub(crate) fn spend_command(json_output: bool) -> ExitCode {
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("runs failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("runs failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("database connection failed: {error}"))?;
        let result = RunsStore::new(pool.clone()).spend().await;
        pool.close().await;
        result.map_err(|error| error.to_string())
    });
    match result {
        Ok(report) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string(&report).expect("spend report serializes")
                );
            } else {
                for line in render_spend_plain(&report) {
                    println!("{line}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("runs failed: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::runs::SubStatus;
    use chrono::DateTime;

    fn summary() -> RunSummary {
        RunSummary {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: "plan".to_owned(),
            ticket_path: "docs/tickets/phase-3/SALSA-3-17-runs-index.md".to_owned(),
            risk_tier: "T2".to_owned(),
            queue: Queue::Escalated,
            sub_status: SubStatus::EscalationGate("plan-approval".to_owned()),
            first_activity_at: DateTime::from_timestamp_micros(1_767_112_992_245_123)
                .expect("valid timestamp"),
            last_activity_at: DateTime::from_timestamp_micros(1_767_113_000_000_000)
                .expect("valid timestamp"),
            evidence_record_count: 3,
        }
    }

    #[test]
    fn queue_arg_maps_onto_library_queue() {
        assert_eq!(QueueArg::InFlight.into_queue(), Queue::InFlight);
        assert_eq!(
            QueueArg::AwaitingRatification.into_queue(),
            Queue::AwaitingRatification
        );
        assert_eq!(QueueArg::Escalated.into_queue(), Queue::Escalated);
        assert_eq!(QueueArg::Terminal.into_queue(), Queue::Terminal);
    }

    #[test]
    fn queue_arg_value_names_match_library_spellings() {
        for (arg, queue) in [
            (QueueArg::InFlight, Queue::InFlight),
            (QueueArg::AwaitingRatification, Queue::AwaitingRatification),
            (QueueArg::Escalated, Queue::Escalated),
            (QueueArg::Terminal, Queue::Terminal),
        ] {
            let value = arg
                .to_possible_value()
                .expect("value enum variant has a possible value");
            assert_eq!(value.get_name(), queue.as_str());
        }
    }

    #[test]
    fn plain_line_renders_all_nine_fields() {
        assert_eq!(
            plain_line(&summary()),
            "request_id=01900000-0000-7000-8000-000000000001 workflow_type=plan \
             ticket_path=docs/tickets/phase-3/SALSA-3-17-runs-index.md risk_tier=T2 \
             queue=escalated sub_status=plan-approval \
             first_activity_at=2025-12-30T16:43:12.245123Z \
             last_activity_at=2025-12-30T16:43:20Z evidence_record_count=3"
        );
    }

    /// SALSA-3-24: the parked sub-statuses render through the same
    /// `Display`/`label()` path as every other variant.
    #[test]
    fn plain_line_renders_parked_sub_statuses() {
        for (sub_status, label) in [
            (SubStatus::PublicationParked, "publication-parked"),
            (
                SubStatus::GateParked("gate-parked:merge-window".to_owned()),
                "gate-parked:merge-window",
            ),
        ] {
            let mut summary = summary();
            summary.queue = Queue::InFlight;
            summary.sub_status = sub_status;
            assert!(
                plain_line(&summary).contains(&format!(" sub_status={label} ")),
                "plain line renders {label}"
            );
        }
    }

    /// The frozen `--json` byte contract: a compact single-line JSON array,
    /// field order exactly as declared on `RunSummary`.
    #[test]
    fn json_output_bytes_are_frozen() {
        let listing = vec![summary()];
        let json = serde_json::to_string(&listing).expect("serializes");
        assert_eq!(
            json,
            "[{\"request_id\":\"01900000-0000-7000-8000-000000000001\",\
             \"workflow_type\":\"plan\",\
             \"ticket_path\":\"docs/tickets/phase-3/SALSA-3-17-runs-index.md\",\
             \"risk_tier\":\"T2\",\"queue\":\"escalated\",\
             \"sub_status\":\"plan-approval\",\
             \"first_activity_at\":\"2025-12-30T16:43:12.245123Z\",\
             \"last_activity_at\":\"2025-12-30T16:43:20Z\",\
             \"evidence_record_count\":3}]"
        );
        let empty: Vec<RunSummary> = Vec::new();
        assert_eq!(serde_json::to_string(&empty).expect("serializes"), "[]");
    }

    // --- SALSA-3-18 renderers (frozen grammar §8.2/§8.4) ---------------

    use ::runs::{
        EscalationDisposition, RequestSpend, RunDetail, RunSpend, SpendGroup, SpendReport,
        TimelineEvent,
    };

    fn at(micros: i64) -> chrono::DateTime<Utc> {
        chrono::DateTime::from_timestamp_micros(micros).expect("valid timestamp")
    }

    fn spend(cost: f64) -> RunSpend {
        RunSpend {
            cost_usd: cost,
            input_tokens: 100,
            cached_input_tokens: 10,
            output_tokens: 50,
            invocations: 2,
        }
    }

    #[test]
    fn sanitize_replaces_control_characters_only() {
        assert_eq!(sanitize("plain text"), "plain text");
        assert_eq!(
            sanitize("evil\x1b[2Jcode\x00and\x7fdel"),
            "evil\u{FFFD}[2Jcode\u{FFFD}and\u{FFFD}del"
        );
        // Non-control unicode passes through.
        assert_eq!(sanitize("tickét"), "tickét");
    }

    #[test]
    fn show_plain_grammar_is_frozen() {
        let detail = RunDetail {
            summary: summary(),
            events: vec![
                TimelineEvent::Stage {
                    at: at(1_767_112_992_245_123),
                    stage_id: "01900000-0000-7000-8000-0000000000aa".to_owned(),
                    name: "architect".to_owned(),
                    stage_kind: "probabilistic".to_owned(),
                    verdict: "pass".to_owned(),
                    verdict_kind: "pass-fail".to_owned(),
                    attempts: 1,
                    started_at: at(1_767_112_992_245_123),
                    ended_at: at(1_767_113_000_000_000),
                    execution_plane: None,
                    defects: vec!["minor\nissue".to_owned()],
                    artifacts: vec![format!("sha256:{}", "a".repeat(64))],
                    model_invocations: Vec::new(),
                    spend: Some(spend(1.25)),
                    schema_version: "evidence-envelope.v2".to_owned(),
                },
                TimelineEvent::Escalation {
                    at: at(1_767_113_000_000_000),
                    gate: "plan-approval".to_owned(),
                    iterations: 3,
                    defects: vec!["d1".to_owned()],
                    disposition: Some(EscalationDisposition {
                        text: "approved with caveats".to_owned(),
                        author: "operator".to_owned(),
                        ruling: "approve".to_owned(),
                        defect_digests: vec![format!("sha256:{}", "b".repeat(64))],
                    }),
                },
                TimelineEvent::UnreadableRecord {
                    at: at(1_767_113_000_000_000),
                    seq: 4,
                    record_hash: "c".repeat(64),
                    detail: "bad json".to_owned(),
                },
                TimelineEvent::UnattributedStageSpend {
                    at: at(1_767_113_000_000_000),
                    stage_id: "orphan stage".to_owned(),
                    spend: spend(0.50),
                },
            ],
            spend: spend(1.75),
        };
        let lines = render_show_plain(&detail);
        assert_eq!(lines[0], plain_line(&summary()));
        assert_eq!(
            lines[1],
            "event=stage at=2025-12-30T16:43:12.245123Z \
             stage_id=01900000-0000-7000-8000-0000000000aa name=architect \
             stage_kind=probabilistic verdict=pass verdict_kind=pass-fail attempts=1 \
             started_at=2025-12-30T16:43:12.245123Z ended_at=2025-12-30T16:43:20Z \
             execution_plane=- schema_version=evidence-envelope.v2 \
             spend_usd=1.25 input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2"
        );
        assert_eq!(lines[2], format!("  artifact=sha256:{}", "a".repeat(64)));
        assert_eq!(lines[3], "  defect=minor\u{FFFD}issue");
        assert_eq!(
            lines[4],
            "event=escalation at=2025-12-30T16:43:20Z gate=plan-approval iterations=3 \
             disposition_ruling=approve disposition_author=operator"
        );
        assert_eq!(lines[5], "  defect=d1");
        assert_eq!(lines[6], "  disposition_text=approved with caveats");
        assert_eq!(
            lines[7],
            format!("  disposition_defect_digest=sha256:{}", "b".repeat(64))
        );
        assert_eq!(
            lines[8],
            format!(
                "event=unreadable-record at=2025-12-30T16:43:20Z seq=4 record_hash={}",
                "c".repeat(64)
            )
        );
        assert_eq!(lines[9], "  detail=bad json");
        // Arbitrary-TEXT stage_id is the final token.
        assert_eq!(
            lines[10],
            "event=unattributed-stage-spend at=2025-12-30T16:43:20Z spend_usd=0.50 \
             input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2 \
             stage_id=orphan stage"
        );
        assert_eq!(
            lines[11],
            "total cost_usd=1.75 input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2"
        );
        assert_eq!(lines.len(), 12);
    }

    #[test]
    fn stage_without_spend_renders_dash_tokens_and_v0_artifact_label() {
        let stage = TimelineEvent::Stage {
            at: at(1_767_112_992_245_123),
            stage_id: "01900000-0000-7000-8000-0000000000aa".to_owned(),
            name: "architect".to_owned(),
            stage_kind: "deterministic".to_owned(),
            verdict: "pass".to_owned(),
            verdict_kind: "pass-fail".to_owned(),
            attempts: 1,
            started_at: at(1_767_112_992_245_123),
            ended_at: at(1_767_113_000_000_000),
            execution_plane: Some("linux-container".to_owned()),
            defects: Vec::new(),
            artifacts: vec!["legacy note".to_owned()],
            model_invocations: Vec::new(),
            spend: None,
            schema_version: "evidence-envelope.v0".to_owned(),
        };
        let mut lines = Vec::new();
        render_event(&stage, &mut lines);
        assert!(lines[0].ends_with(
            "execution_plane=linux-container schema_version=evidence-envelope.v0 \
             spend_usd=- input_tokens=- cached_input_tokens=- output_tokens=- invocations=-"
        ));
        assert_eq!(lines[1], "  v0_artifact=legacy note");
    }

    #[test]
    fn approval_and_consumption_lines_are_frozen() {
        let approval = TimelineEvent::Approval {
            at: at(1_767_113_000_000_000),
            approval_id: "01900000-0000-7000-8000-00000000000a".to_owned(),
            gate: "plan-approval".to_owned(),
            state: "consumed".to_owned(),
            approver: Some("operator".to_owned()),
            approved_digest: Some(format!("sha256:{}", "a".repeat(64))),
            consumer_key: None,
            state_changed_by: None,
            granted_at: at(1_767_113_000_000_000),
            state_changed_at: None,
        };
        let mut lines = Vec::new();
        render_event(&approval, &mut lines);
        assert_eq!(
            lines,
            vec![format!(
                "event=approval at=2025-12-30T16:43:20Z \
                 approval_id=01900000-0000-7000-8000-00000000000a gate=plan-approval \
                 state=consumed approver=operator approved_digest=sha256:{} \
                 consumer_key=- state_changed_by=- granted_at=2025-12-30T16:43:20Z \
                 state_changed_at=-",
                "a".repeat(64)
            )]
        );
        let consumption = TimelineEvent::Consumption {
            at: at(1_767_113_000_000_000),
            approval_id: "01900000-0000-7000-8000-00000000000a".to_owned(),
            gate: "plan-approval".to_owned(),
            approved_digest: format!("sha256:{}", "a".repeat(64)),
            consumer_key: "builder".to_owned(),
            consumed_at: at(1_767_113_000_000_000),
        };
        let mut lines = Vec::new();
        render_event(&consumption, &mut lines);
        assert_eq!(
            lines,
            vec![format!(
                "event=consumption at=2025-12-30T16:43:20Z \
                 approval_id=01900000-0000-7000-8000-00000000000a gate=plan-approval \
                 approved_digest=sha256:{} consumer_key=builder \
                 consumed_at=2025-12-30T16:43:20Z",
                "a".repeat(64)
            )]
        );
    }

    #[test]
    fn spend_plain_grammar_is_frozen() {
        let report = SpendReport {
            groups: vec![
                SpendGroup {
                    ticket_path: "docs/tickets/phase 3/a.md".to_owned(),
                    totals: spend(3.00),
                    requests: vec![RequestSpend {
                        request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
                        totals: spend(3.00),
                    }],
                },
                SpendGroup {
                    ticket_path: "unknown".to_owned(),
                    totals: spend(0.50),
                    requests: vec![RequestSpend {
                        request_id: "free text id".to_owned(),
                        totals: spend(0.50),
                    }],
                },
            ],
            total: spend(3.50),
            models: Vec::new(),
            stages: Vec::new(),
        };
        let lines = render_spend_plain(&report);
        assert_eq!(
            lines,
            vec![
                "group cost_usd=3.00 input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2 ticket=docs/tickets/phase 3/a.md".to_owned(),
                "  request cost_usd=3.00 input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2 request_id=01900000-0000-7000-8000-000000000001".to_owned(),
                "group cost_usd=0.50 input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2 ticket=unknown".to_owned(),
                "  request cost_usd=0.50 input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2 request_id=free text id".to_owned(),
                "total cost_usd=3.50 input_tokens=100 cached_input_tokens=10 output_tokens=50 invocations=2".to_owned(),
            ]
        );
    }

    #[test]
    fn empty_spend_report_renders_only_the_zero_total_line() {
        let report = SpendReport {
            groups: Vec::new(),
            total: RunSpend {
                cost_usd: 0.0,
                input_tokens: 0,
                cached_input_tokens: 0,
                output_tokens: 0,
                invocations: 0,
            },
            models: Vec::new(),
            stages: Vec::new(),
        };
        assert_eq!(
            render_spend_plain(&report),
            vec![
                "total cost_usd=0.00 input_tokens=0 cached_input_tokens=0 output_tokens=0 invocations=0"
                    .to_owned()
            ]
        );
    }
}
