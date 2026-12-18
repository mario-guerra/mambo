//! Offline durability and tri-state regression suite for the alerting
//! engine (discovery §12.4/§12.10): journal replay, pending-before-
//! delivery, ack-after-success, crash-simulated replay, malformed/
//! truncated journal tainting, delivery aggregation, and the full
//! unknown/error regression sequence for each check category.

mod common;

use std::collections::HashMap;
use std::path::Path;

use alerter::checks::backup;
use alerter::checks::spend::SpendReading;
use alerter::checks::{self, CheckStatus, CycleInput};
use alerter::config::Config;
use alerter::event::{
    AlertEvent, BACKUP_STALE, CHAIN_BROKEN, CHECK_FAILED_BACKUP, CHECK_FAILED_CHAIN,
    CHECK_FAILED_INVOCATIONS, CHECK_FAILED_QUEUE, CHECK_FAILED_SPEND, Check, DAILY_SPEND_WARNING,
    EventKind, INVOCATION_FAILED, QUEUE_IN_FLIGHT_DEPTH,
};
use alerter::state::{Engine, JournalRecord, Observation, replay};
use chrono::{DateTime, TimeZone, Utc};
use common::{FakeChannel, scratch_dir};
use evidence::{ChainBreak, ChainBreakReason, ChainHead, ChainVerification};
use runs::{Queue, RunSummary, SubStatus};
use serde_json::json;

fn at(minute: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 30, 12, minute, 0).unwrap()
}

fn config() -> Config {
    Config::from_vars(&HashMap::from([(
        "FACTORY_WRITER_DATABASE_URL".to_owned(),
        "postgres://factory_writer:secret@127.0.0.1:1/void".to_owned(),
    )]))
    .expect("minimal config")
}

fn journal_lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn clean_chain() -> ChainVerification {
    ChainVerification::Clean {
        records_checked: 1,
        chain_head: ChainHead {
            last_seq: 1,
            last_hash: "f".repeat(64),
        },
    }
}

fn broken_chain() -> ChainVerification {
    ChainVerification::Broken(ChainBreak {
        seq: 3,
        reason: ChainBreakReason::PreviousHashMismatch,
    })
}

fn in_flight_run(request_id: &str) -> RunSummary {
    RunSummary {
        request_id: request_id.to_owned(),
        program_activity: None,
        parent_request_id: None,
        workflow_type: "test".to_owned(),
        ticket_path: "unknown".to_owned(),
        risk_tier: "T1".to_owned(),
        queue: Queue::InFlight,
        sub_status: SubStatus::Planning,
        first_activity_at: at(0),
        last_activity_at: at(0),
        evidence_record_count: 1,
    }
}

fn healthy_spend() -> SpendReading {
    SpendReading {
        spent_usd: 1.0,
        utc_day: "2026-11-30".to_owned(),
        ceiling_usd: 50.0,
    }
}

fn healthy_backup() -> Result<backup::BackupReading, String> {
    Ok(backup::BackupReading {
        newest: backup::RecordSummary {
            at: at(0),
            status: "verified".to_owned(),
            filename: Some("factory-fresh.dump".to_owned()),
            error: None,
        },
        newest_verified_at: Some(at(0)),
        newest_verified_age_secs: Some(60),
    })
}

fn healthy_input() -> CycleInput {
    CycleInput {
        chain: Ok(clean_chain()),
        invocations: Ok(vec![]),
        merge: Ok(vec![]),
        queue: Ok(Vec::new()),
        spend: Ok(healthy_spend()),
        backup: healthy_backup(),
    }
}

#[tokio::test]
async fn pending_is_journaled_before_delivery_and_acked_after_success() {
    let dir = scratch_dir("engine-pending");
    let journal_path = dir.join("state.jsonl");

    // A failing channel: the pending record must exist without an ack.
    let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
    let failing = FakeChannel::scripted(vec![Err("down".to_owned())]);
    let observations = vec![(
        CHAIN_BROKEN.to_owned(),
        Check::Chain,
        Observation::Active(json!({"seq": 3})),
    )];
    let report = engine.process(at(0), observations.clone(), &failing).await;
    assert_eq!(report.counts.attempted, 1);
    assert_eq!(report.counts.failed, 1);
    assert_eq!(report.counts.pending, 1);
    assert_eq!(report.transitions, vec![format!("fired:{CHAIN_BROKEN}")]);
    let lines = journal_lines(&journal_path);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("\"journal\":\"pending\""));

    // A succeeding retry acks the same event id.
    let ok = FakeChannel::always_ok();
    let report = engine.process(at(1), Vec::new(), &ok).await;
    assert_eq!(report.counts.acknowledged, 1);
    assert_eq!(report.counts.pending, 0);
    let lines = journal_lines(&journal_path);
    assert_eq!(lines.len(), 2);
    assert!(lines[1].contains("\"journal\":\"ack\""));
    assert_eq!(ok.delivered_events()[0].condition, CHAIN_BROKEN);
}

#[tokio::test]
async fn crash_replay_retries_pending_and_suppresses_duplicate_fired() {
    let dir = scratch_dir("engine-replay");
    let journal_path = dir.join("state.jsonl");

    // Fire with a failing channel, then "crash" (drop the engine).
    {
        let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
        let failing = FakeChannel::scripted(vec![Err("down".to_owned())]);
        let observations = vec![(
            CHAIN_BROKEN.to_owned(),
            Check::Chain,
            Observation::Active(json!({"seq": 3})),
        )];
        engine.process(at(0), observations, &failing).await;
    }

    // Replay: the unacknowledged event is retried before reminder
    // processing, and the still-active condition does not re-fire.
    let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
    assert!(!engine.tainted);
    assert_eq!(engine.pending_len(), 1);
    let ok = FakeChannel::always_ok();
    let observations = vec![(
        CHAIN_BROKEN.to_owned(),
        Check::Chain,
        Observation::Active(json!({"seq": 3})),
    )];
    let report = engine.process(at(1), observations, &ok).await;
    assert_eq!(report.counts.attempted, 1, "only the replayed delivery");
    assert_eq!(report.counts.acknowledged, 1);
    assert!(report.transitions.is_empty(), "no duplicate fired");
    assert_eq!(ok.delivered_events().len(), 1);

    // Reminder suppression also survives replay: within the reminder
    // interval nothing new is emitted; after it, a reminder is.
    let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
    let observations = vec![(
        CHAIN_BROKEN.to_owned(),
        Check::Chain,
        Observation::Active(json!({"seq": 3})),
    )];
    let report = engine.process(at(5), observations.clone(), &ok).await;
    assert!(report.transitions.is_empty());
    let report = engine.process(at(10), observations, &ok).await;
    assert_eq!(report.transitions, vec![format!("reminder:{CHAIN_BROKEN}")]);
}

#[tokio::test]
async fn recovery_is_durable_across_restart() {
    let dir = scratch_dir("engine-recovery");
    let journal_path = dir.join("state.jsonl");
    let ok = FakeChannel::always_ok();

    {
        let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
        let fired = vec![(
            DAILY_SPEND_WARNING.to_owned(),
            Check::Spend,
            Observation::Active(json!({"spent_usd": 45.0})),
        )];
        engine.process(at(0), fired, &ok).await;
        let recovered = vec![(
            DAILY_SPEND_WARNING.to_owned(),
            Check::Spend,
            Observation::Inactive,
        )];
        let report = engine.process(at(1), recovered, &ok).await;
        assert_eq!(
            report.transitions,
            vec![format!("recovered:{DAILY_SPEND_WARNING}")]
        );
    }

    // After restart the recovered condition is inactive: a further
    // inactive observation emits nothing, a new active observation fires.
    let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
    let inactive = vec![(
        DAILY_SPEND_WARNING.to_owned(),
        Check::Spend,
        Observation::Inactive,
    )];
    let report = engine.process(at(2), inactive, &ok).await;
    assert!(report.transitions.is_empty());
    let active = vec![(
        DAILY_SPEND_WARNING.to_owned(),
        Check::Spend,
        Observation::Active(json!({"spent_usd": 45.0})),
    )];
    let report = engine.process(at(3), active, &ok).await;
    assert_eq!(
        report.transitions,
        vec![format!("fired:{DAILY_SPEND_WARNING}")]
    );
}

#[test]
fn replay_handles_missing_malformed_and_truncated_journals() {
    let dir = scratch_dir("engine-journal-shapes");

    // Missing file: clean slate.
    let clean = replay(&dir.join("absent.jsonl")).unwrap();
    assert_eq!(clean.events.len(), 0);
    assert_eq!(clean.malformed_lines, 0);
    assert_eq!(clean.next_event_id, 0);

    // Malformed interior line and truncated final line are each skipped
    // and counted; well-formed lines still parse.
    let event = AlertEvent::new(
        EventKind::Fired,
        CHAIN_BROKEN,
        Check::Chain,
        at(0),
        json!({}),
    );
    let good = serde_json::to_string(&JournalRecord::Pending {
        event_id: 0,
        event: event.clone(),
    })
    .unwrap();
    let ack = serde_json::to_string(&JournalRecord::Ack { event_id: 0 }).unwrap();
    let path = dir.join("mixed.jsonl");
    std::fs::write(
        &path,
        format!("{good}\nnot json at all\n{ack}\n{{\"journal\":\"pending\",\"event_id\":9"),
    )
    .unwrap();
    let mixed = replay(&path).unwrap();
    assert_eq!(mixed.events.len(), 1);
    assert!(mixed.acked.contains(&0));
    assert_eq!(mixed.malformed_lines, 2);
    assert_eq!(mixed.next_event_id, 1);
}

#[tokio::test]
async fn malformed_journal_taints_toward_re_alerting_never_silence() {
    let dir = scratch_dir("engine-taint");
    let journal_path = dir.join("state.jsonl");
    let ok = FakeChannel::always_ok();

    // A fired+acked history followed by a truncated line: without taint
    // the active condition would stay suppressed.
    {
        let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
        let observations = vec![(
            CHAIN_BROKEN.to_owned(),
            Check::Chain,
            Observation::Active(json!({"seq": 3})),
        )];
        engine.process(at(0), observations, &ok).await;
    }
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&journal_path)
        .unwrap();
    write!(file, "{{\"journal\":\"pending\",\"ev").unwrap();
    drop(file);

    let mut engine = Engine::from_journal(&journal_path, 600).unwrap();
    assert!(engine.tainted, "malformed history must taint");
    let observations = vec![(
        CHAIN_BROKEN.to_owned(),
        Check::Chain,
        Observation::Active(json!({"seq": 3})),
    )];
    let report = engine.process(at(1), observations, &ok).await;
    assert_eq!(
        report.transitions,
        vec![format!("fired:{CHAIN_BROKEN}")],
        "taint discards suppression: the standing condition re-fires"
    );
}

#[tokio::test]
async fn delivery_aggregation_covers_success_failure_and_partial() {
    let dir = scratch_dir("engine-aggregation");
    let ok = FakeChannel::always_ok();
    let config = config();

    // Total success: two conditions fire, both delivered.
    let mut engine = Engine::from_journal(&dir.join("s.jsonl"), 600).unwrap();
    let two_active = checks::assemble(
        &config,
        CycleInput {
            chain: Ok(broken_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok((0..11).map(|i| in_flight_run(&format!("r{i}"))).collect()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
    );
    let report = engine.process(at(0), two_active.observations, &ok).await;
    assert_eq!(report.counts.attempted, 2);
    assert_eq!(report.counts.acknowledged, 2);
    assert_eq!(report.counts.failed, 0);
    assert_eq!(report.counts.pending, 0);

    // Total failure.
    let mut engine = Engine::from_journal(&dir.join("f.jsonl"), 600).unwrap();
    let failing = FakeChannel::scripted(vec![Err("a".to_owned()), Err("b".to_owned())]);
    let two_active = checks::assemble(
        &config,
        CycleInput {
            chain: Ok(broken_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok((0..11).map(|i| in_flight_run(&format!("r{i}"))).collect()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
    );
    let report = engine
        .process(at(0), two_active.observations, &failing)
        .await;
    assert_eq!(report.counts.attempted, 2);
    assert_eq!(report.counts.acknowledged, 0);
    assert_eq!(report.counts.failed, 2);
    assert_eq!(report.counts.pending, 2);

    // Partial: first delivery succeeds, second fails and stays pending.
    let mut engine = Engine::from_journal(&dir.join("p.jsonl"), 600).unwrap();
    let partial = FakeChannel::scripted(vec![Ok(()), Err("b".to_owned())]);
    let two_active = checks::assemble(
        &config,
        CycleInput {
            chain: Ok(broken_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok((0..11).map(|i| in_flight_run(&format!("r{i}"))).collect()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
    );
    let report = engine
        .process(at(0), two_active.observations, &partial)
        .await;
    assert_eq!(report.counts.attempted, 2);
    assert_eq!(report.counts.acknowledged, 1);
    assert_eq!(report.counts.failed, 1);
    assert_eq!(report.counts.pending, 1);
}

/// The binding tri-state regression sequence (plan §4 Integration) for
/// one check category: activate an underlying condition, return
/// unknown/error, prove no underlying recovery and `check_failed:<check>`
/// activation, then return a successful inactive observation and prove
/// exactly one underlying recovery plus the check-failure recovery.
async fn tri_state_sequence(
    tag: &str,
    underlying: &str,
    check_failed: &str,
    active_input: impl Fn() -> CycleInput,
    error_input: impl Fn() -> CycleInput,
    inactive_input: impl Fn() -> CycleInput,
) {
    let dir = scratch_dir(tag);
    let ok = FakeChannel::always_ok();
    let config = config();
    let mut engine = Engine::from_journal(&dir.join("state.jsonl"), 21_600).unwrap();

    // 1. Activate the underlying condition.
    let assembled = checks::assemble(&config, active_input());
    let report = engine.process(at(0), assembled.observations, &ok).await;
    assert!(
        report.transitions.contains(&format!("fired:{underlying}")),
        "{tag}: expected fired:{underlying}, got {:?}",
        report.transitions
    );

    // 2–4. Unknown/error: no underlying recovery, check_failed fires.
    let assembled = checks::assemble(&config, error_input());
    let report = engine.process(at(1), assembled.observations, &ok).await;
    assert!(
        !report
            .transitions
            .iter()
            .any(|transition| transition == &format!("recovered:{underlying}")),
        "{tag}: unknown must not recover the underlying condition"
    );
    assert!(
        report
            .transitions
            .contains(&format!("fired:{check_failed}")),
        "{tag}: expected fired:{check_failed}, got {:?}",
        report.transitions
    );

    // 5–6. Successful inactive observation: exactly one underlying
    // recovery and the ordinary check_failed recovery.
    let assembled = checks::assemble(&config, inactive_input());
    let report = engine.process(at(2), assembled.observations, &ok).await;
    let recoveries: Vec<&String> = report
        .transitions
        .iter()
        .filter(|transition| transition.starts_with("recovered:"))
        .collect();
    assert!(
        recoveries.contains(&&format!("recovered:{underlying}")),
        "{tag}: expected recovered:{underlying}, got {:?}",
        report.transitions
    );
    assert!(
        recoveries.contains(&&format!("recovered:{check_failed}")),
        "{tag}: expected recovered:{check_failed}, got {:?}",
        report.transitions
    );
    assert_eq!(
        report
            .transitions
            .iter()
            .filter(|transition| *transition == &format!("recovered:{underlying}"))
            .count(),
        1,
        "{tag}: exactly one underlying recovery"
    );
}

#[tokio::test]
async fn tri_state_regression_chain() {
    tri_state_sequence(
        "tri-chain",
        CHAIN_BROKEN,
        CHECK_FAILED_CHAIN,
        || CycleInput {
            chain: Ok(broken_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
        || CycleInput {
            chain: Err("chain verification failed: <redacted>".to_owned()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
        healthy_input,
    )
    .await;
}

#[tokio::test]
async fn tri_state_regression_queue() {
    tri_state_sequence(
        "tri-queue",
        QUEUE_IN_FLIGHT_DEPTH,
        CHECK_FAILED_QUEUE,
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok((0..11).map(|i| in_flight_run(&format!("r{i}"))).collect()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Err("runs listing failed: <redacted>".to_owned()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
        healthy_input,
    )
    .await;
}

#[tokio::test]
async fn tri_state_regression_spend() {
    tri_state_sequence(
        "tri-spend",
        DAILY_SPEND_WARNING,
        CHECK_FAILED_SPEND,
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Ok(SpendReading {
                spent_usd: 49.0,
                utc_day: "2026-11-30".to_owned(),
                ceiling_usd: 50.0,
            }),
            backup: healthy_backup(),
        },
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Err("daily-spend query failed: <redacted>".to_owned()),
            backup: healthy_backup(),
        },
        healthy_input,
    )
    .await;
}

#[tokio::test]
async fn tri_state_regression_backup() {
    tri_state_sequence(
        "tri-backup",
        BACKUP_STALE,
        CHECK_FAILED_BACKUP,
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Ok(healthy_spend()),
            backup: Ok(backup::BackupReading {
                newest: backup::RecordSummary {
                    at: at(0),
                    status: "dump_failed".to_owned(),
                    filename: None,
                    error: Some("pg_dump failed".to_owned()),
                },
                newest_verified_at: None,
                newest_verified_age_secs: None,
            }),
        },
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Ok(healthy_spend()),
            backup: Err("backup manifest unreadable: <redacted>".to_owned()),
        },
        healthy_input,
    )
    .await;
}

/// MAMBO-5-05 (re-based by ADR-0014 §S2): a stuck in-flight run fires
/// `invocation_failed`, an unreadable run-state projection fires
/// `check_failed:invocations` without recovering the underlying
/// condition, and an empty stuck-run result recovers exactly once.
#[tokio::test]
async fn tri_state_regression_invocations() {
    tri_state_sequence(
        "tri-invocations",
        INVOCATION_FAILED,
        CHECK_FAILED_INVOCATIONS,
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Ok(vec![checks::invocations::StuckRun {
                run_key: "01900000-0000-7000-8000-000000000001".to_owned(),
                workflow: "execution-resume".to_owned(),
                step: "enqueued".to_owned(),
                attempts: 4,
                last_error: Some("[400] unknown field granted_review_loops".to_owned()),
                stalled_secs: 9_000,
            }]),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
        || CycleInput {
            chain: Ok(clean_chain()),
            invocations: Err("run-state stuck query failed: <redacted>".to_owned()),
            merge: Ok(vec![]),
            queue: Ok(Vec::new()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
        healthy_input,
    )
    .await;
}

/// The offline backup-staleness E2E (SALSA-3-23 §13.3): a real manifest
/// file on disk drives fresh-quiet → stale-fired → dedup-suppressed →
/// recovered-once through the full engine. Filesystem-only.
#[tokio::test]
async fn backup_staleness_fires_dedups_and_recovers_from_a_real_manifest() {
    let dir = scratch_dir("engine-backup-staleness");
    let manifest_path = dir.join("manifest.jsonl");
    let config = config();
    let ok = FakeChannel::always_ok();
    let mut engine = Engine::from_journal(&dir.join("state.jsonl"), 21_600).unwrap();

    let verified_line = |at: &str| {
        format!(
            "{{\"schema\":\"salsa-backup-manifest.v1\",\"at\":\"{at}\",\"status\":\"verified\",\
             \"filename\":\"factory-x.dump\",\"size_bytes\":10,\"sha256\":\"{}\",\"error\":null}}\n",
            "a".repeat(64)
        )
    };
    let input_at = |now| CycleInput {
        chain: Ok(clean_chain()),
        invocations: Ok(vec![]),
        merge: Ok(vec![]),
        queue: Ok(Vec::new()),
        spend: Ok(healthy_spend()),
        backup: checks::backup::run(&manifest_path, now),
    };

    // 1. Fresh verified backup (one hour old against a 24 h threshold):
    // fully quiet.
    std::fs::write(&manifest_path, verified_line("2026-11-30T11:00:00Z")).unwrap();
    let assembled = checks::assemble(&config, input_at(at(0)));
    assert_eq!(assembled.backup_status, CheckStatus::Ok);
    let report = engine.process(at(0), assembled.observations, &ok).await;
    assert!(
        report.transitions.is_empty(),
        "fresh: no transitions, got {:?}",
        report.transitions
    );

    // 2. The same manifest a day later: stale fires exactly once.
    let later = at(0) + chrono::Duration::days(2);
    let assembled = checks::assemble(&config, input_at(later));
    assert_eq!(assembled.backup_status, CheckStatus::Active);
    let report = engine.process(later, assembled.observations, &ok).await;
    assert_eq!(
        report.transitions,
        vec![format!("fired:{BACKUP_STALE}")],
        "stale fires once"
    );

    // 3. Still stale next cycle, inside the reminder window: suppressed.
    let next = later + chrono::Duration::seconds(300);
    let assembled = checks::assemble(&config, input_at(next));
    let report = engine.process(next, assembled.observations, &ok).await;
    assert!(
        report.transitions.is_empty(),
        "dedup: no transitions, got {:?}",
        report.transitions
    );

    // 4. A fresh verified record lands: exactly one recovery.
    let fresh = next + chrono::Duration::seconds(300);
    std::fs::write(
        &manifest_path,
        format!(
            "{}{}",
            verified_line("2026-11-30T11:00:00Z"),
            verified_line("2026-12-02T11:00:00Z")
        ),
    )
    .unwrap();
    let assembled = checks::assemble(&config, input_at(fresh));
    assert_eq!(assembled.backup_status, CheckStatus::Ok);
    let report = engine.process(fresh, assembled.observations, &ok).await;
    assert_eq!(
        report.transitions,
        vec![format!("recovered:{BACKUP_STALE}")],
        "recovery exactly once"
    );
}

#[test]
fn assemble_reports_statuses_and_embeds_redacted_errors() {
    let config = config();
    let assembled = checks::assemble(
        &config,
        CycleInput {
            chain: Ok(broken_chain()),
            invocations: Ok(vec![]),
            merge: Ok(vec![]),
            queue: Err("runs listing failed: <redacted>".to_owned()),
            spend: Ok(healthy_spend()),
            backup: healthy_backup(),
        },
    );
    assert_eq!(assembled.chain_status, CheckStatus::Active);
    assert_eq!(assembled.queue_status, CheckStatus::Error);
    assert_eq!(assembled.spend_status, CheckStatus::Ok);
    assert_eq!(assembled.backup_status, CheckStatus::Ok);
    // Every queue underlying condition is Unknown; check_failed:queue is
    // active and carries the pre-redacted error string.
    let (_, _, failed) = assembled
        .observations
        .iter()
        .find(|(condition, _, _)| condition == CHECK_FAILED_QUEUE)
        .unwrap();
    let Observation::Active(detail) = failed else {
        panic!("check_failed:queue must be active");
    };
    assert_eq!(detail["error"], "runs listing failed: <redacted>");
    let unknowns = assembled
        .observations
        .iter()
        .filter(|(condition, check, observation)| {
            *check == Check::Queue
                && condition != CHECK_FAILED_QUEUE
                && *observation == Observation::Unknown
        })
        .count();
    assert_eq!(unknowns, 4);
}
