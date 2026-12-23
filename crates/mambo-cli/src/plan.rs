//! `mambo plan <ticket-file>` — the operator dispatch verb (SALSA-2-12 N4).
//!
//! Constructs a `request-envelope.v0` exactly as the planning harness does,
//! submits it to intake (which enqueues the engine run at admission),
//! and watches attribution progress until the terminal evidence record for
//! the request appears in the evidence store.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    str::FromStr,
    time::Duration,
};

use chrono::Utc;
use evidence::EvidenceStore;
use model_gateway::RoutingTable;
use serde_json::{Value, json};
use sqlx::Row;

pub const INTAKE_URL_ENV: &str = "MAMBO_INTAKE_URL";
pub const OPERATOR_TOKEN_ENV: &str = "MAMBO_OPERATOR_TOKEN";
pub const OPERATOR_PRINCIPAL_ENV: &str = "MAMBO_OPERATOR_PRINCIPAL";
pub const REPOSITORY_SLUG_ENV: &str = "MAMBO_REPOSITORY_SLUG";
pub const DEFAULT_INTAKE_URL: &str = "http://127.0.0.1:3000";
/// The harness's repository slug; overridable for renamed deployments.
pub const DEFAULT_REPOSITORY_SLUG: &str = "mario-guerra/mambo";
pub(crate) const WALL_TIME_SECONDS: u64 = 3600;
const POLL_INTERVAL: Duration = Duration::from_secs(30);
/// Watch cap: the request wall-time budget plus a grace margin, after which
/// the watch reports a timeout instead of polling forever.
const WATCH_LIMIT: Duration = Duration::from_secs(WALL_TIME_SECONDS + 660);

pub fn plan_command(
    ticket_file: &str,
    extra_paths: &[String],
    budget_usd: Option<f64>,
    no_watch: bool,
) -> ExitCode {
    match run(ticket_file, extra_paths, budget_usd, no_watch) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("plan failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The environment-derived submission identity and transport: who submits,
/// with what intake token, to which intake, for which repository. The CLI
/// reads it per invocation; the MCP operator server builds the same shape
/// from its own typed principal and startup environment (MAMBO-5-09).
pub struct SubmissionEnv {
    /// The accountable requester principal.
    pub principal: String,
    /// The intake bearer token (a secret; never rendered).
    pub token: String,
    /// The intake base URL.
    pub intake_url: String,
    /// The `owner/name` slug the request targets.
    pub repository_slug: String,
}

/// Reads [`SubmissionEnv`] from the process environment, exactly as
/// `mambo plan` always has: principal and token are mandatory, intake URL
/// and repository slug carry their harness defaults.
pub fn submission_env() -> Result<SubmissionEnv, String> {
    let principal = std::env::var(OPERATOR_PRINCIPAL_ENV)
        .map_err(|_| format!("{OPERATOR_PRINCIPAL_ENV} must be set"))?;
    let token = std::env::var(OPERATOR_TOKEN_ENV)
        .map_err(|_| format!("{OPERATOR_TOKEN_ENV} must be set"))?;
    let intake_url =
        std::env::var(INTAKE_URL_ENV).unwrap_or_else(|_| DEFAULT_INTAKE_URL.to_owned());
    let repository_slug =
        std::env::var(REPOSITORY_SLUG_ENV).unwrap_or_else(|_| DEFAULT_REPOSITORY_SLUG.to_owned());
    Ok(SubmissionEnv {
        principal,
        token,
        intake_url,
        repository_slug,
    })
}

/// A built `request-envelope.v0`, ready to submit to intake.
pub struct PreparedSubmission {
    /// The minted UUIDv7 planning request id.
    pub request_id: String,
    /// The full request envelope document.
    pub envelope: Value,
}

/// Builds the `request-envelope.v0` for a located ticket, exactly as the
/// CLI always has: budget from the pinned routing table unless overridden,
/// target ref pinned to the repository HEAD, fresh UUIDv7 request id.
pub fn prepare_submission(
    repo_root: &Path,
    relative_ticket: &str,
    ticket_path: &Path,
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
    let title = ticket_title(ticket_path)?;
    let ticket_id = ticket_identifier(ticket_path);

    let mut paths = vec![relative_ticket.to_owned()];
    paths.extend(extra_paths.iter().cloned());
    let envelope = json!({
        "schema_version": "request-envelope.v0",
        "id": request_id,
        "created_at": Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        "type": "plan",
        "requester": {"principal": env.principal, "kind": "human"},
        "purpose": format!(
            "Produce an implementation plan for ticket {title}, exactly as scoped by the \
             ticket file included in the declared targets. The plan must decompose the \
             ticket into ordered implementation steps for a single builder commit, \
             honoring the ticket's acceptance criteria, Out-of-scope section, and \
             permitted-dependency list. Flag any conflict with frozen contracts as an \
             escalation rather than planning around it."
        ),
        "targets": [{"repo": env.repository_slug, "ref": pinned_commit, "paths": paths}],
        "outcome": format!("A reviewed implementation plan for ticket {ticket_id}"),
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
    ticket_file: &str,
    extra_paths: &[String],
    budget_usd: Option<f64>,
    no_watch: bool,
) -> Result<ExitCode, String> {
    let ticket_path = Path::new(ticket_file);
    if !ticket_path.is_file() {
        return Err(format!("ticket file '{ticket_file}' does not exist"));
    }
    let (repo_root, relative_ticket) = locate_in_repository(ticket_path)?;
    let env = submission_env()?;
    let prepared = prepare_submission(
        &repo_root,
        &relative_ticket,
        ticket_path,
        extra_paths,
        budget_usd,
        &env,
    )?;
    let request_id = prepared.request_id;

    // Warn-only clone preflight before any paid dispatch.
    checkout_preflight(&env.repository_slug);

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    let admission = match runtime.block_on(submit(&env.intake_url, &env.token, &prepared.envelope))
    {
        Ok(admission) => admission,
        // SALSA-3-11: intake's structured ticket-lint refusal renders every
        // violation in the canonical `mambo ticket lint` line format, so the
        // operator can fix the ticket and resubmit without consulting logs.
        Err(SubmitError::TicketLint(violations)) => {
            eprintln!("plan refused: the ticket failed the normative template lint");
            for violation in &violations {
                eprintln!(
                    "{}",
                    crate::ticket::render_violation(
                        &violation.path,
                        violation.line,
                        violation.column,
                        &violation.rule,
                        &violation.message,
                        &violation.remedy,
                    )
                );
            }
            return Ok(ExitCode::FAILURE);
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
    // MAMBO-6-07: advisory ticket-shape classification, computed and
    // recorded strictly after admission so it can never block, delay,
    // or re-route the submission. Every failure is a warning.
    match crate::shape::assess_ticket(&repo_root, ticket_path) {
        Ok(advisory) => {
            for line in advisory.lines() {
                println!("{line}");
            }
            match std::env::var(crate::DATABASE_URL_ENV) {
                Ok(database_url) => {
                    if let Err(error) = runtime.block_on(crate::shape::record_measures_at(
                        &database_url,
                        &request_id,
                        &env.principal,
                        &advisory,
                    )) {
                        eprintln!("warning: ticket-shape measures not recorded: {error}");
                    }
                }
                Err(_) => eprintln!(
                    "warning: ticket-shape measures not recorded: {} is not set",
                    crate::DATABASE_URL_ENV
                ),
            }
        }
        Err(error) => eprintln!("warning: ticket-shape advisory unavailable: {error}"),
    }
    if no_watch {
        return Ok(ExitCode::SUCCESS);
    }

    let database_url = std::env::var(crate::DATABASE_URL_ENV)
        .map_err(|_| format!("{} must be set to watch the run", crate::DATABASE_URL_ENV))?;
    runtime.block_on(watch_plan(&database_url, &request_id))
}

/// Warn-only missing-clone preflight: when the operator environment
/// exposes `MAMBO_CHECKOUT_ROOT`, verify the two operator-held clones the
/// pipeline consumes before a paid dispatch. Planning aligns
/// `<checkout-root>/<checkout-ref>` (orchestration's pinned-checkout
/// alignment; the ref defaults to intake's harness value) and execution
/// clones from the repository key's path components under the same root
/// (sandbox workspace provisioning). A client environment without the
/// variable makes this a no-op: the CLI never guesses server-side paths.
/// Submission is never blocked; the authoritative checks stay in the
/// stages.
pub fn checkout_preflight(repository_slug: &str) {
    let Ok(checkout_root) = std::env::var("MAMBO_CHECKOUT_ROOT") else {
        return;
    };
    let checkout_ref = std::env::var("MAMBO_CHECKOUT_REF").unwrap_or_else(|_| "mambo".to_owned());
    for warning in
        checkout_preflight_warnings(Path::new(&checkout_root), &checkout_ref, repository_slug)
    {
        eprintln!("{warning}");
    }
}

/// One warning per expected clone directory that is absent or has no
/// `.git` entry, each naming the missing path and the seeding command.
fn checkout_preflight_warnings(
    checkout_root: &Path,
    checkout_ref: &str,
    repository_slug: &str,
) -> Vec<String> {
    let planning = checkout_root.join(checkout_ref);
    let mut source = checkout_root.to_path_buf();
    for part in repository_slug.split('/') {
        source.push(part);
    }
    [
        (
            planning,
            "planning checkout clone (context-snapshot alignment)",
        ),
        (source, "execution source clone (workspace provisioning)"),
    ]
    .into_iter()
    .filter(|(path, _)| !path.join(".git").exists())
    .map(|(path, role)| {
        format!(
            "warning: {role} is missing: {} has no .git entry; the run will fail after \
             dispatch. Seed it with: git clone https://github.com/{repository_slug}.git {}",
            path.display(),
            path.display()
        )
    })
    .collect()
}

/// Resolves the repository root containing the ticket and the ticket's
/// repo-relative path; fails when the file lies outside a git repository.
pub fn locate_in_repository(ticket_path: &Path) -> Result<(PathBuf, String), String> {
    let ticket = ticket_path
        .canonicalize()
        .map_err(|error| format!("cannot resolve ticket path: {error}"))?;
    let parent = ticket
        .parent()
        .ok_or_else(|| "ticket file has no parent directory".to_owned())?;
    let root = git_output(parent, &["rev-parse", "--show-toplevel"])?;
    let root = PathBuf::from(root)
        .canonicalize()
        .map_err(|error| format!("cannot resolve repository root: {error}"))?;
    let relative = ticket
        .strip_prefix(&root)
        .map_err(|_| "ticket file is not inside the repository".to_owned())?;
    let relative = relative
        .to_str()
        .ok_or_else(|| "ticket path is not valid UTF-8".to_owned())?
        .to_owned();
    Ok((root, relative))
}

/// Refuses a ticket whose repository-relative path is not committed, or
/// whose working-tree bytes differ from HEAD (MAMBO-5-09 `submit_work`
/// server-side validation): the pinned target ref must actually contain
/// the ticket the operator believes it submits.
pub fn ensure_committed(repo_root: &Path, relative_ticket: &str) -> Result<(), String> {
    let committed = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["cat-file", "-e", &format!("HEAD:{relative_ticket}")])
        .output()
        .map_err(|error| format!("git cat-file: {error}"))?;
    if !committed.status.success() {
        return Err(format!(
            "ticket {relative_ticket} is not committed at HEAD of {}; commit it first — the \
             pinned target ref must contain the ticket",
            repo_root.display()
        ));
    }
    let unmodified = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["diff", "--quiet", "HEAD", "--", relative_ticket])
        .status()
        .map_err(|error| format!("git diff: {error}"))?;
    if !unmodified.success() {
        return Err(format!(
            "ticket {relative_ticket} differs from HEAD of {}; commit the working-tree \
             changes first — the pinned target ref must match the submitted ticket",
            repo_root.display()
        ));
    }
    Ok(())
}

pub(crate) fn planning_budget_default(repo_root: &Path) -> Result<f64, String> {
    let override_value = std::env::var(model_gateway::ROUTING_TABLE_PATH_ENV).ok();
    planning_budget_default_with_override(repo_root, override_value.as_deref())
}

fn planning_budget_default_with_override(
    repo_root: &Path,
    routing_override: Option<&str>,
) -> Result<f64, String> {
    let path = RoutingTable::resolve_path(repo_root, routing_override);
    let table = fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let table = RoutingTable::from_str(&table)
        .map_err(|error| format!("invalid routing table: {error}"))?;
    Ok(table.planning_budget_default_usd())
}

pub(crate) fn git_output(directory: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .output()
        .map_err(|error| format!("git {}: {error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub(crate) fn ticket_title(ticket_path: &Path) -> Result<String, String> {
    let contents = fs::read_to_string(ticket_path)
        .map_err(|error| format!("cannot read ticket file: {error}"))?;
    Ok(contents
        .lines()
        .next()
        .unwrap_or_default()
        .trim_start_matches("# ")
        .to_owned())
}

/// Derives the harness's `MAMBO-N-NN` identifier (or the historical
/// `SALSA-N-NN` shape) from the file stem, falling
/// back to the full stem for tickets outside that naming convention.
fn ticket_identifier(ticket_path: &Path) -> String {
    let stem = ticket_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let mut segments = stem.split('-');
    if let (Some(prefix), Some(phase), Some(number)) =
        (segments.next(), segments.next(), segments.next())
        && prefix.chars().all(|c| c.is_ascii_uppercase())
        && phase.chars().all(|c| c.is_ascii_digit())
        && number.chars().all(|c| c.is_ascii_digit())
        && !phase.is_empty()
        && !number.is_empty()
    {
        return format!("{prefix}-{phase}-{number}");
    }
    stem.to_owned()
}

/// RFC 9562 UUIDv7 from the system clock and `/dev/urandom`; no new
/// dependencies (mirrors the harness's inline generator).
pub(crate) fn uuid_v7() -> Result<String, String> {
    let now = Utc::now().timestamp_millis();
    let ms = u64::try_from(now).map_err(|_| "system clock before epoch".to_owned())?;
    let mut random = [0_u8; 10];
    fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut random))
        .map_err(|error| format!("cannot read /dev/urandom: {error}"))?;
    let mut bytes = [0_u8; 16];
    bytes[..6].copy_from_slice(&ms.to_be_bytes()[2..8]);
    bytes[6] = 0x70 | (random[0] & 0x0f);
    bytes[7] = random[1];
    bytes[8] = 0x80 | (random[2] & 0x3f);
    bytes[9..].copy_from_slice(&random[3..]);
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

/// How a submission failed: intake's structured SALSA-3-11 ticket-lint
/// refusal, or anything else (rendered opaquely, exactly as before).
pub enum SubmitError {
    /// The ticket failed the normative template lint at intake.
    TicketLint(Vec<LintViolation>),
    /// Any other failure, rendered opaquely.
    Other(String),
}

/// One intake ticket-lint violation, decoded from the `kind:
/// "ticket_lint"` refusal payload.
pub struct LintViolation {
    path: String,
    line: usize,
    column: usize,
    rule: String,
    message: String,
    remedy: String,
}

impl LintViolation {
    /// The canonical `mambo ticket lint` line for this violation —
    /// identical on every operator surface.
    #[must_use]
    pub fn render(&self) -> String {
        crate::ticket::render_violation(
            &self.path,
            self.line,
            self.column,
            &self.rule,
            &self.message,
            &self.remedy,
        )
    }
}

/// Decodes only intake's explicit `{"kind": "ticket_lint", "violations":
/// [...]}` refusal with every required field present and well-typed; any
/// other body — malformed, unknown, or pre-existing error shapes — returns
/// `None` so the caller preserves the opaque raw-body behavior.
fn decode_lint_refusal(body: &str) -> Option<Vec<LintViolation>> {
    let value: Value = serde_json::from_str(body).ok()?;
    if value.get("kind")?.as_str()? != "ticket_lint" {
        return None;
    }
    let violations = value.get("violations")?.as_array()?;
    if violations.is_empty() {
        return None;
    }
    let mut decoded = Vec::with_capacity(violations.len());
    for violation in violations {
        decoded.push(LintViolation {
            path: violation.get("path")?.as_str()?.to_owned(),
            line: usize::try_from(violation.get("line")?.as_u64()?).ok()?,
            column: usize::try_from(violation.get("column")?.as_u64()?).ok()?,
            rule: violation.get("rule")?.as_str()?.to_owned(),
            message: violation.get("message")?.as_str()?.to_owned(),
            remedy: violation.get("remedy")?.as_str()?.to_owned(),
        });
    }
    Some(decoded)
}

/// Submits one request envelope to intake, decoding the structured
/// ticket-lint refusal and expecting HTTP 202 with the admission facts.
pub async fn submit(intake_url: &str, token: &str, envelope: &Value) -> Result<Value, SubmitError> {
    let response = reqwest::Client::new()
        .post(format!("{}/requests", intake_url.trim_end_matches('/')))
        .bearer_auth(token)
        .json(envelope)
        .send()
        .await
        .map_err(|error| SubmitError::Other(format!("intake submission failed: {error}")))?;
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    if status.as_u16() != 202 {
        if let Some(violations) = decode_lint_refusal(&body) {
            return Err(SubmitError::TicketLint(violations));
        }
        return Err(SubmitError::Other(format!(
            "intake returned HTTP {status}: {body}"
        )));
    }
    serde_json::from_str(&body)
        .map_err(|error| SubmitError::Other(format!("intake returned invalid JSON: {error}")))
}

/// Renders the operator-readable reason lines that follow a non-accepted
/// `terminal outcome:` line (gap #58): one line per defect string of every
/// stage whose verdict is `fail`, any outcome measures not already shown as
/// a stage defect, and a pointer to the full evidence record. Works on the
/// stored envelope JSON directly so every envelope version renders the same
/// way, and tolerates missing fields rather than failing the watcher.
/// The escalation gate recorded when the product front door bounced the
/// ticket for clarification (mirrors orchestration's gate constant; the CLI
/// reads stored envelope JSON and must not depend on the orchestration crate
/// for presentation).
const PRODUCT_CLARIFICATION_GATE: &str = "product-clarification";
/// The escalation gate recorded when the commit-only member lint rejected
/// the plan (gap #56).
const COMMIT_ONLY_LINT_GATE: &str = "commit-only-lint";
/// The escalation gate recorded when the critique/revise loop exhausted its
/// budget (gap #74 batches every residual open question into its payload).
const CRITIQUE_GATE: &str = "critique";
/// The marker a stage-contract prompt requires on every open question
/// (mirrors orchestration's marker constant; see the gate-constant note).
const NEEDS_CLARIFICATION_MARKER: &str = "needs-clarification:";

/// Derives the operator-facing status from the schema-level outcome. The
/// frozen evidence schema has no `needs_clarification` or
/// `unbuildable_members` status, so both are recorded as `escalated` with a
/// distinguishing gate; the CLI presents the specific status.
fn presentation_status<'a>(status: &'a str, gate: &str) -> &'a str {
    match (status, gate) {
        ("escalated", PRODUCT_CLARIFICATION_GATE) => "needs_clarification",
        ("escalated", COMMIT_ONLY_LINT_GATE) => "unbuildable_members",
        _ => status,
    }
}

/// Renders the reason lines for the two deterministic plan-time rejections,
/// or falls back to the generic failure rendering. Clarification bounces
/// print the submitter's questions verbatim and numbered; commit-only lint
/// rejections name each offending member and the matched criterion.
fn render_terminal_reason_lines(envelope: &Value, request_id: &str) -> Vec<String> {
    let gate = envelope["outcome"]["escalation"]["gate"]
        .as_str()
        .unwrap_or("-");
    let defects: Vec<&str> = envelope["outcome"]["escalation"]["defects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut lines = Vec::new();
    match gate {
        PRODUCT_CLARIFICATION_GATE => {
            lines.push(
                "  the product front door needs answers before planning can proceed:".to_owned(),
            );
            for (index, question) in defects.iter().enumerate() {
                lines.push(format!("  question {}: {question}", index + 1));
            }
            lines.push("  amend the ticket to answer these questions, then resubmit it".to_owned());
        }
        CRITIQUE_GATE
            if defects
                .iter()
                .any(|defect| defect.contains(NEEDS_CLARIFICATION_MARKER)) =>
        {
            lines.push(
                "  the critique gate exhausted its revisions with open questions; one \
                 operator round answers them all (blocking first):"
                    .to_owned(),
            );
            for (index, question) in defects.iter().enumerate() {
                lines.push(format!("  question {}: {question}", index + 1));
            }
            lines.push(
                "  commit the ticket amendment answering these questions, then resume this \
                 same run in place:"
                    .to_owned(),
            );
            lines.push(format!(
                "  mambo escalation resolve {request_id} --decision accept --approver \
                 <principal> --disposition-file <answers.md> --answer-clarifications"
            ));
        }
        COMMIT_ONLY_LINT_GATE => {
            lines.push(
                "  plan rejected: these members cannot be completed by workspace commits alone:"
                    .to_owned(),
            );
            for violation in &defects {
                lines.push(format!("  {violation}"));
            }
            lines.push(
                "  every member must deliver its work as committed files; amend the ticket \
                 if it demands operator-held artifacts, then resubmit"
                    .to_owned(),
            );
        }
        _ => return render_terminal_failure_lines(envelope, request_id),
    }
    lines.push(format!("  full record: mambo evidence {request_id}"));
    lines
}

fn render_terminal_failure_lines(envelope: &Value, request_id: &str) -> Vec<String> {
    let mut lines = Vec::new();
    let mut shown = Vec::new();
    for stage in envelope["stages"].as_array().into_iter().flatten() {
        if stage["verdict"].as_str() != Some("fail") {
            continue;
        }
        let name = stage["name"].as_str().unwrap_or("(unknown)");
        for defect in stage["defects"].as_array().into_iter().flatten() {
            if let Some(text) = defect.as_str() {
                shown.push(text.to_owned());
                lines.push(format!("  stage {name} failed: {text}"));
            }
        }
    }
    // The workflow mirrors a failed stage's detail into outcome measures;
    // only measures carrying new information earn their own line.
    for measure in envelope["outcome"]["measures"]
        .as_array()
        .into_iter()
        .flatten()
    {
        if let Some(text) = measure.as_str()
            && !shown.iter().any(|known| known == text)
        {
            lines.push(format!("  outcome measure: {text}"));
        }
    }
    lines.push(format!("  full record: mambo evidence {request_id}"));
    lines
}

/// Polls attribution progress and the evidence store until the terminal
/// evidence record for the request appears, then reports the outcome.
/// Exit code 0 is a converged plan; escalated/failed outcomes are nonzero.
pub(crate) async fn watch(database_url: &str, request_id: &str) -> Result<ExitCode, String> {
    let pool = sqlx::PgPool::connect(database_url)
        .await
        .map_err(|error| format!("database connect failed: {error}"))?;
    let result = watch_terminal(&pool, request_id).await;
    pool.close().await;
    let (envelope, _seq) = result?;
    Ok(finish_watch(&envelope, request_id))
}

/// Watches a planning request and, when it converges pending, applies the
/// risk-tiers.v0 plan-approval decision: tiers T0-T2 are auto-approved by
/// the policy principal and chained through execution; T3 parks awaiting
/// an accountable human `mambo approve plan` exactly as before.
pub(crate) async fn watch_plan(database_url: &str, request_id: &str) -> Result<ExitCode, String> {
    let pool = sqlx::PgPool::connect(database_url)
        .await
        .map_err(|error| format!("database connect failed: {error}"))?;
    let result = watch_plan_with_pool(&pool, request_id).await;
    pool.close().await;
    result
}

async fn watch_plan_with_pool(pool: &sqlx::PgPool, request_id: &str) -> Result<ExitCode, String> {
    let (envelope, _seq) = watch_terminal(pool, request_id).await?;
    let status = envelope["outcome"]["status"]
        .as_str()
        .unwrap_or("(unknown)");
    if status == "pending" {
        // The pending terminal is not a silent stop: the server-side
        // driver applies the policy (MAMBO-5-03); the watch observes the
        // transitions it makes, or names the human verb a T3 plan awaits.
        return crate::autonomy::observe_pending_plan(pool, request_id).await;
    }
    Ok(finish_watch(&envelope, request_id))
}

/// Reports a terminal envelope exactly as the generic watch always has:
/// pending and accepted outcomes converge (exit 0); anything else prints
/// the failure lines and exits nonzero.
pub(crate) fn finish_watch(envelope: &Value, request_id: &str) -> ExitCode {
    let status = envelope["outcome"]["status"]
        .as_str()
        .unwrap_or("(unknown)");
    // A converged plan terminates pending its approval gate; any
    // escalated, rejected, or abandoned outcome is a failure exit.
    let converged = matches!(status, "pending" | "accepted");
    if !converged {
        // Gap #58: the terminal line names the machine-readable
        // status; the operator also needs the reason, stated inline.
        for line in render_terminal_reason_lines(envelope, request_id) {
            println!("{line}");
        }
    }
    if converged {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Polls attribution progress and the evidence store until the terminal
/// evidence record for the request appears, printing progress and the
/// terminal outcome line, then returns the parsed terminal envelope.
pub(crate) async fn watch_terminal(
    pool: &sqlx::PgPool,
    request_id: &str,
) -> Result<(Value, i64), String> {
    let evidence_store = EvidenceStore::new(pool.clone());
    let started = std::time::Instant::now();
    loop {
        let records = evidence_store
            .get_by_request_id(request_id)
            .await
            .map_err(|error| format!("evidence read failed: {error}"))?;
        if let Some(record) = records.last() {
            let envelope: Value = serde_json::from_slice(&record.envelope)
                .map_err(|error| format!("stored envelope is not valid JSON: {error}"))?;
            let status = envelope["outcome"]["status"]
                .as_str()
                .unwrap_or("(unknown)");
            let gate = envelope["outcome"]["escalation"]["gate"]
                .as_str()
                .unwrap_or("-");
            let status = presentation_status(status, gate);
            println!(
                "terminal outcome: status={status} gate={gate} evidence_seq={}",
                record.seq
            );
            return Ok((envelope, record.seq));
        }
        let row = sqlx::query(
            "SELECT count(*) AS calls, coalesce(sum(cost_usd), 0) AS spend_usd, \
             coalesce(max(recorded_at)::text, 'not yet') AS last_recorded \
             FROM model_gateway_attribution WHERE request_id = $1",
        )
        .bind(request_id)
        .fetch_one(pool)
        .await
        .map_err(|error| format!("attribution query failed: {error}"))?;
        let calls: i64 = row.get("calls");
        let spend: f64 = row.get("spend_usd");
        let last: String = row.get("last_recorded");
        println!(
            "{} request {request_id}: {calls} completed model calls; ${spend:.2} spent; \
             last recorded at {last}",
            Utc::now().format("%Y-%m-%dT%H:%M:%SZ")
        );
        if started.elapsed() > WATCH_LIMIT {
            return Err(format!(
                "no terminal evidence record after {} seconds; the run may still be \
                 in flight — re-check with `mambo evidence {request_id}`",
                WATCH_LIMIT.as_secs()
            ));
        }
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{
        checkout_preflight_warnings, decode_lint_refusal, presentation_status,
        render_terminal_failure_lines, render_terminal_reason_lines, ticket_identifier, uuid_v7,
    };
    use serde_json::json;
    use std::path::Path;

    /// The preflight warns once per missing clone (absent directory, or a
    /// directory without .git), naming the path and the seeding command,
    /// and stays silent once both clones are seeded.
    #[test]
    fn checkout_preflight_warns_per_missing_clone_and_is_silent_when_seeded() {
        let root = std::env::temp_dir().join(format!(
            "mambo-plan-preflight-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let slug = "mario-guerra/mambo";

        // Both clones missing: two warnings, planning first.
        let warnings = checkout_preflight_warnings(&root, "mambo", slug);
        assert_eq!(warnings.len(), 2);
        assert!(warnings[0].contains("planning checkout clone"));
        assert!(warnings[0].contains(&root.join("mambo").display().to_string()));
        assert!(warnings[1].contains("execution source clone"));
        assert!(
            warnings[1].contains(&root.join("mario-guerra/mambo").display().to_string()),
            "source path follows the slug's path components: {}",
            warnings[1]
        );
        assert!(
            warnings[1].contains("git clone https://github.com/mario-guerra/mambo.git"),
            "warning names the seeding command: {}",
            warnings[1]
        );

        // A directory without .git is still a miss.
        std::fs::create_dir_all(root.join("mambo")).expect("planning dir");
        let warnings = checkout_preflight_warnings(&root, "mambo", slug);
        assert_eq!(warnings.len(), 2);

        // Seeded clones silence the preflight.
        std::fs::create_dir_all(root.join("mambo/.git")).expect("planning clone");
        std::fs::create_dir_all(root.join("mario-guerra/mambo/.git")).expect("source clone");
        assert!(checkout_preflight_warnings(&root, "mambo", slug).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn presentation_status_maps_the_two_plan_time_gates() {
        assert_eq!(
            presentation_status("escalated", "product-clarification"),
            "needs_clarification"
        );
        assert_eq!(
            presentation_status("escalated", "commit-only-lint"),
            "unbuildable_members"
        );
        assert_eq!(presentation_status("escalated", "critique"), "escalated");
        assert_eq!(presentation_status("pending", "-"), "pending");
        assert_eq!(presentation_status("abandoned", "-"), "abandoned");
    }

    #[test]
    fn clarification_bounce_prints_numbered_questions() {
        let envelope = json!({
            "stages": [],
            "outcome": {
                "status": "escalated",
                "escalation": {
                    "gate": "product-clarification",
                    "iterations": 1,
                    "defects": [
                        "Which user-visible surface should expose the export?",
                        "Is CSV the only required format?"
                    ]
                }
            }
        });
        let lines = render_terminal_reason_lines(&envelope, "req-1");
        assert_eq!(
            lines,
            [
                "  the product front door needs answers before planning can proceed:",
                "  question 1: Which user-visible surface should expose the export?",
                "  question 2: Is CSV the only required format?",
                "  amend the ticket to answer these questions, then resubmit it",
                "  full record: mambo evidence req-1",
            ]
        );
    }

    #[test]
    fn commit_only_rejection_names_offending_members() {
        let envelope = json!({
            "stages": [],
            "outcome": {
                "status": "escalated",
                "escalation": {
                    "gate": "commit-only-lint",
                    "iterations": 1,
                    "defects": [
                        "member LIB-1-01-02: operator-held artifact required: \
                         matched \"operator-held\""
                    ]
                }
            }
        });
        let lines = render_terminal_reason_lines(&envelope, "req-2");
        assert_eq!(lines.len(), 4);
        assert_eq!(
            lines[0],
            "  plan rejected: these members cannot be completed by workspace commits alone:"
        );
        assert!(lines[1].starts_with("  member LIB-1-01-02:"));
        assert!(lines[2].contains("amend the ticket"));
        assert_eq!(lines[3], "  full record: mambo evidence req-2");
    }

    /// Gap #74: a critique exhaustion carrying needs-clarification defects
    /// renders every batched question and points at the answer-in-place
    /// resume; a plain critique exhaustion keeps the generic rendering
    /// (covered by `other_gates_fall_back_to_generic_failure_rendering`).
    #[test]
    fn critique_clarification_exhaustion_prints_batched_questions_and_the_answer_path() {
        let envelope = json!({
            "stages": [],
            "outcome": {
                "status": "escalated",
                "escalation": {
                    "gate": "critique",
                    "iterations": 4,
                    "defects": [
                        "DEFECT: needs-clarification: AC2 contradicts the targets list",
                        "residual-clarification: FINDING: naming is unsettled. \
                         needs-clarification: which prefix wins?"
                    ]
                }
            }
        });
        let lines = render_terminal_reason_lines(&envelope, "req-4");
        assert_eq!(lines.len(), 6);
        assert!(lines[0].contains("answers them all"));
        assert!(lines[1].starts_with("  question 1: DEFECT: needs-clarification:"));
        assert!(lines[2].starts_with("  question 2: residual-clarification:"));
        assert!(lines[3].contains("resume this same run in place"));
        assert!(lines[4].contains("mambo escalation resolve req-4"));
        assert!(lines[4].contains("--answer-clarifications"));
        assert_eq!(lines[5], "  full record: mambo evidence req-4");
    }

    #[test]
    fn other_gates_fall_back_to_generic_failure_rendering() {
        let envelope = json!({
            "stages": [],
            "outcome": {
                "status": "escalated",
                "escalation": {"gate": "critique", "iterations": 3, "defects": ["d"]},
                "measures": ["detail"]
            }
        });
        let lines = render_terminal_reason_lines(&envelope, "req-3");
        assert_eq!(
            lines,
            render_terminal_failure_lines(&envelope, "req-3"),
            "non-plan-time gates keep the gap #58 rendering"
        );
    }

    /// A complete, well-typed SALSA-3-11 lint refusal decodes into every
    /// field of every violation, in order.
    #[test]
    fn lint_refusal_decodes_every_field_in_order() {
        let body = r#"{"kind":"ticket_lint","violations":[
            {"path":"docs/t.md","line":3,"column":1,"rule":"TKT008",
             "message":"m1","remedy":"r1"},
            {"path":"docs/t.md","line":9,"column":2,"rule":"TKT009",
             "message":"m2","remedy":"r2"}]}"#;
        let violations = decode_lint_refusal(body).expect("decodes");
        assert_eq!(violations.len(), 2);
        assert_eq!(violations[0].path, "docs/t.md");
        assert_eq!(violations[0].line, 3);
        assert_eq!(violations[0].column, 1);
        assert_eq!(violations[0].rule, "TKT008");
        assert_eq!(violations[0].message, "m1");
        assert_eq!(violations[0].remedy, "r1");
        assert_eq!(violations[1].rule, "TKT009");
    }

    /// Anything other than the explicit, fully well-typed lint refusal —
    /// non-JSON, pre-existing error shapes, a wrong `kind`, an empty or
    /// missing violation list, or a violation missing/mistyping a field —
    /// returns `None` so the opaque raw-body rendering is preserved.
    #[test]
    fn non_lint_refusals_are_left_opaque() {
        for body in [
            "not json",
            r#"{"error":"ticket is not valid UTF-8"}"#,
            r#"{"errors":[{"pointer":"/id","message":"bad"}]}"#,
            r#"{"kind":"something_else","violations":[]}"#,
            r#"{"kind":"ticket_lint"}"#,
            r#"{"kind":"ticket_lint","violations":[]}"#,
            r#"{"kind":"ticket_lint","violations":[{"path":"t.md","line":1,
                "column":1,"rule":"TKT001","message":"m"}]}"#,
            r#"{"kind":"ticket_lint","violations":[{"path":"t.md","line":"one",
                "column":1,"rule":"TKT001","message":"m","remedy":"r"}]}"#,
        ] {
            assert!(
                decode_lint_refusal(body).is_none(),
                "must stay opaque: {body}"
            );
        }
    }

    #[test]
    fn uuid_v7_has_version_and_variant_bits() {
        let id = uuid_v7().expect("uuid generated");
        assert_eq!(id.len(), 36);
        let fields: Vec<&str> = id.split('-').collect();
        assert_eq!(
            fields.iter().map(|f| f.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        assert!(fields[2].starts_with('7'), "version nibble: {id}");
        assert!(
            matches!(fields[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'),
            "variant bits: {id}"
        );
    }

    #[test]
    fn ticket_identifier_matches_harness_derivation() {
        assert_eq!(
            ticket_identifier(Path::new(
                "docs/tickets/phase-2/SALSA-2-12-operator-dispatch.md"
            )),
            "SALSA-2-12"
        );
        assert_eq!(
            ticket_identifier(Path::new("notes/some-ticket.md")),
            "some-ticket"
        );
    }

    /// Every defect of every failed stage gets its own named line, a measure
    /// that repeats a shown defect is suppressed, a measure carrying new
    /// information prints, and the evidence hint always closes the block.
    #[test]
    fn terminal_failure_lines_name_failed_stages_defects_and_the_evidence_hint() {
        let envelope = json!({
            "stages": [
                {"name": "intake-classify", "verdict": "pass"},
                {"name": "context-snapshot", "verdict": "fail",
                 "defects": ["could not read /srv/checkouts/mambo/docs/t.md: os error 2"]},
                {"name": "critique", "verdict": "hold", "defects": ["ignored: not a fail"]},
                {"name": "tickets", "verdict": "fail", "defects": ["grammar violation", "second"]}
            ],
            "outcome": {
                "status": "abandoned",
                "measures": ["grammar violation", "spend $1.25 of $20.00"]
            }
        });
        let lines = render_terminal_failure_lines(&envelope, "req-123");
        assert_eq!(
            lines,
            [
                "  stage context-snapshot failed: could not read \
                 /srv/checkouts/mambo/docs/t.md: os error 2",
                "  stage tickets failed: grammar violation",
                "  stage tickets failed: second",
                "  outcome measure: spend $1.25 of $20.00",
                "  full record: mambo evidence req-123",
            ]
        );
    }

    /// An envelope with no failed stages and no measures still points the
    /// operator at the full record, and malformed shapes never panic.
    #[test]
    fn terminal_failure_lines_always_end_with_the_evidence_hint() {
        let bare = json!({"outcome": {"status": "escalated"}});
        assert_eq!(
            render_terminal_failure_lines(&bare, "req-9"),
            ["  full record: mambo evidence req-9"]
        );
        let malformed = json!({"stages": "not-an-array", "outcome": 7});
        assert_eq!(
            render_terminal_failure_lines(&malformed, "req-9"),
            ["  full record: mambo evidence req-9"]
        );
    }

    #[test]
    fn planning_budget_default_resolves_relative_absolute_and_blank_overrides_against_repo_root() {
        let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("workspace repo root");
        let default_usd = super::planning_budget_default_with_override(repo_root, None).unwrap();
        assert_eq!(
            super::planning_budget_default_with_override(repo_root, Some("   ")).unwrap(),
            default_usd
        );

        let openrouter_rel = super::planning_budget_default_with_override(
            repo_root,
            Some("  config/routing.openrouter.toml  "),
        )
        .unwrap();
        assert!((openrouter_rel - 2.0).abs() < f64::EPSILON);

        let abs = repo_root.join("config/routing.openrouter.toml");
        let openrouter_abs =
            super::planning_budget_default_with_override(repo_root, Some(abs.to_str().unwrap()))
                .unwrap();
        assert!((openrouter_abs - 2.0).abs() < f64::EPSILON);
    }
}
