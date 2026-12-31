//! `mambo merge` terminal `RESULT:` summary and the shared blocking merge
//! helper (MAMBO-4757-01). Everything here is offline: the rendering and
//! outcome seams are pure functions over constructed `MergeReport` values,
//! and the CLI refusal path is exercised by spawning the real binary
//! without a configured writer database.

use std::path::Path;
use std::process::{Command, Output};

use contracts::RiskTier;
use mambo_cli::merge::{
    MergeRunOutcome, MergeRunRefusal, merge_outcome_from_report, merge_refusal_line,
    merge_report_json, merge_report_text, merge_result_line, merge_run_blocking,
    merge_run_outcome_json,
};
use merge::engine::MergeReport;
use merge::record::MergeFacts;
use merge::{Autonomy, MergeDecision, MergeVerdict, Predicate, TrackRecord};
use serde_json::Value;
use uuid::Uuid;

const REQUEST_ID: &str = "019b0000-0000-7000-8000-0000000a4757";
const VERDICT_DIGEST: &str =
    "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const MERGE_COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn request_id() -> Uuid {
    Uuid::parse_str(REQUEST_ID).expect("canonical uuid fixture")
}

fn verdict(decision: MergeDecision, unmet: Vec<Predicate>) -> MergeVerdict {
    MergeVerdict {
        request_id: request_id(),
        workflow: "execution-loop".to_owned(),
        decision,
        declared_tier: RiskTier::T2,
        actual_tier: RiskTier::T2,
        effective_tier: RiskTier::T2,
        declared_autonomy: Autonomy::Sampled,
        effective_autonomy: if decision == MergeDecision::HoldForHuman {
            Autonomy::Mandatory
        } else {
            Autonomy::Sampled
        },
        satisfied: vec![Predicate::ChainVerified],
        unmet,
        reasons: Vec::new(),
        sampled: decision == MergeDecision::SampleMerge,
        promotion_eligible: false,
        bars_version: "merge-bars.v1".to_owned(),
        bars_digest: format!("sha256:{}", "b".repeat(64)),
        verdict_digest: VERDICT_DIGEST.to_owned(),
    }
}

fn merged_report() -> MergeReport {
    MergeReport {
        verdict: verdict(MergeDecision::SampleMerge, Vec::new()),
        verdict_seq: 7,
        merged: Some(MergeFacts {
            merge_commit: MERGE_COMMIT.to_owned(),
            publication_head: "fedcba9876543210fedcba9876543210fedcba98".to_owned(),
            target_branch: "main".to_owned(),
            target: "local".to_owned(),
            merged_tree: "1111111111111111111111111111111111111111".to_owned(),
            result_tree_digest: format!("sha256:{}", "c".repeat(64)),
            changed_paths: vec!["crates/mambo-cli/src/merge.rs".to_owned()],
            redeploy_obligations: vec!["cli".to_owned()],
        }),
        merge_seq: Some(8),
        track_record: TrackRecord::empty(),
        execution_refusal: None,
    }
}

fn held_report() -> MergeReport {
    MergeReport {
        verdict: verdict(
            MergeDecision::HoldForHuman,
            vec![Predicate::ReviewStageGo, Predicate::TestStagePass],
        ),
        verdict_seq: 11,
        merged: None,
        merge_seq: None,
        track_record: TrackRecord::empty(),
        execution_refusal: None,
    }
}

fn execution_refused_report() -> MergeReport {
    let mut report = held_report();
    report.verdict = verdict(MergeDecision::Merge, Vec::new());
    report.execution_refusal = Some(
        "publication fedcba98 was built on base 00000000, but main is now at 01234567; \
         republish against the current head"
            .to_owned(),
    );
    report
}

fn assert_single_terminal_result(text: &str, expected_line: &str) {
    assert_eq!(
        text.matches("RESULT:").count(),
        1,
        "exactly one RESULT summary line: {text}"
    );
    assert!(
        text.ends_with(&format!("\n\n{expected_line}\n")),
        "the summary is blank-line-separated and terminal: {text:?}"
    );
    assert_eq!(
        text.lines().last(),
        Some(expected_line),
        "nothing follows the RESULT line"
    );
    assert_eq!(
        text.lines()
            .filter(|line| line.starts_with("RESULT:"))
            .count(),
        1
    );
}

#[test]
fn merged_plain_text_ends_with_the_merged_result_line() {
    let report = merged_report();
    let text = merge_report_text(&report);
    assert_single_terminal_result(&text, "RESULT: MERGED into main (0123456)");
    // Existing detail is preserved ahead of the summary.
    assert!(
        text.contains("merged fedcba9876543210fedcba9876543210fedcba98 into main as "),
        "{text}"
    );
    assert!(text.contains("  merge record at evidence seq 8"), "{text}");
    assert!(
        text.contains("  redeploy obligations raised by this merge:"),
        "{text}"
    );
    assert_eq!(
        merge_result_line(&report),
        "RESULT: MERGED into main (0123456)"
    );
}

#[test]
fn held_plain_text_ends_with_the_human_approval_result_line() {
    let report = held_report();
    let text = merge_report_text(&report);
    let expected = format!(
        "RESULT: HELD FOR HUMAN APPROVAL — run `mambo merge approve {REQUEST_ID} \
         --approver <principal> --digest {VERDICT_DIGEST}`"
    );
    assert_single_terminal_result(&text, &expected);
    assert!(text.contains("    - review-stage-go"), "{text}");
    assert!(text.contains("    - test-stage-pass"), "{text}");
    assert_eq!(merge_result_line(&report), expected);
}

#[test]
fn post_verdict_execution_refusal_ends_with_not_merged_and_the_reason() {
    let report = execution_refused_report();
    let text = merge_report_text(&report);
    let reason = report
        .execution_refusal
        .as_deref()
        .expect("refusal fixture");
    let expected = format!("RESULT: NOT MERGED ({reason})");
    assert_single_terminal_result(&text, &expected);
    assert!(
        text.contains(&format!("the merge did not happen: {reason}")),
        "{text}"
    );
    assert_eq!(merge_result_line(&report), expected);
}

#[test]
fn refusal_line_is_single_line_and_names_a_reason() {
    assert_eq!(
        merge_refusal_line("merge failed: git output line one\nline two"),
        "RESULT: NOT MERGED (merge failed: git output line one line two)"
    );
    assert_eq!(
        merge_refusal_line("merge refused: FACTORY_WRITER_DATABASE_URL is not set"),
        "RESULT: NOT MERGED (merge refused: FACTORY_WRITER_DATABASE_URL is not set)"
    );
    assert_eq!(
        merge_refusal_line("   "),
        "RESULT: NOT MERGED (no reason given)"
    );
}

#[test]
fn json_report_preserves_the_schema_and_carries_no_result_text() {
    let report = merged_report();
    let value = merge_report_json(&report);
    let object = value.as_object().expect("object document");
    let mut keys: Vec<_> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "execution_refusal",
            "merge_seq",
            "merged",
            "track_record",
            "verdict",
            "verdict_seq",
        ]
    );
    let verdict = object["verdict"].as_object().expect("verdict object");
    let mut verdict_keys: Vec<_> = verdict.keys().map(String::as_str).collect();
    verdict_keys.sort_unstable();
    assert_eq!(
        verdict_keys,
        [
            "actual_tier",
            "bars_digest",
            "bars_version",
            "decision",
            "declared_autonomy",
            "declared_tier",
            "effective_autonomy",
            "effective_tier",
            "promotion_eligible",
            "reasons",
            "request_id",
            "sampled",
            "satisfied",
            "unmet",
            "verdict_digest",
            "workflow",
        ]
    );
    let merged = object["merged"].as_object().expect("merged object");
    let mut merged_keys: Vec<_> = merged.keys().map(String::as_str).collect();
    merged_keys.sort_unstable();
    assert_eq!(
        merged_keys,
        [
            "changed_paths",
            "merge_commit",
            "merged_tree",
            "publication_head",
            "redeploy_obligations",
            "result_tree_digest",
            "target_branch",
        ]
    );
    let track_record = object["track_record"].as_object().expect("track record");
    let mut record_keys: Vec<_> = track_record.keys().map(String::as_str).collect();
    record_keys.sort_unstable();
    assert_eq!(
        record_keys,
        ["accepted", "considered", "demoted", "reverts", "soaking"]
    );

    assert_eq!(object["verdict_seq"], 7);
    assert_eq!(object["merge_seq"], 8);
    assert_eq!(object["verdict"]["verdict_digest"], VERDICT_DIGEST);
    assert_eq!(object["merged"]["merge_commit"], MERGE_COMMIT);
    assert_eq!(object["merged"]["target_branch"], "main");
    assert_eq!(object["track_record"]["considered"], 0);

    let serialized = serde_json::to_string(&value).expect("serializable json");
    assert!(!serialized.contains("RESULT:"), "{serialized}");
    assert!(
        !serialized.contains("HELD FOR HUMAN APPROVAL"),
        "{serialized}"
    );
    assert!(!serialized.contains("NOT MERGED"), "{serialized}");
}

#[test]
fn outcome_classification_reports_merged_held_and_refused_without_approving() {
    let merged = merge_outcome_from_report(merged_report());
    assert!(
        matches!(&merged, MergeRunOutcome::Merged(report) if report.merged.is_some()),
        "a merged report is Merged"
    );
    let merged_json = merge_run_outcome_json(&merged);
    assert_eq!(merged_json["outcome"], "merged");
    assert_eq!(merged_json["verdict_digest"], VERDICT_DIGEST);
    assert_eq!(merged_json["merged"]["merge_commit"], MERGE_COMMIT);
    assert_eq!(merged_json["merged"]["target_branch"], "main");

    let held = merge_outcome_from_report(held_report());
    let MergeRunOutcome::HeldForHuman(report) = &held else {
        panic!("a hold-for-human report is HeldForHuman");
    };
    assert!(
        report.merged.is_none(),
        "a held report never carries merge facts"
    );
    let held_json = merge_run_outcome_json(&held);
    assert_eq!(held_json["outcome"], "held-for-human");
    assert_eq!(held_json["verdict_digest"], VERDICT_DIGEST);
    assert_eq!(
        held_json["unmet"],
        serde_json::json!(["review-stage-go", "test-stage-pass"])
    );
    assert!(
        held_json.get("merged").is_none(),
        "the held outcome exposes no merge facts: {held_json}"
    );

    let refused = merge_outcome_from_report(execution_refused_report());
    let MergeRunOutcome::Refused(MergeRunRefusal::Parked { reason, .. }) = &refused else {
        panic!("a post-verdict execution refusal is Refused/Parked");
    };
    assert!(
        reason.contains("republish against the current head"),
        "{reason}"
    );
    let refused_json = merge_run_outcome_json(&refused);
    assert_eq!(refused_json["outcome"], "refused");
    assert_eq!(refused_json["kind"], "parked");
    assert_eq!(refused_json["verdict_digest"], VERDICT_DIGEST);
    assert_eq!(refused_json["unmet"], serde_json::json!([]));

    // Defensive boundary: a merging verdict that produced neither merge
    // facts nor an execution refusal is refused, never reported merged.
    let mut inconsistent = held_report();
    inconsistent.verdict = verdict(MergeDecision::Merge, Vec::new());
    let outcome = merge_outcome_from_report(inconsistent);
    let MergeRunOutcome::Refused(MergeRunRefusal::Parked { reason, .. }) = &outcome else {
        panic!("an inconsistent merging verdict is Refused/Parked");
    };
    assert!(
        reason.contains("returned no merge for merge verdict"),
        "{reason}"
    );
    assert_eq!(merge_run_outcome_json(&outcome)["kind"], "parked");
}

#[test]
fn blocking_helper_refuses_invalid_ids_and_missing_database_offline() {
    let invalid = merge_run_blocking("not-a-uuid", Some("postgres://unused"), None);
    let MergeRunOutcome::Refused(MergeRunRefusal::Engine { message, not_found }) = &invalid else {
        panic!("an invalid request id is a refused engine outcome");
    };
    assert!(
        message.starts_with("merge refused: invalid request id not-a-uuid"),
        "{message}"
    );
    assert!(!not_found);
    assert_eq!(merge_run_outcome_json(&invalid)["outcome"], "refused");
    assert_eq!(merge_run_outcome_json(&invalid)["kind"], "engine");

    let missing_database = merge_run_blocking(REQUEST_ID, None, None);
    let MergeRunOutcome::Refused(MergeRunRefusal::Engine { message, not_found }) =
        &missing_database
    else {
        panic!("a missing writer URL is a refused engine outcome");
    };
    assert_eq!(
        message,
        "merge refused: FACTORY_WRITER_DATABASE_URL is not set"
    );
    assert!(!not_found);
    let json = merge_run_outcome_json(&missing_database);
    assert_eq!(json["outcome"], "refused");
    assert_eq!(json["message"], message.as_str());
    assert_eq!(json["not_found"], false);

    // The refusal reason projects as the single terminal RESULT line.
    let line = merge_refusal_line(message);
    assert_eq!(
        line,
        "RESULT: NOT MERGED (merge refused: FACTORY_WRITER_DATABASE_URL is not set)"
    );
}

fn mambo(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mambo"))
        .args(args)
        .env_remove("FACTORY_WRITER_DATABASE_URL")
        .env_remove("MAMBO_LOCAL_PUBLISH_REPO")
        .output()
        .expect("spawn mambo")
}

#[test]
fn cli_plain_refusal_ends_with_the_not_merged_result_line() {
    let output = mambo(&["merge", REQUEST_ID]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    assert_eq!(
        stdout,
        "RESULT: NOT MERGED (merge refused: FACTORY_WRITER_DATABASE_URL is not set)\n"
    );
    let stderr = String::from_utf8(output.stderr).expect("utf8 stderr");
    assert_eq!(
        stderr,
        "merge refused: FACTORY_WRITER_DATABASE_URL is not set\n"
    );
}

#[test]
fn cli_json_refusal_prints_no_result_summary_text() {
    let output = mambo(&["merge", REQUEST_ID, "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    assert!(
        stdout.is_empty(),
        "no RESULT text on the JSON path: {stdout:?}"
    );
    let stderr = String::from_utf8(output.stderr).expect("utf8 stderr");
    assert_eq!(
        stderr,
        "merge refused: FACTORY_WRITER_DATABASE_URL is not set\n"
    );
}

#[test]
fn cli_invalid_request_id_refusal_is_a_single_result_line() {
    let output = mambo(&["merge", "not-a-uuid"]);
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    assert_eq!(stdout.lines().count(), 1, "{stdout:?}");
    assert!(
        stdout.starts_with("RESULT: NOT MERGED (merge refused: invalid request id "),
        "{stdout}"
    );
    assert!(stdout.ends_with(")\n"), "{stdout:?}");
}

/// Guard against a regression in the public outcome JSON shape: the three
/// variants must remain distinguishable by `outcome` and never carry the
/// plain-text summary.
#[test]
fn outcome_json_never_carries_result_summary_text() {
    for outcome in [
        merge_outcome_from_report(merged_report()),
        merge_outcome_from_report(held_report()),
        merge_outcome_from_report(execution_refused_report()),
        merge_run_blocking(REQUEST_ID, None, None),
    ] {
        let serialized =
            serde_json::to_string(&merge_run_outcome_json(&outcome)).expect("serializable");
        assert!(!serialized.contains("RESULT:"), "{serialized}");
        let value: Value = serde_json::from_str(&serialized).expect("json");
        assert!(value["outcome"].is_string(), "{serialized}");
    }
}

/// The shared helper consumes `delivery::decide_merge`, whose engine must
/// carry the default-on disjoint merge queue the CLI always enabled.
/// Constructing the engine loads the committed bar file and needs no
/// database connection.
#[test]
fn delivery_decide_merge_engine_wires_the_default_disjoint_queue() {
    let runtime = tokio::runtime::Runtime::new().expect("tokio runtime");
    runtime.block_on(async {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let pool =
            sqlx::PgPool::connect_lazy("postgres://unused@127.0.0.1:1/unused").expect("lazy pool");
        let engine = delivery::decide_merge_engine(pool, &root, &root)
            .expect("bar file loads from the repository root");
        let expected = std::env::var(delivery::MERGE_QUEUE_DISJOINT_ENV)
            .map(|value| value.trim() != "0")
            .unwrap_or(true);
        assert_eq!(
            engine.disjoint_merge_queue(),
            expected,
            "decide_merge must apply the default-on disjoint merge queue"
        );
        assert!(expected, "the default posture is queue-enabled");
    });
}
