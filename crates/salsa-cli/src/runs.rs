//! `salsa runs` — the operator runs index (SALSA-3-17).
//!
//! A thin adapter over the reusable [`::runs`] library: parse arguments,
//! resolve `FACTORY_WRITER_DATABASE_URL`, call [`RunsStore::list`], render.
//! Every queue-derivation rule lives in the library — this module adds no
//! classification logic and never re-sorts the library's deterministic
//! ordering.
//!
//! Output contract:
//! - plain: one `key=value` line per run with all nine fields; an empty
//!   index prints nothing and exits 0.
//! - `--json`: exactly one line — the compact JSON array of run summaries
//!   (`[]` when empty) — then one trailing newline; no diagnostics on
//!   stdout.

use std::process::ExitCode;

use ::runs::{Queue, RunSummary, RunsFilter, RunsStore};
use chrono::SecondsFormat;
use clap::ValueEnum;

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
fn plain_line(summary: &RunSummary) -> String {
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

pub(crate) fn runs_command(queue: Option<QueueArg>, json_output: bool) -> ExitCode {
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

#[cfg(test)]
mod tests {
    use super::*;
    use ::runs::SubStatus;
    use chrono::DateTime;

    fn summary() -> RunSummary {
        RunSummary {
            request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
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
}
