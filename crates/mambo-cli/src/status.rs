//! `mambo status <ticket>` — the ticket-centric rollup (SALSA-3-33).
//!
//! A thin adapter over [`::runs::RunsStore::ticket_status`]: parse the
//! selector, resolve `FACTORY_WRITER_DATABASE_URL`, call the library,
//! render. Selector resolution, dispatch ordering, take numbering,
//! current-run selection, spend aggregation, and escalation collection all
//! live in the library — this module adds no derivation logic.
//!
//! Output contract:
//! - plain: a `ticket=` header, one `run …` line per run (the SALSA-3-17
//!   nine-field grammar prefixed with `take=` and `current=`), a
//!   `current …` line, a `spend …` line, and one `open_escalation …` line
//!   per escalated run. A no-runs ticket prints a single `no runs for
//!   ticket …` line and exits 0.
//! - `--json`: exactly one line — the compact rollup object (see the
//!   `--json` help text for the shape) — then one trailing newline; a
//!   no-runs ticket emits the same shape with empty runs and zero spend.
//! - An ambiguous short id is refused on stderr with the candidate paths
//!   and a nonzero exit; it is never silently resolved.

use std::process::ExitCode;

use ::runs::{RunsStore, TicketStatus, TicketStatusOutcome};

use crate::{
    DATABASE_URL_ENV,
    runs::{cost_tokens, plain_line, sanitize},
};

pub(crate) fn status_command(ticket: &str, json_output: bool) -> ExitCode {
    let database_url = match crate::database_url() {
        Ok(url) => url,
        Err(_) => {
            eprintln!("status failed: {DATABASE_URL_ENV} is not set");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("status failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    let result = runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(|error| format!("database connection failed: {error}"))?;
        let result = RunsStore::new(pool.clone()).ticket_status(ticket).await;
        pool.close().await;
        result.map_err(|error| error.to_string())
    });
    match result {
        Ok(TicketStatusOutcome::Status(status)) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string(&status).expect("ticket status serializes")
                );
            } else {
                for line in render_status(&status) {
                    println!("{line}");
                }
            }
            ExitCode::SUCCESS
        }
        Ok(TicketStatusOutcome::NoRuns { ticket }) => {
            if json_output {
                println!(
                    "{}",
                    serde_json::to_string(&TicketStatus::empty(&ticket))
                        .expect("ticket status serializes")
                );
            } else {
                println!("no runs for ticket {}", sanitize(&ticket));
            }
            ExitCode::SUCCESS
        }
        Ok(TicketStatusOutcome::Ambiguous { ticket, candidates }) => {
            eprintln!(
                "status failed: ambiguous ticket id \"{}\"; candidates:",
                sanitize(&ticket)
            );
            for candidate in &candidates {
                eprintln!("  {}", sanitize(candidate));
            }
            ExitCode::FAILURE
        }
        Err(message) => {
            eprintln!("status failed: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Renders the plain-output lines for one resolved rollup.
fn render_status(status: &TicketStatus) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("ticket={}", sanitize(&status.ticket_path)));
    for run in &status.runs {
        lines.push(format!(
            "run take={} current={} {}",
            run.take.map_or_else(|| "-".to_owned(), |t| t.to_string()),
            run.current,
            plain_line(&run.summary),
        ));
    }
    if let Some(current) = &status.current {
        let (stage, attempts, verdict) = current.stage.as_ref().map_or_else(
            || ("-".to_owned(), "-".to_owned(), "-".to_owned()),
            |stage| {
                (
                    sanitize(&stage.name),
                    stage.attempts.to_string(),
                    sanitize(&stage.verdict),
                )
            },
        );
        lines.push(format!(
            "current request_id={} take={} queue={} sub_status={} stage={} attempts={} verdict={}",
            current.request_id,
            current
                .take
                .map_or_else(|| "-".to_owned(), |t| t.to_string()),
            current.queue,
            current.sub_status,
            stage,
            attempts,
            verdict,
        ));
    }
    lines.push(format!("spend {}", cost_tokens(&status.spend)));
    for escalation in &status.open_escalations {
        lines.push(format!(
            "open_escalation request_id={} gate={}",
            escalation.request_id,
            sanitize(&escalation.gate),
        ));
    }
    lines
}

#[cfg(test)]
mod tests {
    use ::runs::{
        CurrentRun, CurrentStage, OpenEscalation, Queue, RunSpend, RunSummary, SubStatus,
        TicketStatusRun,
    };
    use chrono::DateTime;

    use super::*;

    fn summary(request_id: &str, workflow_type: &str) -> RunSummary {
        RunSummary {
            request_id: request_id.to_owned(),
            program_activity: None,
            parent_request_id: None,
            workflow_type: workflow_type.to_owned(),
            ticket_path: "docs/tickets/phase-3/SALSA-3-33-work-item-status.md".to_owned(),
            risk_tier: "T2".to_owned(),
            queue: Queue::InFlight,
            sub_status: SubStatus::DispatchedAwaitingEvidence,
            first_activity_at: DateTime::from_timestamp_micros(1_767_112_992_245_123)
                .expect("valid timestamp"),
            last_activity_at: DateTime::from_timestamp_micros(1_767_112_992_245_123)
                .expect("valid timestamp"),
            evidence_record_count: 0,
        }
    }

    #[test]
    fn plain_grammar_is_stable() {
        let status = TicketStatus {
            ticket_path: "docs/tickets/phase-3/SALSA-3-33-work-item-status.md".to_owned(),
            runs: vec![
                TicketStatusRun {
                    take: None,
                    current: false,
                    summary: summary("01900000-0000-7000-8000-000000000001", "plan"),
                },
                TicketStatusRun {
                    take: Some(1),
                    current: true,
                    summary: summary("01900000-0000-7000-8000-000000000002", "execute"),
                },
            ],
            current: Some(CurrentRun {
                request_id: "01900000-0000-7000-8000-000000000002".to_owned(),
                take: Some(1),
                queue: Queue::InFlight,
                sub_status: SubStatus::DispatchedAwaitingEvidence,
                stage: Some(CurrentStage {
                    name: "review".to_owned(),
                    verdict: "fail".to_owned(),
                    attempts: 3,
                }),
            }),
            spend: RunSpend {
                cost_usd: 1.75,
                input_tokens: 100,
                cached_input_tokens: 10,
                output_tokens: 50,
                invocations: 2,
            },
            open_escalations: vec![OpenEscalation {
                request_id: "01900000-0000-7000-8000-000000000001".to_owned(),
                gate: "plan-approval".to_owned(),
            }],
        };
        let lines = render_status(&status);
        assert_eq!(
            lines,
            vec![
                "ticket=docs/tickets/phase-3/SALSA-3-33-work-item-status.md".to_owned(),
                "run take=- current=false request_id=01900000-0000-7000-8000-000000000001 \
                 workflow_type=plan \
                 ticket_path=docs/tickets/phase-3/SALSA-3-33-work-item-status.md risk_tier=T2 \
                 queue=in-flight sub_status=dispatched-awaiting-evidence \
                 first_activity_at=2025-12-30T16:43:12.245123Z \
                 last_activity_at=2025-12-30T16:43:12.245123Z evidence_record_count=0"
                    .to_owned(),
                "run take=1 current=true request_id=01900000-0000-7000-8000-000000000002 \
                 workflow_type=execute \
                 ticket_path=docs/tickets/phase-3/SALSA-3-33-work-item-status.md risk_tier=T2 \
                 queue=in-flight sub_status=dispatched-awaiting-evidence \
                 first_activity_at=2025-12-30T16:43:12.245123Z \
                 last_activity_at=2025-12-30T16:43:12.245123Z evidence_record_count=0"
                    .to_owned(),
                "current request_id=01900000-0000-7000-8000-000000000002 take=1 \
                 queue=in-flight sub_status=dispatched-awaiting-evidence stage=review \
                 attempts=3 verdict=fail"
                    .to_owned(),
                "spend cost_usd=1.75 input_tokens=100 cached_input_tokens=10 output_tokens=50 \
                 invocations=2"
                    .to_owned(),
                "open_escalation request_id=01900000-0000-7000-8000-000000000001 \
                 gate=plan-approval"
                    .to_owned(),
            ]
        );
    }

    #[test]
    fn current_without_stage_renders_dash_tokens() {
        let status = TicketStatus {
            ticket_path: "t.md".to_owned(),
            runs: Vec::new(),
            current: Some(CurrentRun {
                request_id: "01900000-0000-7000-8000-000000000002".to_owned(),
                take: None,
                queue: Queue::InFlight,
                sub_status: SubStatus::Planning,
                stage: None,
            }),
            spend: RunSpend::zero(),
            open_escalations: Vec::new(),
        };
        let lines = render_status(&status);
        assert_eq!(
            lines[1],
            "current request_id=01900000-0000-7000-8000-000000000002 take=- queue=in-flight \
             sub_status=planning stage=- attempts=- verdict=-"
        );
    }
}
