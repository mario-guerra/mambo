//! `mambo program <epic-file>` — the program-layer dispatch verb
//! (SALSA-3-34, ADR-0012 §Decision item 1).
//!
//! Constructs a `program-request.v0` envelope around an epic brief, submits
//! it to intake (which validates, classifies, and initiates the durable
//! `ProgramWorkflow` at admission), and optionally watches the evidence
//! store until the chain's terminal record appears — the same watch loop
//! `mambo plan` uses, because a program chain lands its terminal evidence
//! under the same request id.

use std::{path::Path, process::ExitCode};

use chrono::Utc;
use serde_json::json;

use crate::plan::{
    DEFAULT_INTAKE_URL, DEFAULT_REPOSITORY_SLUG, INTAKE_URL_ENV, OPERATOR_PRINCIPAL_ENV,
    OPERATOR_TOKEN_ENV, PreparedSubmission, REPOSITORY_SLUG_ENV, SubmissionEnv, SubmitError,
    WALL_TIME_SECONDS, git_output, locate_in_repository, planning_budget_default, submit,
    ticket_title, uuid_v7, watch,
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

/// Builds the `program-request.v0` envelope shared by the CLI and governed
/// MCP submission surfaces.
pub fn prepare_program_submission(
    repo_root: &Path,
    relative_epic: &str,
    epic_path: &Path,
    extra_paths: &[String],
    budget_usd: Option<f64>,
    env: &SubmissionEnv,
) -> Result<PreparedSubmission, String> {
    let budget = match budget_usd {
        Some(value) => value,
        None => planning_budget_default(repo_root)?,
    };
    let pinned_commit = git_output(repo_root, &["rev-parse", "HEAD"])?;
    let request_id = uuid_v7()?;
    let title = ticket_title(epic_path)?;

    let mut paths = vec![relative_epic.to_owned()];
    paths.extend(extra_paths.iter().cloned());
    let envelope = json!({
        "schema_version": "program-request.v0",
        "id": request_id,
        "created_at": Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "type": "program",
        "requester": {"principal": env.principal, "kind": "human"},
        "purpose": format!(
            "Produce a Product Requirements Document for epic {title}, exactly as \
             scoped by the epic brief included in the declared targets. The PRD must \
             honor the PM workflow contract: executive summary, problem statement, \
             user personas, user journeys, and prioritized feature requirements, with \
             the epic's product budgets restated verbatim. The required `Budget envelope: \
             ${budget:.2} USD` line records only this planning run's model-spend ceiling \
             and does not replace any product, feature, session, or delivery budget. Flag \
             any conflict with frozen contracts as an escalation rather than planning \
             around it."
        ),
        "targets": [{"repo": env.repository_slug, "ref": pinned_commit, "paths": paths}],
        "outcome": format!("A ratified PRD for epic {title}"),
        "risk": {"tier": "T0", "reversibility": "reversible"},
        "authority": {"max_credential_ttl_seconds": 300},
        "budgets": {"wall_time_seconds": WALL_TIME_SECONDS, "cost_usd": budget},
        "execution_profile": {"plane_requirements": ["linux-container"]},
        "rollout_profile": "plan-only",
    });
    Ok(PreparedSubmission {
        request_id,
        envelope,
    })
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
    let env = SubmissionEnv {
        principal: std::env::var(OPERATOR_PRINCIPAL_ENV)
            .map_err(|_| format!("{OPERATOR_PRINCIPAL_ENV} must be set"))?,
        token: std::env::var(OPERATOR_TOKEN_ENV)
            .map_err(|_| format!("{OPERATOR_TOKEN_ENV} must be set"))?,
        intake_url: std::env::var(INTAKE_URL_ENV).unwrap_or_else(|_| DEFAULT_INTAKE_URL.to_owned()),
        repository_slug: std::env::var(REPOSITORY_SLUG_ENV)
            .unwrap_or_else(|_| DEFAULT_REPOSITORY_SLUG.to_owned()),
    };
    let PreparedSubmission {
        request_id,
        envelope,
    } = prepare_program_submission(
        &repo_root,
        &relative_epic,
        epic_path,
        extra_paths,
        budget_usd,
        &env,
    )?;

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let admission = match runtime.block_on(submit(&env.intake_url, &env.token, &envelope)) {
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

#[cfg(test)]
mod tests {
    use super::prepare_program_submission;
    use crate::plan::SubmissionEnv;
    use std::{fs, process::Command};

    fn git(root: &std::path::Path, args: &[&str]) {
        let output = Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn prepared_program_uses_program_schema_and_declares_only_the_epic() {
        let root = std::env::temp_dir().join(format!("mambo-program-{}", uuid::Uuid::now_v7()));
        fs::create_dir_all(root.join("docs/epics")).expect("epic directory");
        let epic = root.join("docs/epics/MAMBO-E-99.md");
        fs::write(&epic, "# MAMBO-E-99 — Test epic\n").expect("epic");
        git(&root, &["init", "-q"]);
        git(&root, &["config", "user.email", "test@example.invalid"]);
        git(&root, &["config", "user.name", "MAMBO Test"]);
        git(&root, &["add", "docs/epics/MAMBO-E-99.md"]);
        git(&root, &["commit", "-q", "-m", "seed"]);

        let prepared = prepare_program_submission(
            &root,
            "docs/epics/MAMBO-E-99.md",
            &epic,
            &[],
            Some(12.0),
            &SubmissionEnv {
                principal: "operator/test".to_owned(),
                token: "secret".to_owned(),
                intake_url: "http://intake.invalid".to_owned(),
                repository_slug: "example/repo".to_owned(),
            },
        )
        .expect("program submission");

        assert_eq!(prepared.envelope["schema_version"], "program-request.v0");
        assert_eq!(prepared.envelope["type"], "program");
        assert_eq!(
            prepared.envelope["targets"][0]["paths"],
            serde_json::json!(["docs/epics/MAMBO-E-99.md"])
        );
        assert_eq!(prepared.envelope["budgets"]["cost_usd"], 12.0);
        assert!(
            prepared.envelope["purpose"]
                .as_str()
                .expect("purpose")
                .contains("planning run's model-spend ceiling")
        );
        fs::remove_dir_all(root).expect("remove fixture");
    }
}
