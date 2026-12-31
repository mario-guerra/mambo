//! MAMBO-5-09 — the operator write verbs, full CLI parity.
//!
//! One brain, one implementation: every verb here calls the same
//! extracted `mambo-cli` library function the `mambo` CLI runs, so both
//! operator surfaces produce identical evidence and dispositions for the
//! same inputs. The crate still contains no raw mutation SQL (the source
//! guard keeps enforcing that); durable effects happen inside the shared
//! library over the writer credential.
//!
//! Every call runs the Part C governance pipeline first — typed
//! principal, fail-closed verb policy, tier check, single-use confirm
//! token — and EVERY attempt, refused or accepted, is recorded in the
//! operator action audit with principal, verb, arguments digest, and
//! reason.

use std::path::{Path, PathBuf};

use mambo_cli::operator_actions::{self, ActionAttempt, ActionOutcome};
use mambo_cli::plan::{PreparedSubmission, SubmissionEnv};
use mambo_cli::{EscalationDecision, PublishRunError, PublishRunOutcome, PublishTargetArg};
use serde_json::{Value, json};
use sqlx::PgPool;

use mambo_cli::merge::{
    MergeRunOutcome, MergeRunRefusal, merge_evaluate_blocking, merge_run_blocking,
    merge_run_outcome_json,
};

use crate::governance::{
    AgentPublishTarget, ConfirmToken, MERGE_RUN_VERB, OperatorPrincipal, PUBLISH_RUN_REAL_VERB,
    Tier, VerbPolicy, parse_principal, validate_rationale,
};
use crate::{JsonObject, Operator, ToolFailure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SubmissionKind {
    Ticket,
    Program,
}

impl SubmissionKind {
    fn resolve(requested: Option<&str>, relative_path: &str) -> Result<Self, String> {
        match requested.unwrap_or("auto") {
            "auto" if relative_path.starts_with("docs/epics/") => Ok(Self::Program),
            "auto" => Ok(Self::Ticket),
            "ticket" => Ok(Self::Ticket),
            "program" => Ok(Self::Program),
            other => Err(format!(
                "work_type must be one of auto, ticket, or program; got {other:?}"
            )),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Ticket => "plan",
            Self::Program => "program",
        }
    }
}

/// The write-surface configuration the server captures once at startup
/// (environment in production, injected in tests — tool calls never read
/// the process environment for these).
pub struct WriteConfig {
    /// The raw `MAMBO_OPERATOR_PRINCIPAL` value.
    pub principal: String,
    /// `config/operator-verbs.v1.toml`, re-read fail-closed per attempt.
    pub verb_policy_path: PathBuf,
    /// The identity policy of record for resolve/kill authority.
    pub identity_policy_path: PathBuf,
    /// The git checkout the server submits tickets from.
    pub checkout_root: Option<PathBuf>,
    /// The writer database URL (a secret; used by blocking verbs that
    /// build their own connections, exactly as the CLI does).
    pub writer_url: String,
    /// The intake base URL for `submit_work`.
    pub intake_url: String,
    /// The intake bearer token (a secret); absent refuses `submit_work`.
    pub intake_token: Option<String>,
    /// The `owner/name` slug submissions target.
    pub repository_slug: String,
    /// The raw local publication target path, when configured.
    pub local_publish_repository: Option<String>,
    /// The `contracts/stages` directory the budget-raise precondition
    /// (gap #93) verifies against; absent, the budget re-arm refuses
    /// with the CLI's own fail-closed message.
    pub stage_contract_root: Option<PathBuf>,
}

/// The armed write surface: typed principal, writer pool, and the
/// single-use confirm token.
pub struct WriteSurface {
    pub(crate) principal: OperatorPrincipal,
    pub(crate) config: WriteConfig,
    pub(crate) writer: PgPool,
    pub(crate) confirm: ConfirmToken,
}

impl WriteSurface {
    /// Arms the write surface: types the principal and mints the confirm
    /// token (printed to the server's own stderr).
    pub fn new(config: WriteConfig, writer: PgPool) -> Result<Self, String> {
        let principal = parse_principal(&config.principal)?;
        let confirm = ConfirmToken::mint()?;
        Ok(Self {
            principal,
            config,
            writer,
            confirm,
        })
    }

    /// The current confirm token — a Rust API for the host process that
    /// owns the server in-process (the integration harness); no MCP tool
    /// reaches it.
    #[must_use]
    pub fn confirm_token_for_host(&self) -> String {
        self.confirm.peek()
    }
}

/// One governed write attempt after authorization: what to record.
struct Governed<'a> {
    surface: &'a WriteSurface,
    verb: &'static str,
    digest: String,
    request_id: Option<String>,
    policy: VerbPolicy,
}

impl Governed<'_> {
    /// Records the attempt outcome in the operator action audit. A
    /// recording failure is surfaced to the caller as `audit_error`
    /// (refusals still refuse; completed actions still report).
    async fn record(&self, outcome: ActionOutcome, reason: &str) -> Option<String> {
        let attempt = ActionAttempt {
            principal: &self.surface.principal.id,
            verb: self.verb,
            arguments_digest: &self.digest,
            outcome,
            reason,
            request_id: self.request_id.as_deref(),
        };
        operator_actions::record_attempt(&self.surface.writer, &attempt)
            .await
            .err()
    }

    /// Records a refusal and renders it as the tool failure.
    async fn refuse(&self, detail: String) -> ToolFailure {
        let audit_error = self.record(ActionOutcome::Refused, &detail).await;
        let detail = match audit_error {
            None => detail,
            Some(error) => format!("{detail} (audit recording also failed: {error})"),
        };
        ToolFailure::Refused { detail }
    }

    /// Records an acceptance and decorates the response with the acting
    /// principal and audit state.
    async fn accept(&self, mut response: Value, reason: &str) -> Value {
        let audit_error = self.record(ActionOutcome::Accepted, reason).await;
        if let Some(object) = response.as_object_mut() {
            object.insert("verb".to_owned(), json!(self.verb));
            object.insert("principal".to_owned(), json!(self.surface.principal.id));
            object.insert("audit_recorded".to_owned(), json!(audit_error.is_none()));
            if let Some(error) = audit_error {
                object.insert("audit_error".to_owned(), json!(error));
            }
        }
        response
    }

    /// Records the attempt outcome and returns the decorated response
    /// ONLY when the audit row was written (MAMBO-4757-01): `merge_run`
    /// must never report success when its audit record is missing, so a
    /// recording failure is surfaced as a refusal carrying the outcome
    /// it could not record.
    async fn finish_audited(
        &self,
        outcome: ActionOutcome,
        mut response: Value,
        reason: &str,
    ) -> Result<Value, ToolFailure> {
        if let Some(error) = self.record(outcome, reason).await {
            return Err(ToolFailure::Refused {
                detail: format!(
                    "{reason}; the operator action audit record could not be written: {error}"
                ),
            });
        }
        if let Some(object) = response.as_object_mut() {
            object.insert("verb".to_owned(), json!(self.verb));
            object.insert("principal".to_owned(), json!(self.surface.principal.id));
            object.insert("audit_recorded".to_owned(), json!(true));
        }
        Ok(response)
    }
}

/// The audit digest of a call's arguments with any `confirm_token`
/// removed first: no secret, even hashed, enters the audit trail.
fn digest_without_token(args: &JsonObject) -> String {
    let mut scrubbed = args.clone();
    scrubbed.remove("confirm_token");
    operator_actions::arguments_digest(&Value::Object(scrubbed))
}

fn required_str<'a>(args: &'a JsonObject, name: &str) -> Result<&'a str, ToolFailure> {
    match args.get(name) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value),
        _ => Err(ToolFailure::InvalidParams {
            detail: format!("`{name}` (non-empty string) is required"),
        }),
    }
}

fn optional_str<'a>(args: &'a JsonObject, name: &str) -> Result<Option<&'a str>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value)),
        Some(_) => Err(ToolFailure::InvalidParams {
            detail: format!("`{name}` must be a string"),
        }),
    }
}

fn optional_bool(args: &JsonObject, name: &str) -> Result<Option<bool>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(ToolFailure::InvalidParams {
            detail: format!("`{name}` must be a boolean"),
        }),
    }
}

fn optional_f64(args: &JsonObject, name: &str) -> Result<Option<f64>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_f64()
            .filter(|value| value.is_finite() && *value > 0.0)
            .map(Some)
            .ok_or_else(|| ToolFailure::InvalidParams {
                detail: format!("`{name}` must be a finite positive number"),
            }),
    }
}

fn optional_u32(args: &JsonObject, name: &str) -> Result<Option<u32>, ToolFailure> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .and_then(|raw| u32::try_from(raw).ok())
            .map(Some)
            .ok_or_else(|| ToolFailure::InvalidParams {
                detail: format!("`{name}` must be a non-negative integer"),
            }),
    }
}

/// The diagnostic carried by one shared merge refusal.
fn refusal_detail(refusal: &MergeRunRefusal) -> String {
    match refusal {
        MergeRunRefusal::Engine { message, .. } => message.clone(),
        MergeRunRefusal::Parked { report, reason } => {
            format!("{} ({reason})", report.verdict.request_id)
        }
    }
}

impl Operator {
    /// The Part C governance pipeline, shared by every write verb:
    /// write surface present → fail-closed policy load → verb rule →
    /// tier/confirm authorization. Returns the governed attempt handle;
    /// every refusal on this path is already audit-recorded when a
    /// writer pool exists to record into.
    async fn govern(
        &self,
        verb: &'static str,
        policy_verb: &str,
        args: &JsonObject,
    ) -> Result<Governed<'_>, ToolFailure> {
        let Some(surface) = self.writes.as_ref() else {
            return Err(ToolFailure::Unavailable {
                detail: "this server has no write surface configured \
                         (MAMBO_OPERATOR_PRINCIPAL and the writer database URL \
                         are required at startup)"
                    .to_owned(),
            });
        };
        let digest = digest_without_token(args);
        let request_id = args
            .get("request_id")
            .or_else(|| args.get("planning_request_id"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let governed = |policy: VerbPolicy| Governed {
            surface,
            verb,
            digest: digest.clone(),
            request_id: request_id.clone(),
            policy,
        };
        // Fail-closed policy load on EVERY attempt: absent or malformed
        // policy refuses all write verbs; reads are untouched (§2.9).
        let policy = match VerbPolicy::load(&surface.config.verb_policy_path) {
            Ok(policy) => policy,
            Err(reason) => {
                let shell =
                    governed(VerbPolicy::from_toml_str(EMPTY_POLICY).expect("empty policy"));
                return Err(shell
                    .refuse(format!("every write verb is refused: {reason}"))
                    .await);
            }
        };
        let rule = match policy.rule(policy_verb) {
            Ok(rule) => rule,
            Err(reason) => {
                let shell = governed(policy.clone());
                return Err(shell.refuse(reason).await);
            }
        };
        let governed = governed(policy);
        let tier = surface.principal.tier;
        if !tier.meets(rule.min_tier) {
            // Two-key elevation: a confirm-marked verb accepts the
            // single-use token in place of the missing tier (§2.9: real
            // publish and kill need a human principal or the token).
            if rule.confirm {
                match optional_str(args, "confirm_token")? {
                    None => {
                        return Err(governed
                            .refuse(format!(
                                "{verb} requires tier {} (principal {} is tier {}); supply \
                                 the single-use confirm token from the server's stderr to \
                                 proceed",
                                rule.min_tier.as_str(),
                                surface.principal.id,
                                tier.as_str(),
                            ))
                            .await);
                    }
                    Some(supplied) => {
                        if !surface.confirm.consume(supplied) {
                            return Err(governed
                                .refuse(
                                    "the supplied confirm token is not the live single-use \
                                     token (wrong value, or already consumed)"
                                        .to_owned(),
                                )
                                .await);
                        }
                    }
                }
            } else {
                return Err(governed
                    .refuse(format!(
                        "{verb} requires tier {}; principal {} is tier {}",
                        rule.min_tier.as_str(),
                        surface.principal.id,
                        tier.as_str(),
                    ))
                    .await);
            }
        }
        Ok(governed)
    }

    /// `submit_work(ticket_path, work_type)` — `mambo submit` or `mambo
    /// program` over the server's checkout. The work file must exist inside
    /// the checkout root and be committed at HEAD byte-for-byte.
    pub(crate) async fn submit_work(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let budget_requested = args.get("budget_usd").is_some_and(|value| !value.is_null());
        let governed_verb = if budget_requested {
            "submit_work_budget"
        } else {
            "submit_work"
        };
        let governed = self.govern("submit_work", governed_verb, args).await?;
        let budget_usd = optional_f64(args, "budget_usd")?;
        let ticket_path = required_str(args, "ticket_path")?;
        let requested_kind = optional_str(args, "work_type")?;
        let budget_basis_request_id = optional_str(args, "budget_basis_request_id")?;
        let budget_rationale = optional_str(args, "budget_rationale_markdown")?;
        if budget_usd.is_some() {
            let Some(basis) = budget_basis_request_id else {
                return Err(governed
                    .refuse("budget_basis_request_id is required with budget_usd".to_owned())
                    .await);
            };
            crate::tools::validate_uuid(basis)?;
            let Some(rationale) = budget_rationale else {
                return Err(governed
                    .refuse("budget_rationale_markdown is required with budget_usd".to_owned())
                    .await);
            };
            if let Err(reason) = validate_rationale(rationale) {
                return Err(governed.refuse(reason).await);
            }
        } else if budget_basis_request_id.is_some() || budget_rationale.is_some() {
            return Err(governed
                .refuse("budget evidence fields require budget_usd".to_owned())
                .await);
        }
        let surface = governed.surface;
        let Some(checkout_root) = surface.config.checkout_root.clone() else {
            return Err(governed
                .refuse("this server resolved no git checkout root at startup".to_owned())
                .await);
        };
        let Some(token) = surface.config.intake_token.clone() else {
            return Err(governed
                .refuse("MAMBO_OPERATOR_TOKEN is not configured on this server".to_owned())
                .await);
        };
        let supplied = Path::new(ticket_path);
        let absolute = if supplied.is_absolute() {
            supplied.to_path_buf()
        } else {
            checkout_root.join(supplied)
        };
        if !absolute.is_file() {
            return Err(governed
                .refuse(format!("ticket file not found: {}", absolute.display()))
                .await);
        }
        // The ticket must live in THIS server's checkout: out-of-tree
        // paths refuse even when they are valid git repositories.
        let (repo_root, relative) = match mambo_cli::plan::locate_in_repository(&absolute) {
            Ok(located) => located,
            Err(reason) => return Err(governed.refuse(reason).await),
        };
        let canonical_checkout = checkout_root
            .canonicalize()
            .unwrap_or_else(|_| checkout_root.clone());
        if repo_root != canonical_checkout {
            return Err(governed
                .refuse(format!(
                    "ticket {} lies outside this server's checkout {}",
                    absolute.display(),
                    canonical_checkout.display()
                ))
                .await);
        }
        if let Err(reason) = mambo_cli::plan::ensure_committed(&repo_root, &relative) {
            return Err(governed.refuse(reason).await);
        }
        let submission_kind = match SubmissionKind::resolve(requested_kind, &relative) {
            Ok(kind) => kind,
            Err(reason) => return Err(governed.refuse(reason).await),
        };
        if budget_usd.is_some() && submission_kind != SubmissionKind::Program {
            return Err(governed
                .refuse("budget_usd override is supported only for program submissions".to_owned())
                .await);
        }
        let env = SubmissionEnv {
            principal: surface.principal.id.clone(),
            token: token.clone(),
            intake_url: surface.config.intake_url.clone(),
            repository_slug: surface.config.repository_slug.clone(),
        };
        let prepared = match submission_kind {
            SubmissionKind::Ticket => mambo_cli::plan::prepare_submission(
                &repo_root,
                &relative,
                &absolute,
                &[],
                None,
                &env,
            ),
            SubmissionKind::Program => mambo_cli::program::prepare_program_submission(
                &repo_root,
                &relative,
                &absolute,
                &[],
                budget_usd,
                &env,
            ),
        };
        let PreparedSubmission {
            request_id,
            envelope,
        } = match prepared {
            Ok(prepared) => prepared,
            Err(reason) => return Err(governed.refuse(reason).await),
        };
        match mambo_cli::plan::submit(&env.intake_url, &env.token, &envelope).await {
            Ok(admission) => {
                let reason = format!(
                    "submitted {relative} as {} request {request_id}",
                    submission_kind.label()
                );
                let mut response = json!({
                    "request_id": request_id,
                    "work_path": relative,
                    "workflow_type": submission_kind.label(),
                    "admission": admission,
                });
                if let Some(budget_usd) = budget_usd {
                    response["authorized_budget"] = json!({
                        "cost_usd": budget_usd,
                        "basis_request_id": budget_basis_request_id,
                        "rationale_markdown": budget_rationale,
                    });
                }
                match submission_kind {
                    SubmissionKind::Program => {
                        response["program_request_id"] = json!(request_id);
                        response["epic_path"] = json!(relative);
                    }
                    SubmissionKind::Ticket => {
                        response["planning_request_id"] = json!(request_id);
                        response["ticket_path"] = json!(relative);
                        // MAMBO-6-07: advisory ticket-shape classification is
                        // ticket-only and runs strictly after admission.
                        match mambo_cli::shape::assess_ticket(&repo_root, &absolute) {
                            Ok(advisory) => {
                                let recorded = mambo_cli::shape::record_measures(
                                    &surface.writer,
                                    &request_id,
                                    &surface.principal.id,
                                    &advisory,
                                )
                                .await;
                                if let Err(error) = &recorded {
                                    eprintln!(
                                        "warning: ticket-shape measures not recorded: {error}"
                                    );
                                }
                                response["ticket_shape"] = json!({
                                    "recommendation": advisory.recommendation(),
                                    "advisory": advisory.lines(),
                                    "measures": advisory.measures(),
                                    "measures_recorded": recorded.is_ok(),
                                });
                            }
                            Err(error) => {
                                eprintln!("warning: ticket-shape advisory unavailable: {error}");
                            }
                        }
                    }
                }
                Ok(governed.accept(response, &reason).await)
            }
            Err(mambo_cli::plan::SubmitError::TicketLint(violations)) => {
                if submission_kind == SubmissionKind::Program {
                    return Err(governed
                        .refuse(
                            "intake returned an impossible ticket-lint refusal for a program request"
                                .to_owned(),
                        )
                        .await);
                }
                let rendered: Vec<String> = violations
                    .iter()
                    .map(mambo_cli::plan::LintViolation::render)
                    .collect();
                Err(governed
                    .refuse(format!(
                        "intake refused the ticket on lint violations:\n{}",
                        rendered.join("\n")
                    ))
                    .await)
            }
            Err(mambo_cli::plan::SubmitError::Other(reason)) => Err(governed.refuse(reason).await),
        }
    }

    /// `ratify_prd(request_id, decision, rationale_markdown)` — the governed
    /// Gate P accept/reject surface over the CLI's identical ratification driver.
    pub(crate) async fn ratify_prd(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let governed = self.govern("ratify_prd", "ratify_prd", args).await?;
        let request_id = required_str(args, "request_id")?;
        crate::tools::validate_uuid(request_id)?;
        let decision = required_str(args, "decision")?;
        if !matches!(decision, "accept" | "reject") {
            return Err(ToolFailure::InvalidParams {
                detail: "decision must be accept or reject".to_owned(),
            });
        }
        let rationale = required_str(args, "rationale_markdown")?.to_owned();
        if let Err(reason) = validate_rationale(&rationale) {
            return Err(governed.refuse(reason).await);
        }
        let asserted_digest = optional_str(args, "asserted_digest")?;
        let surface = governed.surface;
        let identity_policy =
            match identity::IdentityPolicy::load(&surface.config.identity_policy_path) {
                Ok(policy) => policy,
                Err(error) => {
                    return Err(governed
                        .refuse(format!("identity policy is not loadable: {error}"))
                        .await);
                }
            };
        let outcome = if decision == "accept" {
            mambo_cli::accept_prd_ratification(
                &surface.writer,
                &identity_policy,
                request_id,
                &surface.principal.id,
                asserted_digest,
            )
            .await
        } else {
            mambo_cli::reject_prd_ratification(
                &surface.writer,
                &identity_policy,
                request_id,
                &surface.principal.id,
                &rationale,
            )
            .await
        };
        match outcome {
            Ok(narration) => {
                let reason = format!("{decision}ed PRD for {request_id}: {rationale}");
                Ok(governed
                    .accept(
                        json!({
                            "request_id": request_id,
                            "decision": decision,
                            "rationale_markdown": rationale,
                            "narration": narration,
                        }),
                        &reason,
                    )
                    .await)
            }
            Err(reason) => Err(governed.refuse(reason).await),
        }
    }

    /// `ratify_dag(request_id, decision, rationale_markdown)` — the governed
    /// Gate D accept/reject surface over the CLI's identical DAG ratification
    /// driver (`mambo approve dag`).
    pub(crate) async fn ratify_dag(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let governed = self.govern("ratify_dag", "ratify_dag", args).await?;
        let request_id = required_str(args, "request_id")?;
        crate::tools::validate_uuid(request_id)?;
        let decision = required_str(args, "decision")?;
        if !matches!(decision, "accept" | "reject") {
            return Err(ToolFailure::InvalidParams {
                detail: "decision must be accept or reject".to_owned(),
            });
        }
        let rationale = required_str(args, "rationale_markdown")?.to_owned();
        if let Err(reason) = validate_rationale(&rationale) {
            return Err(governed.refuse(reason).await);
        }
        let asserted_digest = optional_str(args, "asserted_digest")?;
        let surface = governed.surface;
        let identity_policy =
            match identity::IdentityPolicy::load(&surface.config.identity_policy_path) {
                Ok(policy) => policy,
                Err(error) => {
                    return Err(governed
                        .refuse(format!("identity policy is not loadable: {error}"))
                        .await);
                }
            };
        let outcome = if decision == "accept" {
            mambo_cli::accept_dag_ratification(
                &surface.writer,
                &identity_policy,
                request_id,
                &surface.principal.id,
                asserted_digest,
            )
            .await
        } else {
            mambo_cli::reject_dag_ratification(
                &surface.writer,
                &identity_policy,
                request_id,
                &surface.principal.id,
                &rationale,
            )
            .await
        };
        match outcome {
            Ok(narration) => {
                let reason = format!("{decision}ed DAG for {request_id}: {rationale}");
                Ok(governed
                    .accept(
                        json!({
                            "request_id": request_id,
                            "decision": decision,
                            "rationale_markdown": rationale,
                            "narration": narration,
                        }),
                        &reason,
                    )
                    .await)
            }
            Err(reason) => Err(governed.refuse(reason).await),
        }
    }

    /// Re-arms the SAME bounded decomposition rework after an invocation-free
    /// dispatch-timeout tooling failure. No second semantic rework is granted.
    pub(crate) async fn retry_program_rework(
        &self,
        args: &JsonObject,
    ) -> Result<Value, ToolFailure> {
        let governed = self
            .govern("retry_program_rework", "retry_program_rework", args)
            .await?;
        let request_id = required_str(args, "program_request_id")?;
        crate::tools::validate_uuid(request_id)?;
        let surface = governed.surface;
        match mambo_cli::retry_program_rework(&surface.writer, request_id).await {
            Ok(run_key) => {
                let reason = format!("re-armed bounded program rework {run_key}");
                Ok(governed
                    .accept(
                        json!({
                            "program_request_id": request_id,
                            "rework_run_key": run_key,
                            "status": "rearmed",
                        }),
                        &reason,
                    )
                    .await)
            }
            Err(reason) => Err(governed.refuse(reason).await),
        }
    }

    /// `dispatch_execution(planning_request_id)` — `mambo execute` for a
    /// converged plan, through the identical shared driver.
    pub(crate) async fn dispatch_execution(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let governed = self
            .govern("dispatch_execution", "dispatch_execution", args)
            .await?;
        let request_id = required_str(args, "planning_request_id")?;
        crate::tools::validate_uuid(request_id)?;
        let surface = governed.surface;
        let mut narration: Vec<String> = Vec::new();
        let dispatched =
            mambo_cli::execute::execute_inner(&surface.writer, request_id, &mut |line| {
                narration.push(line)
            })
            .await;
        match dispatched {
            Ok(execution_request_id) => {
                let reason = format!("dispatched execution {execution_request_id}");
                Ok(governed
                    .accept(
                        json!({
                            "planning_request_id": request_id,
                            "execution_request_id": execution_request_id.to_string(),
                            "narration": narration,
                        }),
                        &reason,
                    )
                    .await)
            }
            Err(failure) => Err(governed.refuse(failure.message().to_owned()).await),
        }
    }

    /// `retry_execution(planning_request_id)` — the gap #62 re-arm with
    /// server-enforced eligibility: the SAME decision function that
    /// computes `get_escalation.rearm_eligibility` gates the dispatch,
    /// so a refusal names the taxonomy-correct alternative path (gap #85
    /// resubmission for budget stops; SALSA-3-39 accept-resume for
    /// pre-test gates holding a completed patch).
    pub(crate) async fn retry_execution(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let governed = self
            .govern("retry_execution", "retry_execution", args)
            .await?;
        let request_id = required_str(args, "planning_request_id")?;
        crate::tools::validate_uuid(request_id)?;
        let surface = governed.surface;
        // Eligibility first (§2.4): find the dead execution the plan's
        // closure parks on, then run the decision tree over its own
        // durable diagnosis.
        let dead_execution_id =
            match mambo_cli::execute::rearm_candidate(&surface.writer, request_id).await {
                Ok(id) => id,
                Err(failure) => {
                    return Err(governed.refuse(failure.message().to_owned()).await);
                }
            };
        let dead_id_text = dead_execution_id.to_string();
        let diagnosis =
            match mambo_cli::execute::dead_execution_diagnosis(&surface.writer, dead_execution_id)
                .await
            {
                Ok(diagnosis) => diagnosis,
                Err(failure) => {
                    return Err(governed.refuse(failure.message().to_owned()).await);
                }
            };
        let Some((gate, defects)) = diagnosis else {
            return Err(governed
                .refuse(format!(
                    "execution {dead_id_text} has no recorded escalation to re-arm from"
                ))
                .await);
        };
        let completed_patch = self.completed_patch_exists(&dead_id_text).await?;
        let eligibility = crate::rearm::decide(&gate, &defects, completed_patch);
        if eligibility.action != "retry" {
            return Err(governed
                .refuse(format!(
                    "not eligible to re-arm ({}): {}",
                    eligibility.action, eligibility.reason
                ))
                .await);
        }
        let identity_policy =
            match identity::IdentityPolicy::load(&surface.config.identity_policy_path) {
                Ok(policy) => policy,
                Err(error) => {
                    return Err(governed
                        .refuse(format!("identity policy is not loadable: {error}"))
                        .await);
                }
            };
        let mut narration: Vec<String> = Vec::new();
        let outcome = mambo_cli::execute::execute_retry_inner(
            &surface.writer,
            &identity_policy,
            request_id,
            surface.config.stage_contract_root.as_deref(),
            &mut |line| narration.push(line),
        )
        .await;
        match outcome {
            Ok(mambo_cli::execute::RetryOutcome::Dispatched(execution_request_id)) => {
                let reason = format!("re-armed as execution {execution_request_id}");
                Ok(governed
                    .accept(
                        json!({
                            "planning_request_id": request_id,
                            "status": "dispatched",
                            "execution_request_id": execution_request_id.to_string(),
                            "rearm_eligibility": eligibility,
                            "narration": narration,
                        }),
                        &reason,
                    )
                    .await)
            }
            Ok(mambo_cli::execute::RetryOutcome::AwaitingHuman { tier }) => {
                let reason = format!("re-arm awaits a human grant (risk tier {tier:?})");
                Ok(governed
                    .accept(
                        json!({
                            "planning_request_id": request_id,
                            "status": "awaiting-human-grant",
                            "risk_tier": format!("{tier:?}"),
                            "rearm_eligibility": eligibility,
                            "narration": narration,
                        }),
                        &reason,
                    )
                    .await)
            }
            Err(failure) => Err(governed.refuse(failure.message().to_owned()).await),
        }
    }

    /// `resolve_escalation(request_id, decision, rationale_markdown,
    /// summary, grant_review_loops?)` — `mambo escalation resolve`. The
    /// rationale is mandatory and non-trivial; it becomes the
    /// CAS-persisted disposition artifact with this server's principal as
    /// approver, exactly like the file-based CLI path. MAMBO-8-03: the
    /// one-line `summary` is mandatory too and is recorded inside the v3
    /// evidence envelope — the document keeps the full accounting, the
    /// summary states the reason.
    pub(crate) async fn resolve_escalation(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let governed = self
            .govern("resolve_escalation", "resolve_escalation", args)
            .await?;
        let request_id = required_str(args, "request_id")?;
        crate::tools::validate_uuid(request_id)?;
        let decision = match required_str(args, "decision")? {
            "accept" => EscalationDecision::Accept,
            "reject" => EscalationDecision::Reject,
            other => {
                return Err(ToolFailure::InvalidParams {
                    detail: format!("`decision` {other:?} must be \"accept\" or \"reject\""),
                });
            }
        };
        let rationale = required_str(args, "rationale_markdown")?;
        if let Err(reason) = validate_rationale(rationale) {
            return Err(governed.refuse(reason).await);
        }
        // MAMBO-8-03: the one-line reason is required here exactly as it is
        // on `mambo escalation resolve`, validated by the same shared
        // contracts check so both surfaces refuse the same text for the
        // same stated reason. The trimmed line is what gets recorded.
        let summary = required_str(args, "summary")?.trim().to_owned();
        if let Err(reason) = mambo_cli::validate_disposition_summary(&summary) {
            return Err(governed.refuse(reason).await);
        }
        let grant_review_loops = optional_u32(args, "grant_review_loops")?;
        let surface = governed.surface;
        // Agent ceilings (§2.9): bounded grants and a daily acceptance
        // budget, counted from the audit the verbs themselves produce.
        if surface.principal.tier == Tier::Agent {
            let ceilings = governed.policy.agent_ceilings;
            if let Some(granted) = grant_review_loops
                && granted > ceilings.max_review_loop_grants
            {
                return Err(governed
                    .refuse(format!(
                        "agent principals may grant at most {} review loops per \
                         resolution; {granted} requested",
                        ceilings.max_review_loop_grants
                    ))
                    .await);
            }
            let accepted = match operator_actions::accepted_today(
                &surface.writer,
                &surface.principal.id,
                "resolve_escalation",
            )
            .await
            {
                Ok(count) => count,
                Err(reason) => return Err(governed.refuse(reason).await),
            };
            if accepted >= ceilings.max_accepted_escalations_per_utc_day {
                return Err(governed
                    .refuse(format!(
                        "agent principal {} already had {accepted} resolutions accepted \
                         this UTC day (ceiling {})",
                        surface.principal.id, ceilings.max_accepted_escalations_per_utc_day
                    ))
                    .await);
            }
        }
        let identity_policy =
            match identity::IdentityPolicy::load(&surface.config.identity_policy_path) {
                Ok(policy) => policy,
                Err(error) => {
                    return Err(governed
                        .refuse(format!("identity policy is not loadable: {error}"))
                        .await);
                }
            };
        let resolved = mambo_cli::resolve_escalation_inner(
            &surface.writer,
            &identity_policy,
            request_id,
            decision,
            &surface.principal.id,
            rationale.as_bytes(),
            &summary,
            grant_review_loops,
            // SALSA-3-45: the MCP surface does not expose the
            // review-budget grant; it is an operator-console decision
            // made against the terminal's own evidence.
            false,
            false,
        )
        .await;
        match resolved {
            Ok((artifact_digest, resolution_seq, resume)) => {
                // MAMBO-4754-01 §2.2: the disposition is durable; now
                // re-arm the program's dispatch row through the one
                // mambo-cli delegation to the shared orchestration helper.
                // Database failures are surfaced to the caller, never
                // retried in a loop.
                if let Err(error) =
                    rearm_program_dispatch_after_resolution(&surface.writer, request_id).await
                {
                    return Err(governed.refuse(error).await);
                }
                let resume_json = match resume {
                    None => Value::Null,
                    Some(mambo_cli::ResumeKind::Test) => json!({ "kind": "test" }),
                    Some(mambo_cli::ResumeKind::Fix {
                        granted_review_loops,
                    }) => json!({ "kind": "fix", "granted_review_loops": granted_review_loops }),
                    Some(mambo_cli::ResumeKind::Rearm {
                        granted_review_loops,
                    }) => json!({ "kind": "rearm", "granted_review_loops": granted_review_loops }),
                    Some(mambo_cli::ResumeKind::ReviewBudget) => {
                        json!({ "kind": "review-budget" })
                    }
                    Some(mambo_cli::ResumeKind::PlanRevise) => json!({ "kind": "plan-revise" }),
                    Some(mambo_cli::ResumeKind::DecompositionRework) => {
                        json!({ "kind": "decomposition-rework" })
                    }
                    Some(mambo_cli::ResumeKind::DecompositionReworkExhausted) => {
                        json!({ "kind": "decomposition-rework-exhausted" })
                    }
                };
                let reason = format!(
                    "{} escalation of {request_id}; disposition {artifact_digest}",
                    decision.as_str()
                );
                Ok(governed
                    .accept(
                        json!({
                            "request_id": request_id,
                            "decision": decision.as_str(),
                            "disposition_digest": artifact_digest,
                            "resolution_seq": resolution_seq,
                            "resume": resume_json,
                        }),
                        &reason,
                    )
                    .await)
            }
            Err(failure) => Err(governed.refuse(failure.message().to_owned()).await),
        }
    }

    /// `publish_run(request_id, dry_run?, target?)` — `mambo publish`.
    /// `dry_run` defaults to TRUE; the real pipeline is a separate
    /// policy verb (`publish_run_real`). For `Tier::Agent` principals
    /// the real pipeline is bounded server-side (MAMBO-4757-01) to the
    /// local target and recorded risk tiers T0-T2; `github` targets and
    /// T3 runs refuse regardless of the verb policy.
    pub(crate) async fn publish_run(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let dry_run = optional_bool(args, "dry_run")?.unwrap_or(true);
        let policy_verb = if dry_run {
            "publish_run"
        } else {
            PUBLISH_RUN_REAL_VERB
        };
        let governed = self.govern("publish_run", policy_verb, args).await?;
        let request_id = required_str(args, "request_id")?.to_owned();
        crate::tools::validate_uuid(&request_id)?;
        let target = match optional_str(args, "target")?.unwrap_or("local") {
            "local" => PublishTargetArg::Local,
            "github" => PublishTargetArg::Github,
            other => {
                return Err(ToolFailure::InvalidParams {
                    detail: format!("`target` {other:?} must be \"local\" or \"github\""),
                });
            }
        };
        let surface = governed.surface;
        if !dry_run
            && surface.principal.tier == Tier::Agent
            && !governed.policy.agent_ceilings.allow_real_publish
        {
            return Err(governed
                .refuse(
                    "the verb policy's agent ceilings do not permit agent principals \
                     to publish with dry_run = false"
                        .to_owned(),
                )
                .await);
        }
        if !dry_run && surface.principal.tier == Tier::Agent {
            // MAMBO-4757-01: the code-level guardrail is authoritative
            // even when operator-verbs.v1 permits agent tier. `github`
            // refuses before any read; a local target needs the run's
            // recorded risk tier to be T0-T2.
            let agent_target = match target {
                PublishTargetArg::Local => AgentPublishTarget::Local,
                PublishTargetArg::Github => AgentPublishTarget::Github,
            };
            let recorded_tier = match agent_target {
                AgentPublishTarget::Github => None,
                AgentPublishTarget::Local => match self.store.show(&request_id).await {
                    Ok(Some(detail)) => Some(detail.summary.risk_tier),
                    Ok(None) => {
                        return Err(governed
                            .refuse(format!(
                                "publish_run with dry_run = false for an agent principal \
                                 requires a run with a recorded risk tier in T0-T2; no run \
                                 is recorded for {request_id}"
                            ))
                            .await);
                    }
                    Err(error) => {
                        return Err(governed
                            .refuse(format!(
                                "publish_run could not read the recorded risk tier for \
                                 {request_id}: {error}"
                            ))
                            .await);
                    }
                },
            };
            if let Err(reason) = crate::governance::authorize_agent_real_publish(
                agent_target,
                recorded_tier.as_deref(),
            ) {
                return Err(governed.refuse(reason).await);
            }
        }
        let writer_url = surface.config.writer_url.clone();
        let local_repository = surface.config.local_publish_repository.clone();
        // The shared publish function builds its own runtime (CLI
        // parity), so it must leave this async thread.
        let outcome = tokio::task::spawn_blocking(move || {
            match mambo_cli::publish_run_blocking(
                &request_id,
                target,
                dry_run,
                Some(&writer_url),
                local_repository.as_deref(),
            ) {
                Ok(PublishRunOutcome::DryRun(intent)) => {
                    Ok(mambo_cli::publication_intent_json(&intent))
                }
                Ok(PublishRunOutcome::Published {
                    facts,
                    envelope_path,
                }) => Ok(mambo_cli::publication_facts_json(
                    &facts,
                    envelope_path.as_deref(),
                )),
                Err(PublishRunError::Refused { message, not_found }) => {
                    Err((format!("publish refused: {message}"), not_found))
                }
                Err(PublishRunError::Failed { message, .. }) => {
                    Err((format!("publish failed: {message}"), false))
                }
            }
        })
        .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(join_error) => {
                return Err(governed
                    .refuse(format!("publish task failed: {join_error}"))
                    .await);
            }
        };
        match outcome {
            Ok(facts) => {
                let reason = if dry_run {
                    "rendered the publication intent (dry run)".to_owned()
                } else {
                    "published the run".to_owned()
                };
                Ok(governed
                    .accept(json!({ "dry_run": dry_run, "publication": facts }), &reason)
                    .await)
            }
            Err((message, _not_found)) => Err(governed.refuse(message).await),
        }
    }

    /// `merge_run(request_id, dry_run?)` — the governed merge verb
    /// (MAMBO-4757-01). `dry_run` defaults to FALSE; with `dry_run = true`
    /// the merge engine evaluates and renders the verdict without
    /// recording, merging, or enqueueing anything. Real merges run the
    /// shared blocking helper (which calls `delivery::decide_merge` over
    /// the frozen `config/merge-bars.v1.toml`), so a HoldForHuman or T3
    /// verdict returns structured held facts without merging and the
    /// tool never exposes or invokes `merge approve`. Every call is
    /// governed by `operator-verbs.v1` and audit-recorded; an audit-write
    /// failure refuses instead of reporting success.
    pub(crate) async fn merge_run(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let governed = self.govern(MERGE_RUN_VERB, MERGE_RUN_VERB, args).await?;
        let dry_run = match optional_bool(args, "dry_run") {
            Ok(value) => value.unwrap_or(false),
            Err(ToolFailure::InvalidParams { detail }) => {
                return Err(governed.refuse(detail).await);
            }
            Err(other) => return Err(other),
        };
        let request_id = match required_str(args, "request_id") {
            Ok(value) => value.to_owned(),
            Err(ToolFailure::InvalidParams { detail }) => {
                return Err(governed.refuse(detail).await);
            }
            Err(other) => return Err(other),
        };
        if let Err(failure) = crate::tools::validate_uuid(&request_id) {
            let detail = match failure {
                ToolFailure::InvalidParams { detail } => detail,
                other => return Err(other),
            };
            return Err(governed.refuse(detail).await);
        }
        let surface = governed.surface;
        let writer_url = surface.config.writer_url.clone();
        let local_repository = surface.config.local_publish_repository.clone();
        // The shared merge helpers build their own runtime (CLI parity),
        // so they must leave this async thread.
        if dry_run {
            let helper_request_id = request_id.clone();
            let evaluated = tokio::task::spawn_blocking(move || {
                merge_evaluate_blocking(
                    &helper_request_id,
                    Some(&writer_url),
                    local_repository.as_deref(),
                )
            })
            .await;
            let facts = match evaluated {
                Ok(Ok(facts)) => facts,
                Ok(Err(failure)) => {
                    let detail = refusal_detail(&failure);
                    return Err(governed
                        .refuse(format!(
                            "merge_run outcome=refused dry_run=true for request {request_id}: \
                             {detail}"
                        ))
                        .await);
                }
                Err(join_error) => {
                    return Err(governed
                        .refuse(format!("merge_run task failed: {join_error}"))
                        .await);
                }
            };
            let mut response = facts;
            if let Some(object) = response.as_object_mut() {
                object.insert("outcome".to_owned(), json!("dry-run"));
                object.insert("dry_run".to_owned(), json!(true));
            }
            let reason = format!("merge_run outcome=dry-run dry_run=true for request {request_id}");
            return governed
                .finish_audited(ActionOutcome::Accepted, response, &reason)
                .await;
        }
        let helper_request_id = request_id.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            merge_run_blocking(
                &helper_request_id,
                Some(&writer_url),
                local_repository.as_deref(),
            )
        })
        .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(join_error) => {
                return Err(governed
                    .refuse(format!("merge_run task failed: {join_error}"))
                    .await);
            }
        };
        // One audit row per call: the outcome category and dry_run flag
        // ride in the reason (the audit table's `outcome` column stays
        // the accepted/refused vocabulary), and an audit-write failure
        // refuses instead of reporting success.
        let (audit_outcome, category, detail) = match &outcome {
            MergeRunOutcome::Merged(_) => (ActionOutcome::Accepted, "merged", None),
            // A hold is a structured result, but the merge itself did not
            // happen: the audit row records the non-merge outcome.
            MergeRunOutcome::HeldForHuman(_) => (ActionOutcome::Refused, "held-for-human", None),
            MergeRunOutcome::Refused(MergeRunRefusal::Engine { message, .. }) => {
                (ActionOutcome::Refused, "refused", Some(message.clone()))
            }
            MergeRunOutcome::Refused(MergeRunRefusal::Parked { reason, .. }) => {
                (ActionOutcome::Refused, "refused", Some(reason.clone()))
            }
        };
        let reason = match detail {
            Some(detail) => format!(
                "merge_run outcome={category} dry_run=false for request {request_id}: {detail}"
            ),
            None => format!("merge_run outcome={category} dry_run=false for request {request_id}"),
        };
        let mut response = merge_run_outcome_json(&outcome);
        if let Some(object) = response.as_object_mut() {
            object.insert("dry_run".to_owned(), json!(false));
        }
        governed
            .finish_audited(audit_outcome, response, &reason)
            .await
    }

    /// `kill_run(request_id, rationale_markdown)` — the kill switch:
    /// mandatory non-trivial rationale, identity `approve` authority,
    /// and the exact fail-closed kill the CLI performs.
    pub(crate) async fn kill_run(&self, args: &JsonObject) -> Result<Value, ToolFailure> {
        let governed = self.govern("kill_run", "kill_run", args).await?;
        let raw_request_id = required_str(args, "request_id")?;
        let request_id = match mambo_cli::kill::parse_request_id(raw_request_id) {
            Ok(parsed) => parsed,
            Err(reason) => return Err(ToolFailure::InvalidParams { detail: reason }),
        };
        let rationale = required_str(args, "rationale_markdown")?.to_owned();
        if let Err(reason) = validate_rationale(&rationale) {
            return Err(governed.refuse(reason).await);
        }
        let surface = governed.surface;
        let identity_policy =
            match identity::IdentityPolicy::load(&surface.config.identity_policy_path) {
                Ok(policy) => policy,
                Err(error) => {
                    return Err(governed
                        .refuse(format!("identity policy is not loadable: {error}"))
                        .await);
                }
            };
        if let Err(reason) =
            mambo_cli::kill::require_kill_authority(&identity_policy, &surface.principal.id)
        {
            return Err(governed.refuse(reason).await);
        }
        let principal = surface.principal.id.clone();
        let writer_url = surface.config.writer_url.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            mambo_cli::kill::kill_request_blocking(request_id, &principal, &writer_url)
        })
        .await;
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(join_error) => {
                return Err(governed
                    .refuse(format!("kill task failed: {join_error}"))
                    .await);
            }
        };
        match outcome {
            Ok(result) if result.not_found => {
                let refusal = governed
                    .refuse(format!("no such run: {raw_request_id}"))
                    .await;
                // Keep the typed not-found shape the read tools use.
                let ToolFailure::Refused { detail } = refusal else {
                    return Err(refusal);
                };
                Err(ToolFailure::NotFound {
                    kind: "run",
                    detail,
                })
            }
            Ok(result) if result.success => {
                let reason = format!("killed run {raw_request_id}: {rationale}");
                Ok(governed
                    .accept(
                        json!({
                            "request_id": raw_request_id,
                            "rationale_markdown": rationale,
                            "report": result.report,
                        }),
                        &reason,
                    )
                    .await)
            }
            Ok(result) => Err(governed
                .refuse(format!(
                    "kill did not settle cleanly; report: {}",
                    result.report
                ))
                .await),
            Err(reason) => Err(governed.refuse(reason).await),
        }
    }
}

/// A syntactically valid but verb-empty policy used only to carry audit
/// context when the real policy failed to load: it authorizes nothing.
const EMPTY_POLICY: &str = r#"
schema_version = "operator-verbs.v1"

[verbs]

[agent_ceilings]
max_review_loop_grants = 0
max_accepted_escalations_per_utc_day = 0
allow_real_publish = false
"#;

/// Re-arms a ratified program's dispatch row after a resolved escalation,
/// delegating through `mambo-cli` so this crate keeps no direct
/// `orchestration` import and no Cargo dependency change.
async fn rearm_program_dispatch_after_resolution(
    pool: &PgPool,
    request_id: &str,
) -> Result<(), String> {
    mambo_cli::rearm_program_dispatch_after_disposition(pool, request_id)
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::SubmissionKind;

    /// The MCP resolution path reaches the shared helper through the
    /// mambo-cli delegation: an invalid request id is rejected by the
    /// shared helper's own parser, proving the delegation is live and the
    /// error surfaces to the caller (no DB connection is needed).
    #[tokio::test]
    async fn resolution_rearm_delegates_through_mambo_cli_to_the_shared_helper() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://factory@127.0.0.1:1/factory")
            .expect("lazy pool");
        let error = super::rearm_program_dispatch_after_resolution(&pool, "not-a-uuid")
            .await
            .expect_err("the shared helper rejects a non-UUID request id");
        assert!(
            error.contains("is not a UUID"),
            "expected the shared helper's validation error, got: {error}"
        );
    }

    #[test]
    fn submission_kind_routes_epics_without_reclassifying_tickets() {
        assert_eq!(
            SubmissionKind::resolve(None, "docs/epics/MAMBO-E-03.md"),
            Ok(SubmissionKind::Program)
        );
        assert_eq!(
            SubmissionKind::resolve(Some("auto"), "docs/tickets/MAMBO-1-01.md"),
            Ok(SubmissionKind::Ticket)
        );
        assert_eq!(
            SubmissionKind::resolve(Some("program"), "briefs/epic.md"),
            Ok(SubmissionKind::Program)
        );
        assert_eq!(
            SubmissionKind::resolve(Some("ticket"), "docs/epics/not-a-program.md"),
            Ok(SubmissionKind::Ticket)
        );
        assert!(SubmissionKind::resolve(Some("other"), "docs/t.md").is_err());
    }
}
