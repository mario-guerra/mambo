//! `salsa program <epic-file>` — the program-layer dispatch verb
//! (SALSA-3-34, ADR-0012 §Decision item 1).
//!
//! Constructs a `program-request.v0` envelope around an epic brief, submits
//! it to intake (which validates, classifies, and initiates the durable
//! `ProgramWorkflow` at admission), and optionally watches the evidence
//! store until the chain's terminal record appears — the same watch loop
//! `salsa plan` uses, because a program chain lands its terminal evidence
//! under the same request id.

use std::{path::Path, process::ExitCode};

use chrono::Utc;
use serde_json::json;

use crate::plan::{
    DEFAULT_INTAKE_URL, DEFAULT_REPOSITORY_SLUG, INTAKE_URL_ENV, OPERATOR_PRINCIPAL_ENV,
    OPERATOR_TOKEN_ENV, REPOSITORY_SLUG_ENV, SubmitError, WALL_TIME_SECONDS, git_output,
    locate_in_repository, planning_budget_default, submit, ticket_title, uuid_v7, watch,
};

pub fn program_command(
    epic_file: &str,
    extra_paths: &[String],
    budget_usd: Option<f64>,
    no_watch: bool,
) -> ExitCode {
    match run(epic_file, extra_paths, budget_usd, no_watch) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("program failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(
    epic_file: &str,
    extra_paths: &[String],
    budget_usd: Option<f64>,
    no_watch: bool,
) -> Result<ExitCode, String> {
    let epic_path = Path::new(epic_file);
    if !epic_path.is_file() {
        return Err(format!("epic file '{epic_file}' does not exist"));
    }
    let (repo_root, relative_epic) = locate_in_repository(epic_path)?;
    let principal = std::env::var(OPERATOR_PRINCIPAL_ENV)
        .map_err(|_| format!("{OPERATOR_PRINCIPAL_ENV} must be set"))?;
    let token = std::env::var(OPERATOR_TOKEN_ENV)
        .map_err(|_| format!("{OPERATOR_TOKEN_ENV} must be set"))?;
    let intake_url =
        std::env::var(INTAKE_URL_ENV).unwrap_or_else(|_| DEFAULT_INTAKE_URL.to_owned());
    let repository_slug =
        std::env::var(REPOSITORY_SLUG_ENV).unwrap_or_else(|_| DEFAULT_REPOSITORY_SLUG.to_owned());
    let budget = match budget_usd {
        Some(value) => value,
        // The program layer reuses the planning budget default (ADR-0012:
        // the PM stage is planning-class) until a program-specific default
        // is ratified into the routing table.
        None => planning_budget_default(&repo_root)?,
    };
    let pinned_commit = git_output(&repo_root, &["rev-parse", "HEAD"])?;
    let request_id = uuid_v7()?;
    let title = ticket_title(epic_path)?;

    let mut paths = vec![relative_epic.clone()];
    paths.extend(extra_paths.iter().cloned());
    let envelope = json!({
        "schema_version": "program-request.v0",
        "id": request_id,
        "created_at": Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "type": "program",
        "requester": {"principal": principal, "kind": "human"},
        "purpose": format!(
            "Produce a Product Requirements Document for epic {title}, exactly as \
             scoped by the epic brief included in the declared targets. The PRD must \
             honor the PM workflow contract: executive summary, problem statement, \
             user personas, user journeys, and prioritized feature requirements, with \
             the epic's budget envelope restated verbatim. Flag any conflict with \
             frozen contracts as an escalation rather than planning around it."
        ),
        "targets": [{"repo": repository_slug, "ref": pinned_commit, "paths": paths}],
        "outcome": format!("A ratified PRD for epic {title}"),
        "risk": {"tier": "T0", "reversibility": "reversible"},
        "authority": {"max_credential_ttl_seconds": 300},
        "budgets": {"wall_time_seconds": WALL_TIME_SECONDS, "cost_usd": budget},
        "execution_profile": {"plane_requirements": ["linux-container"]},
        "rollout_profile": "plan-only",
    });

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let admission = match runtime.block_on(submit(&intake_url, &token, &envelope)) {
        Ok(admission) => admission,
        Err(SubmitError::TicketLint(_)) => {
            // Epics are free-form: intake never ticket-lints program
            // requests, so this arm is unreachable in practice; render it
            // opaquely if it ever appears.
            return Err("intake returned a ticket-lint refusal for an epic".to_owned());
        }
        Err(SubmitError::Other(error)) => return Err(error),
    };
    let invocation_id = admission["invocation_id"].as_str().unwrap_or("(unknown)");
    println!("request id:    {request_id}");
    println!("invocation id: {invocation_id}");
    println!(
        "risk tier:     {}",
        admission["risk_tier"].as_str().unwrap_or("(unknown)")
    );
    if no_watch {
        return Ok(ExitCode::SUCCESS);
    }

    let database_url = std::env::var(crate::DATABASE_URL_ENV)
        .map_err(|_| format!("{} must be set to watch the run", crate::DATABASE_URL_ENV))?;
    runtime.block_on(watch(&database_url, &request_id))
}
