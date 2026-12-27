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

/// `mambo merge <request-id>` — evaluate and act.
pub fn merge_command(request_id: &str, dry_run: bool, json_output: bool) -> ExitCode {
    let Ok(request) = request_uuid(request_id).map_err(|error| eprintln!("merge refused: {error}"))
    else {
        return ExitCode::FAILURE;
    };
    let now = Utc::now();
    if dry_run {
        return match with_engine(async |engine: &Engine| engine.evaluate(request, now).await) {
            Ok(decided) => {
                emit_dry_run(json_output, &decided);
                ExitCode::SUCCESS
            }
            Err(error) => report_failure(&error),
        };
    }
    match with_engine(async |engine: &Engine| engine.decide(request, now).await) {
        Ok(report) => {
            emit_report(json_output, &report);
            ExitCode::SUCCESS
        }
        Err(error) => report_failure(&error),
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
        println!(
            "{}",
            json!({
                "dry_run": true,
                "verdict": verdict_json(&decided.verdict),
                "target_branch_head": decided.target_head,
                "publication_head": decided.publication_head,
                "publication_base": decided.pinned_base,
                "base_current": decided.pinned_base == decided.target_head,
                "changed_paths": decided.changed_paths,
            })
        );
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

fn print_verdict(verdict: &merge::MergeVerdict) {
    println!(
        "verdict for {}: {} (autonomy granted={} effective={})",
        verdict.request_id,
        verdict.decision.as_str(),
        verdict.declared_autonomy.as_str(),
        verdict.effective_autonomy.as_str()
    );
    println!(
        "  tier: declared={} actual={} effective={}",
        verdict.declared_tier.as_str(),
        verdict.actual_tier.as_str(),
        verdict.effective_tier.as_str()
    );
    if !verdict.unmet.is_empty() {
        println!("  unmet predicates:");
        for predicate in &verdict.unmet {
            println!("    - {}", predicate.as_str());
        }
    }
    for reason in &verdict.reasons {
        println!("  reason: {reason}");
    }
    println!(
        "  bars:    {} ({})",
        verdict.bars_version, verdict.bars_digest
    );
    println!("  verdict digest: {}", verdict.verdict_digest);
}

fn emit_report(json_output: bool, report: &MergeReport) {
    if json_output {
        println!(
            "{}",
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
        );
        return;
    }
    print_verdict(&report.verdict);
    println!("  recorded at evidence seq {}", report.verdict_seq);
    match (&report.merged, &report.execution_refusal) {
        (Some(facts), _) => {
            println!(
                "merged {} into {} as {}",
                facts.publication_head, facts.target_branch, facts.merge_commit
            );
            println!(
                "  merge record at evidence seq {}",
                report.merge_seq.unwrap_or_default()
            );
            if report.verdict.sampled {
                println!(
                    "  selected for human review: run `mambo merge review {} --reviewer … \
                     --accept|--reject`",
                    report.verdict.request_id
                );
            }
            if !facts.redeploy_obligations.is_empty() {
                println!("  redeploy obligations raised by this merge:");
                for service in &facts.redeploy_obligations {
                    println!("    - {service}");
                }
            }
        }
        (None, Some(refusal)) => {
            println!("the merge did not happen: {refusal}");
            println!("the request is parked; it appears in `mambo escalation list`");
        }
        (None, None) => {
            println!("parked for a human; it appears in `mambo escalation list`");
            println!(
                "  release it with `mambo merge approve {} --approver … --digest {}`",
                report.verdict.request_id, report.verdict.verdict_digest
            );
        }
    }
}
