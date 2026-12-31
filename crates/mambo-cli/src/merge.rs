//! `mambo merge` — the evidence-gated merge verb (SALSA-3-26, ADR-0011).
//!
//! Every subcommand here is a thin operator surface over
//! [`merge::Engine`]: the policy, the predicates, and the decision live
//! in the `merge` crate, and this module's whole job is resolving the
//! prerequisites (writer URL, identity policy, repository root, local
//! publication target), calling the engine, and rendering the result in
//! the shape the rest of the CLI renders things.
//!
//! The default form evaluates and acts. `--dry-run` evaluates and prints
//! without recording or merging, which is the form an operator uses to
//! read a verdict before approving it.

use std::process::ExitCode;

use chrono::Utc;
use contracts::SamplingVerdict;
use merge::engine::{Decided, MergeReport};
use merge::{Engine, EngineError};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{DATABASE_URL_ENV, NOT_FOUND_EXIT_CODE, identity_check, validate_local_repository};

/// Everything the engine needs to exist before a verdict is possible.
struct Prerequisites {
    database_url: String,
    root: std::path::PathBuf,
    repository: std::path::PathBuf,
}

fn prerequisites() -> Result<Prerequisites, String> {
    let database_url =
        std::env::var(DATABASE_URL_ENV).map_err(|_| format!("{DATABASE_URL_ENV} is not set"))?;
    let root = std::env::current_dir()
        .map_err(|error| format!("cannot resolve current directory: {error}"))
        .and_then(|cwd| identity_check::repository_root(&cwd))?;
    // The merge target is the same local repository the local
    // publication target writes to: merge lands what publish pushed.
    let repository =
        validate_local_repository(std::env::var(crate::LOCAL_PUBLISH_REPO_ENV).ok().as_deref())?;
    Ok(Prerequisites {
        database_url,
        root,
        repository,
    })
}

fn request_uuid(request_id: &str) -> Result<Uuid, String> {
    Uuid::parse_str(request_id).map_err(|error| format!("invalid request id {request_id}: {error}"))
}

/// Runs one engine call against a fresh pool, in the CLI's blocking
/// style: build the runtime, connect, call, close.
fn with_engine<T>(
    call: impl AsyncFnOnce(&Engine) -> Result<T, EngineError>,
) -> Result<T, EngineError> {
    let prerequisites = prerequisites().map_err(EngineError::Refused)?;
    let runtime =
        tokio::runtime::Runtime::new().map_err(|error| EngineError::Failed(error.to_string()))?;
    runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&prerequisites.database_url)
            .await
            .map_err(|error| EngineError::Failed(format!("database connection failed: {error}")))?;
        let disjoint_merge_queue = std::env::var("MAMBO_MERGE_QUEUE_DISJOINT")
            .map(|v| v.trim() != "0")
            .unwrap_or(true);
        let engine = Engine::new(pool.clone(), &prerequisites.root, &prerequisites.repository)
            .map(|engine| engine.with_disjoint_merge_queue(disjoint_merge_queue));
        let result = match engine {
            Ok(engine) => call(&engine).await,
            Err(error) => Err(error),
        };
        pool.close().await;
        result
    })
}

fn report_failure(error: &EngineError) -> ExitCode {
    eprintln!("{error}");
    match error {
        EngineError::NotFound(_) => ExitCode::from(NOT_FOUND_EXIT_CODE),
        _ => ExitCode::FAILURE,
    }
}

/// The structured outcome of one shared blocking merge evaluation
/// (MAMBO-4757-01): both the CLI and the MCP server consume the same
/// three-way result.
#[derive(Debug, Clone)]
pub enum MergeRunOutcome {
    /// The bar permitted the merge (possibly sampled) and it landed.
    Merged(MergeReport),
    /// The bar parked the request for a human. This helper never releases
    /// a hold and exposes no `merge approve` behavior.
    HeldForHuman(MergeReport),
    /// The merge did not happen: the engine refused or failed before a
    /// verdict, or a recorded verdict could not be executed.
    Refused(MergeRunRefusal),
}

/// Why [`MergeRunOutcome::Refused`] did not merge.
#[derive(Debug, Clone)]
pub enum MergeRunRefusal {
    /// Nothing was recorded: a prerequisite refused, the request has no
    /// evidence, or infrastructure failed.
    Engine {
        /// The rendered diagnostic (`merge refused: …` / `merge failed: …`).
        message: String,
        /// `true` for the no-evidence refusal (CLI exit code 2).
        not_found: bool,
    },
    /// A verdict was recorded, but the merge itself was refused and the
    /// request parked (a stale publication base, for instance).
    Parked {
        /// The report the engine returned.
        report: Box<MergeReport>,
        /// The reason the merge did not happen.
        reason: String,
    },
}

/// Classifies one engine report into the three shared merge outcomes. A
/// report carrying merge facts is `Merged`; a post-verdict execution
/// refusal (or a merging verdict with no merge facts) is `Refused`
/// (parked); a `hold-for-human` verdict is `HeldForHuman`. No branch
/// releases a hold.
#[must_use]
pub fn merge_outcome_from_report(report: MergeReport) -> MergeRunOutcome {
    if report.merged.is_some() {
        return MergeRunOutcome::Merged(report);
    }
    if let Some(reason) = report.execution_refusal.clone() {
        return MergeRunOutcome::Refused(MergeRunRefusal::Parked {
            report: Box::new(report),
            reason,
        });
    }
    if report.verdict.decision == merge::MergeDecision::HoldForHuman {
        return MergeRunOutcome::HeldForHuman(report);
    }
    let reason = format!(
        "the merge engine returned no merge for {} verdict",
        report.verdict.decision.as_str()
    );
    MergeRunOutcome::Refused(MergeRunRefusal::Parked {
        report: Box::new(report),
        reason,
    })
}

/// The resolved inputs every blocking merge call needs.
struct MergePrerequisites {
    request: Uuid,
    database_url: String,
    root: std::path::PathBuf,
    repository: std::path::PathBuf,
}

/// Resolves the shared merge prerequisites with the CLI's exact refusal
/// diagnostics: the request id, the writer URL, the repository root, and
/// the validated local publication target. `None` keeps the CLI's exact
/// missing-variable diagnostic; `local_repository_raw` stays unvalidated
/// until here so both operator surfaces refuse identically.
fn resolve_merge_prerequisites(
    request_id: &str,
    database_url: Option<&str>,
    local_repository_raw: Option<&str>,
) -> Result<MergePrerequisites, MergeRunRefusal> {
    let refused = |detail: String| MergeRunRefusal::Engine {
        message: format!("merge refused: {detail}"),
        not_found: false,
    };
    let request = request_uuid(request_id).map_err(refused)?;
    let database_url = database_url
        .map(str::to_owned)
        .ok_or_else(|| refused(format!("{DATABASE_URL_ENV} is not set")))?;
    let root = std::env::current_dir()
        .map_err(|error| format!("cannot resolve current directory: {error}"))
        .and_then(|cwd| identity_check::repository_root(&cwd))
        .map_err(refused)?;
    let repository = validate_local_repository(local_repository_raw).map_err(refused)?;
    Ok(MergePrerequisites {
        request,
        database_url,
        root,
        repository,
    })
}

/// The runtime failure shape shared by the blocking merge entry points.
fn merge_runtime_failure(error: std::io::Error) -> MergeRunRefusal {
    MergeRunRefusal::Engine {
        message: format!("merge failed: {error}"),
        not_found: false,
    }
}

/// The merge verb both operator surfaces run (MAMBO-4757-01 extraction
/// of the `mambo merge` decide path): it resolves the same prerequisites
/// the CLI always enforced, evaluates `config/merge-bars.v1.toml` through
/// [`delivery::decide_merge`] (with the default disjoint merge queue),
/// and returns structured [`MergeRunOutcome`] facts. Blocking: it builds
/// its own Tokio runtime exactly as the CLI does, so the async MCP server
/// wraps it in `spawn_blocking`.
///
/// `database_url` is the writer connection string ([`DATABASE_URL_ENV`]
/// on the CLI; the MCP server's configured writer URL) — `None` keeps the
/// CLI's exact missing-variable diagnostic. `local_repository_raw` is the
/// unvalidated local publication target ([`LOCAL_PUBLISH_REPO_ENV`] on
/// the CLI); validation stays here so both surfaces refuse identically.
///
/// This helper deliberately has no approval parameter and never calls
/// `Engine::approve_and_merge`: a held verdict is reported, never
/// released.
#[must_use]
pub fn merge_run_blocking(
    request_id: &str,
    database_url: Option<&str>,
    local_repository_raw: Option<&str>,
) -> MergeRunOutcome {
    let prerequisites =
        match resolve_merge_prerequisites(request_id, database_url, local_repository_raw) {
            Ok(prerequisites) => prerequisites,
            Err(refusal) => return MergeRunOutcome::Refused(refusal),
        };
    let MergePrerequisites {
        request,
        database_url,
        root,
        repository,
    } = prerequisites;
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => return MergeRunOutcome::Refused(merge_runtime_failure(error)),
    };
    runtime.block_on(async {
        let pool = match sqlx::PgPool::connect(&database_url).await {
            Ok(pool) => pool,
            Err(error) => {
                return MergeRunOutcome::Refused(MergeRunRefusal::Engine {
                    message: format!("merge failed: database connection failed: {error}"),
                    not_found: false,
                });
            }
        };
        let result = delivery::decide_merge(&pool, &root, &repository, request, Utc::now()).await;
        pool.close().await;
        match result {
            Ok(report) => merge_outcome_from_report(report),
            Err(error) => {
                let not_found = matches!(error, EngineError::NotFound(_));
                MergeRunOutcome::Refused(MergeRunRefusal::Engine {
                    message: error.to_string(),
                    not_found,
                })
            }
        }
    })
}

/// The structured dry-run document one `mambo merge --dry-run --json`
/// evaluation renders, reused by the MCP `merge_run(dry_run = true)`
/// surface so both read the same verdict facts.
fn dry_run_json(decided: &Decided) -> Value {
    json!({
        "dry_run": true,
        "verdict": verdict_json(&decided.verdict),
        "target_branch_head": decided.target_head,
        "publication_head": decided.publication_head,
        "publication_base": decided.pinned_base,
        "base_current": decided.pinned_base == decided.target_head,
        "changed_paths": decided.changed_paths,
    })
}

/// Evaluation-only companion to [`merge_run_blocking`] for the MCP
/// `merge_run(dry_run = true)` surface (MAMBO-4757-01): resolves the same
/// prerequisites, builds the merge engine through
/// [`delivery::decide_merge_engine`] (default-on disjoint queue), and
/// calls [`Engine::evaluate`]. It records no verdict, merges nothing,
/// enqueues nothing, and never exposes `merge approve`.
///
/// # Errors
/// Returns the shared [`MergeRunRefusal::Engine`] shape for a refused
/// prerequisite or engine read; an evaluation itself is always `Ok`.
pub fn merge_evaluate_blocking(
    request_id: &str,
    database_url: Option<&str>,
    local_repository_raw: Option<&str>,
) -> Result<Value, MergeRunRefusal> {
    let prerequisite_failure = |error: sqlx::Error| MergeRunRefusal::Engine {
        message: format!("merge failed: database connection failed: {error}"),
        not_found: false,
    };
    let MergePrerequisites {
        request,
        database_url,
        root,
        repository,
    } = resolve_merge_prerequisites(request_id, database_url, local_repository_raw)?;
    let runtime = tokio::runtime::Runtime::new().map_err(merge_runtime_failure)?;
    runtime.block_on(async {
        let pool = sqlx::PgPool::connect(&database_url)
            .await
            .map_err(prerequisite_failure)?;
        let result = async {
            let engine = delivery::decide_merge_engine(pool.clone(), &root, &repository)?;
            engine.evaluate(request, Utc::now()).await
        }
        .await;
        pool.close().await;
        match result {
            Ok(decided) => Ok(dry_run_json(&decided)),
            Err(error) => Err(MergeRunRefusal::Engine {
                not_found: matches!(error, EngineError::NotFound(_)),
                message: error.to_string(),
            }),
        }
    })
}

/// Stable JSON facts for the shared blocking merge helper (MAMBO-4757-01):
/// `merged`, `held-for-human` (verdict digest and unmet predicates
/// included), or `refused`. Carries no `RESULT:` summary text.
#[must_use]
pub fn merge_run_outcome_json(outcome: &MergeRunOutcome) -> Value {
    match outcome {
        MergeRunOutcome::Merged(report) => json!({
            "outcome": "merged",
            "request_id": report.verdict.request_id.to_string(),
            "verdict_digest": report.verdict.verdict_digest,
            "workflow": report.verdict.workflow,
            "effective_tier": report.verdict.effective_tier.as_str(),
            "sampled": report.verdict.sampled,
            "verdict_seq": report.verdict_seq,
            "merge_seq": report.merge_seq,
            "merged": report.merged.as_ref().map(|facts| json!({
                "merge_commit": facts.merge_commit,
                "publication_head": facts.publication_head,
                "target_branch": facts.target_branch,
                "merged_tree": facts.merged_tree,
                "result_tree_digest": facts.result_tree_digest,
                "changed_paths": facts.changed_paths,
                "redeploy_obligations": facts.redeploy_obligations,
            })),
        }),
        MergeRunOutcome::HeldForHuman(report) => json!({
            "outcome": "held-for-human",
            "request_id": report.verdict.request_id.to_string(),
            "verdict_digest": report.verdict.verdict_digest,
            "unmet": report.verdict.unmet.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
            "reasons": report.verdict.reasons,
            "effective_tier": report.verdict.effective_tier.as_str(),
            "sampled": report.verdict.sampled,
            "verdict_seq": report.verdict_seq,
        }),
        MergeRunOutcome::Refused(MergeRunRefusal::Engine { message, not_found }) => json!({
            "outcome": "refused",
            "kind": "engine",
            "message": message,
            "not_found": not_found,
        }),
        MergeRunOutcome::Refused(MergeRunRefusal::Parked { report, reason }) => json!({
            "outcome": "refused",
            "kind": "parked",
            "request_id": report.verdict.request_id.to_string(),
            "verdict_digest": report.verdict.verdict_digest,
            "unmet": report.verdict.unmet.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
            "reasons": report.verdict.reasons,
            "reason": reason,
        }),
    }
}

/// The single terminal `RESULT:` summary line for one merge report:
/// `MERGED`, `HELD FOR HUMAN APPROVAL`, or `NOT MERGED` (a post-verdict
/// execution refusal or a non-merging verdict without a hold).
#[must_use]
pub fn merge_result_line(report: &MergeReport) -> String {
    if let Some(facts) = &report.merged {
        return format!(
            "RESULT: MERGED into {} ({})",
            single_line(&facts.target_branch),
            short_sha(&facts.merge_commit)
        );
    }
    if let Some(refusal) = &report.execution_refusal {
        return merge_refusal_line(refusal);
    }
    if report.verdict.decision == merge::MergeDecision::HoldForHuman {
        return format!(
            "RESULT: HELD FOR HUMAN APPROVAL — run `mambo merge approve {} --approver <principal> --digest {}`",
            report.verdict.request_id, report.verdict.verdict_digest
        );
    }
    merge_refusal_line(&format!(
        "the merge engine returned no merge for {} verdict",
        report.verdict.decision.as_str()
    ))
}

/// The single terminal `RESULT: NOT MERGED (<reason>)` summary line for a
/// refusal that produced no report. Control whitespace is collapsed so
/// the summary is always exactly one line.
#[must_use]
pub fn merge_refusal_line(reason: &str) -> String {
    let reason = single_line(reason);
    let reason = if reason.is_empty() {
        "no reason given".to_owned()
    } else {
        reason
    };
    format!("RESULT: NOT MERGED ({reason})")
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Git's conventional 7-character short form; tolerant of short or
/// non-UTF-8-boundary input so a malformed commit id never panics.
fn short_sha(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

/// `mambo merge <request-id>` — evaluate and act.
pub fn merge_command(request_id: &str, dry_run: bool, json_output: bool) -> ExitCode {
    if dry_run {
        let Ok(request) =
            request_uuid(request_id).map_err(|error| eprintln!("merge refused: {error}"))
        else {
            return ExitCode::FAILURE;
        };
        let now = Utc::now();
        return match with_engine(async |engine: &Engine| engine.evaluate(request, now).await) {
            Ok(decided) => {
                emit_dry_run(json_output, &decided);
                ExitCode::SUCCESS
            }
            Err(error) => report_failure(&error),
        };
    }
    let database_url = std::env::var(DATABASE_URL_ENV).ok();
    let local_repository = std::env::var(crate::LOCAL_PUBLISH_REPO_ENV).ok();
    match merge_run_blocking(
        request_id,
        database_url.as_deref(),
        local_repository.as_deref(),
    ) {
        MergeRunOutcome::Merged(report) | MergeRunOutcome::HeldForHuman(report) => {
            emit_report(json_output, &report);
            ExitCode::SUCCESS
        }
        MergeRunOutcome::Refused(MergeRunRefusal::Parked { report, .. }) => {
            emit_report(json_output, &report);
            ExitCode::SUCCESS
        }
        MergeRunOutcome::Refused(MergeRunRefusal::Engine { message, not_found }) => {
            eprintln!("{message}");
            if !json_output {
                println!("{}", merge_refusal_line(&message));
            }
            if not_found {
                ExitCode::from(NOT_FOUND_EXIT_CODE)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

/// `mambo merge approve <request-id>` — release a parked merge.
pub fn merge_approve_command(
    request_id: &str,
    approver: &str,
    asserted_digest: Option<&str>,
    json_output: bool,
) -> ExitCode {
    let Ok(request) = request_uuid(request_id).map_err(|error| eprintln!("merge refused: {error}"))
    else {
        return ExitCode::FAILURE;
    };
    let policy = match identity_check::load_repository_policy() {
        Ok(policy) => policy,
        Err(error) => {
            eprintln!("merge refused: identity policy is not loadable: {error}");
            return ExitCode::FAILURE;
        }
    };
    let now = Utc::now();
    match with_engine(async |engine: &Engine| {
        engine
            .approve_and_merge(request, approver, asserted_digest, &policy, now)
            .await
    }) {
        Ok(report) => {
            emit_report(json_output, &report);
            ExitCode::SUCCESS
        }
        Err(error) => report_failure(&error),
    }
}

/// `mambo merge review <request-id> --verdict …` — record a human's
/// post-hoc verdict on a sampled merge.
pub fn merge_review_command(
    request_id: &str,
    reviewer: &str,
    accept: bool,
    reasons: &[String],
) -> ExitCode {
    let Ok(request) = request_uuid(request_id).map_err(|error| eprintln!("merge refused: {error}"))
    else {
        return ExitCode::FAILURE;
    };
    let verdict = if accept {
        SamplingVerdict::Accept
    } else {
        SamplingVerdict::Reject
    };
    if !accept && reasons.is_empty() {
        eprintln!("merge refused: a rejected sampled review must name at least one reason");
        return ExitCode::FAILURE;
    }
    let now = Utc::now();
    match with_engine(async |engine: &Engine| {
        engine
            .record_sampled_review(request, reviewer, verdict, reasons, now)
            .await
    }) {
        Ok(seq) => {
            println!(
                "recorded sampled review ({}) for {request_id} by {reviewer}; evidence seq {seq}",
                verdict.as_str()
            );
            if !accept {
                println!(
                    "the rejection demotes this cell's autonomy; `mambo merge status` shows the \
                     new posture"
                );
            }
            ExitCode::SUCCESS
        }
        Err(error) => report_failure(&error),
    }
}

/// `mambo merge revert <request-id>` — undo a merge the engine made.
pub fn merge_revert_command(request_id: &str, reason: &str, actor: &str) -> ExitCode {
    let Ok(request) = request_uuid(request_id).map_err(|error| eprintln!("merge refused: {error}"))
    else {
        return ExitCode::FAILURE;
    };
    if reason.trim().is_empty() {
        eprintln!("merge refused: a revert must name a reason");
        return ExitCode::FAILURE;
    }
    let now = Utc::now();
    match with_engine(async |engine: &Engine| engine.revert(request, reason, actor, now).await) {
        Ok((outcome, seq)) => {
            println!(
                "reverted merge {} on {} as {}; evidence seq {seq}",
                outcome.reverted_merge, outcome.branch, outcome.revert_commit
            );
            println!(
                "the target tree is restored to {} and this cell's autonomy is demoted",
                outcome.restored_tree
            );
            ExitCode::SUCCESS
        }
        Err(error) => report_failure(&error),
    }
}

/// `mambo merge status` — the posture the bar and the chain currently
/// produce, per cell.
pub fn merge_status_command(json_output: bool) -> ExitCode {
    let now = Utc::now();
    match with_engine(async |engine: &Engine| {
        let observations = engine.observations().await?;
        Ok((engine.bars().clone(), observations))
    }) {
        Ok((bars, observations)) => {
            let mut cells = Vec::new();
            for workflow in merge::WorkflowType::ALL {
                for tier in contracts::RiskTier::ALL {
                    let Some(bar) = bars.bar(*workflow, *tier) else {
                        continue;
                    };
                    let record = merge::TrackRecord::derive(&observations, *workflow, *tier, now);
                    cells.push(json!({
                        "workflow": workflow.as_str(),
                        "tier": tier.as_str(),
                        "granted_autonomy": bar.autonomy.as_str(),
                        "considered": record.considered,
                        "accepted": record.accepted,
                        "soaking": record.soaking,
                        "reverts": record.reverts,
                        "policy_violations": record.policy_violations,
                        "justifies_auto": record.justifies_auto,
                        "promotion_eligible": record.promotion_eligible,
                        "demoted": record.demoted,
                        "reasons": record.demotion_reasons,
                    }));
                }
            }
            if json_output {
                println!(
                    "{}",
                    json!({
                        "bars_version": bars.version(),
                        "bars_digest": bars.digest(),
                        "target_branch": bars.target_branch(),
                        "merges_observed": observations.len(),
                        "cells": cells,
                    })
                );
                return ExitCode::SUCCESS;
            }
            println!(
                "merge bars {} ({}) targeting {}",
                bars.version(),
                bars.digest(),
                bars.target_branch()
            );
            println!("{} merge observations in the chain", observations.len());
            for cell in &cells {
                println!(
                    "  {}/{}: granted={} considered={} accepted={} soaking={} reverts={} \
                     violations={} auto-justified={} demoted={}",
                    render(cell, "workflow"),
                    render(cell, "tier"),
                    render(cell, "granted_autonomy"),
                    render(cell, "considered"),
                    render(cell, "accepted"),
                    render(cell, "soaking"),
                    render(cell, "reverts"),
                    render(cell, "policy_violations"),
                    render(cell, "justifies_auto"),
                    render(cell, "demoted"),
                );
                if let Some(reasons) = cell.get("reasons").and_then(Value::as_array) {
                    for reason in reasons {
                        println!("      - {}", reason.as_str().unwrap_or_default());
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => report_failure(&error),
    }
}

fn render(cell: &Value, key: &str) -> String {
    cell.get(key).map_or_else(
        || "?".to_owned(),
        |value| {
            value
                .as_str()
                .map_or_else(|| value.to_string(), str::to_owned)
        },
    )
}

fn verdict_json(verdict: &merge::MergeVerdict) -> Value {
    json!({
        "request_id": verdict.request_id,
        "workflow": verdict.workflow,
        "decision": verdict.decision.as_str(),
        "declared_tier": verdict.declared_tier.as_str(),
        "actual_tier": verdict.actual_tier.as_str(),
        "effective_tier": verdict.effective_tier.as_str(),
        "declared_autonomy": verdict.declared_autonomy.as_str(),
        "effective_autonomy": verdict.effective_autonomy.as_str(),
        "satisfied": verdict.satisfied.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        "unmet": verdict.unmet.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        "reasons": verdict.reasons,
        "sampled": verdict.sampled,
        "promotion_eligible": verdict.promotion_eligible,
        "bars_version": verdict.bars_version,
        "bars_digest": verdict.bars_digest,
        "verdict_digest": verdict.verdict_digest,
    })
}

fn emit_dry_run(json_output: bool, decided: &Decided) {
    if json_output {
        println!("{}", dry_run_json(decided));
        return;
    }
    print_verdict(&decided.verdict);
    println!("  target head:      {}", decided.target_head);
    println!("  publication head: {}", decided.publication_head);
    if decided.pinned_base == decided.target_head {
        println!("  base:             current");
    } else {
        println!(
            "  base:             STALE ({} is not the target head); republish before merging",
            decided.pinned_base
        );
    }
    println!("  changed paths:    {}", decided.changed_paths.len());
    println!("nothing was recorded and nothing was merged (--dry-run)");
}

fn verdict_lines(verdict: &merge::MergeVerdict, lines: &mut Vec<String>) {
    lines.push(format!(
        "verdict for {}: {} (autonomy granted={} effective={})",
        verdict.request_id,
        verdict.decision.as_str(),
        verdict.declared_autonomy.as_str(),
        verdict.effective_autonomy.as_str()
    ));
    lines.push(format!(
        "  tier: declared={} actual={} effective={}",
        verdict.declared_tier.as_str(),
        verdict.actual_tier.as_str(),
        verdict.effective_tier.as_str()
    ));
    if !verdict.unmet.is_empty() {
        lines.push("  unmet predicates:".to_owned());
        for predicate in &verdict.unmet {
            lines.push(format!("    - {}", predicate.as_str()));
        }
    }
    for reason in &verdict.reasons {
        lines.push(format!("  reason: {reason}"));
    }
    lines.push(format!(
        "  bars:    {} ({})",
        verdict.bars_version, verdict.bars_digest
    ));
    lines.push(format!("  verdict digest: {}", verdict.verdict_digest));
}

fn print_verdict(verdict: &merge::MergeVerdict) {
    let mut lines = Vec::new();
    verdict_lines(verdict, &mut lines);
    println!("{}", lines.join("\n"));
}

/// Stable JSON for one merge report — the `--json` document of
/// `mambo merge`, unchanged by the plain-text `RESULT:` summary.
#[must_use]
pub fn merge_report_json(report: &MergeReport) -> Value {
    json!({
        "verdict": verdict_json(&report.verdict),
        "verdict_seq": report.verdict_seq,
        "merge_seq": report.merge_seq,
        "execution_refusal": report.execution_refusal,
        "merged": report.merged.as_ref().map(|facts| json!({
            "merge_commit": facts.merge_commit,
            "publication_head": facts.publication_head,
            "target_branch": facts.target_branch,
            "merged_tree": facts.merged_tree,
            "result_tree_digest": facts.result_tree_digest,
            "changed_paths": facts.changed_paths,
            "redeploy_obligations": facts.redeploy_obligations,
        })),
        "track_record": {
            "considered": report.track_record.considered,
            "accepted": report.track_record.accepted,
            "soaking": report.track_record.soaking,
            "reverts": report.track_record.reverts,
            "demoted": report.track_record.demoted,
        },
    })
}

/// Human-readable `mambo merge` report text: the verdict detail, then a
/// blank line, then exactly one terminal `RESULT:` summary line and
/// nothing after it.
#[must_use]
pub fn merge_report_text(report: &MergeReport) -> String {
    let mut lines = Vec::new();
    verdict_lines(&report.verdict, &mut lines);
    lines.push(format!("  recorded at evidence seq {}", report.verdict_seq));
    match (&report.merged, &report.execution_refusal) {
        (Some(facts), _) => {
            lines.push(format!(
                "merged {} into {} as {}",
                facts.publication_head, facts.target_branch, facts.merge_commit
            ));
            lines.push(format!(
                "  merge record at evidence seq {}",
                report.merge_seq.unwrap_or_default()
            ));
            if report.verdict.sampled {
                lines.push(format!(
                    "  selected for human review: run `mambo merge review {} --reviewer … \
                     --accept|--reject`",
                    report.verdict.request_id
                ));
            }
            if !facts.redeploy_obligations.is_empty() {
                lines.push("  redeploy obligations raised by this merge:".to_owned());
                for service in &facts.redeploy_obligations {
                    lines.push(format!("    - {service}"));
                }
            }
        }
        (None, Some(refusal)) => {
            lines.push(format!("the merge did not happen: {refusal}"));
            lines.push("the request is parked; it appears in `mambo escalation list`".to_owned());
        }
        (None, None) => {
            lines.push("parked for a human; it appears in `mambo escalation list`".to_owned());
            lines.push(format!(
                "  release it with `mambo merge approve {} --approver … --digest {}`",
                report.verdict.request_id, report.verdict.verdict_digest
            ));
        }
    }
    lines.push(String::new());
    lines.push(merge_result_line(report));
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

fn emit_report(json_output: bool, report: &MergeReport) {
    if json_output {
        println!("{}", merge_report_json(report));
        return;
    }
    print!("{}", merge_report_text(report));
}
