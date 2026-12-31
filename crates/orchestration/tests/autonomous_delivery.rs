//! MAMBO-4757-01-ENGINEAUTONOMY: autonomous local publish, merge, mirror
//! refresh, and next-slice enqueue.
//!
//! These tests exercise the autonomous delivery transition through its
//! public seam with injected effects (no database needed), the real
//! checkout-mirror refresh against local bare Git repositories, and the
//! plan-advance enqueue against the in-memory run-state store.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use contracts::RiskTier;
use orchestration::autonomy::{AutonomyStep, PlanAdvance, apply_autonomy_step};
use orchestration::engine::{
    AutoMergeTakeOutcome, AutonomousDeliveryOutcome, autonomous_delivery_transition,
    refresh_checkout_mirrors,
};
use orchestration::execution::ExecutionRequest;
use orchestration::execution::closure::ClosureDecision;
use run_state::{MemoryRuns, RunStateStore, WorkflowKind};
use uuid::Uuid;

fn memory() -> RunStateStore {
    RunStateStore::Memory(MemoryRuns::default())
}

fn execution_request() -> ExecutionRequest {
    ExecutionRequest {
        request_id: Uuid::now_v7(),
        planning_request_id: Uuid::now_v7(),
        approval_id: "approval-1".to_owned(),
        asserted_plan_digest: format!("sha256:{}", "a".repeat(64)),
        decomposition_digest: format!("sha256:{}", "b".repeat(64)),
        ticket_index: 1,
        parent_ticket_id: "MAMBO-4757".to_owned(),
        target_refs: vec![format!("repo@{}", "c".repeat(40))],
        retry_of: None,
        retry_measures: Vec::new(),
    }
}

fn recorded_order() -> Arc<Mutex<Vec<&'static str>>> {
    Arc::new(Mutex::new(Vec::new()))
}

/// The full transition publishes before merging, refreshes mirrors after
/// a performed merge, and only then advances the plan.
#[tokio::test]
async fn transition_publishes_merges_refreshes_then_advances_in_order() {
    let order = recorded_order();
    let publish_order = order.clone();
    let merge_order = order.clone();
    let refresh_order = order.clone();
    let advance_order = order.clone();

    let outcome = autonomous_delivery_transition(
        true,
        move || async move {
            publish_order.lock().unwrap().push("publish");
            Ok(())
        },
        move || async move {
            merge_order.lock().unwrap().push("merge");
            AutoMergeTakeOutcome::Merged {
                merge_commit: "d".repeat(40),
                sampled: false,
            }
        },
        move |_commit| async move {
            refresh_order.lock().unwrap().push("refresh");
            Ok(())
        },
        move || async move {
            advance_order.lock().unwrap().push("advance");
            Ok(PlanAdvance::Enqueued {
                request_id: Uuid::now_v7(),
                member_id: "SALSA-T-2".to_owned(),
                ticket_index: 2,
            })
        },
    )
    .await;

    assert!(matches!(
        outcome,
        AutonomousDeliveryOutcome::Merged {
            published: true,
            advance: PlanAdvance::Enqueued { .. },
            ..
        }
    ));
    assert_eq!(
        *order.lock().unwrap(),
        vec!["publish", "merge", "refresh", "advance"]
    );
}

/// When the publication ledger already records the execution, the
/// transition does not republish but still merges and advances.
#[tokio::test]
async fn transition_skips_publication_when_ledger_already_records_it() {
    let published = Arc::new(Mutex::new(false));
    let published_flag = published.clone();

    let outcome = autonomous_delivery_transition(
        false,
        move || async move {
            *published_flag.lock().unwrap() = true;
            Ok(())
        },
        || async {
            AutoMergeTakeOutcome::Merged {
                merge_commit: "e".repeat(40),
                sampled: false,
            }
        },
        |_commit| async { Ok(()) },
        || async { Ok(PlanAdvance::NotApplicable) },
    )
    .await;

    assert!(!*published.lock().unwrap(), "publish must not run again");
    assert!(matches!(
        outcome,
        AutonomousDeliveryOutcome::Merged {
            published: false,
            advance: PlanAdvance::NotApplicable,
            ..
        }
    ));
}

/// A publication failure stops before the merge, with no mirror refresh
/// and no plan advance.
#[tokio::test]
async fn publication_failure_stops_fail_closed_before_merge() {
    let merge_called = Arc::new(Mutex::new(false));
    let refresh_called = Arc::new(Mutex::new(false));
    let advance_called = Arc::new(Mutex::new(false));
    let merge_flag = merge_called.clone();
    let refresh_flag = refresh_called.clone();
    let advance_flag = advance_called.clone();

    let outcome = autonomous_delivery_transition(
        true,
        || async { Err("scanner finding: secret detected".to_owned()) },
        move || async move {
            *merge_flag.lock().unwrap() = true;
            AutoMergeTakeOutcome::Merged {
                merge_commit: "f".repeat(40),
                sampled: false,
            }
        },
        move |_commit| async move {
            *refresh_flag.lock().unwrap() = true;
            Ok(())
        },
        move || async move {
            *advance_flag.lock().unwrap() = true;
            Ok(PlanAdvance::NotApplicable)
        },
    )
    .await;

    assert_eq!(
        outcome,
        AutonomousDeliveryOutcome::PublicationFailed {
            detail: "scanner finding: secret detected".to_owned()
        }
    );
    assert!(!*merge_called.lock().unwrap());
    assert!(!*refresh_called.lock().unwrap());
    assert!(!*advance_called.lock().unwrap());
}

/// A `HoldForHuman` verdict stops fail-closed: no mirror refresh and no
/// next-slice advance.
#[tokio::test]
async fn hold_for_human_stops_before_refresh_and_advance() {
    let refresh_called = Arc::new(Mutex::new(false));
    let advance_called = Arc::new(Mutex::new(false));
    let refresh_flag = refresh_called.clone();
    let advance_flag = advance_called.clone();

    let outcome = autonomous_delivery_transition(
        false,
        || async { Ok(()) },
        || async {
            AutoMergeTakeOutcome::HeldForHuman {
                verdict_digest: "sha256:held".to_owned(),
            }
        },
        move |_commit| async move {
            *refresh_flag.lock().unwrap() = true;
            Ok(())
        },
        move || async move {
            *advance_flag.lock().unwrap() = true;
            Ok(PlanAdvance::NotApplicable)
        },
    )
    .await;

    assert_eq!(
        outcome,
        AutonomousDeliveryOutcome::HeldForHuman {
            verdict_digest: "sha256:held".to_owned()
        }
    );
    assert!(!*refresh_called.lock().unwrap());
    assert!(!*advance_called.lock().unwrap());
}

/// A parked merge failure stops fail-closed with no refresh or advance.
#[tokio::test]
async fn merge_parked_stops_before_refresh_and_advance() {
    let refresh_called = Arc::new(Mutex::new(false));
    let advance_called = Arc::new(Mutex::new(false));
    let refresh_flag = refresh_called.clone();
    let advance_flag = advance_called.clone();

    let outcome = autonomous_delivery_transition(
        false,
        || async { Ok(()) },
        || async {
            AutoMergeTakeOutcome::Parked {
                detail: "merge conflict".to_owned(),
            }
        },
        move |_commit| async move {
            *refresh_flag.lock().unwrap() = true;
            Ok(())
        },
        move || async move {
            *advance_flag.lock().unwrap() = true;
            Ok(PlanAdvance::NotApplicable)
        },
    )
    .await;

    assert_eq!(
        outcome,
        AutonomousDeliveryOutcome::MergeParked {
            detail: "merge conflict".to_owned()
        }
    );
    assert!(!*refresh_called.lock().unwrap());
    assert!(!*advance_called.lock().unwrap());
}

/// A skipped merge writes nothing further: no refresh, no advance.
#[tokio::test]
async fn merge_skip_stops_before_refresh_and_advance() {
    let advance_called = Arc::new(Mutex::new(false));
    let advance_flag = advance_called.clone();

    let outcome = autonomous_delivery_transition(
        false,
        || async { Ok(()) },
        || async { AutoMergeTakeOutcome::Skipped(delivery::AutoMergeSkip::NotPublished) },
        |_commit| async { Ok(()) },
        move || async move {
            *advance_flag.lock().unwrap() = true;
            Ok(PlanAdvance::NotApplicable)
        },
    )
    .await;

    assert_eq!(
        outcome,
        AutonomousDeliveryOutcome::MergeSkipped(delivery::AutoMergeSkip::NotPublished)
    );
    assert!(!*advance_called.lock().unwrap());
}

/// A mirror-refresh failure after a performed merge stops before the plan
/// advance, so the next slice is never enqueued.
#[tokio::test]
async fn mirror_refresh_failure_stops_before_plan_advance() {
    let advance_called = Arc::new(Mutex::new(false));
    let advance_flag = advance_called.clone();

    let outcome = autonomous_delivery_transition(
        false,
        || async { Ok(()) },
        || async {
            AutoMergeTakeOutcome::Merged {
                merge_commit: "1".repeat(40),
                sampled: false,
            }
        },
        |_commit| async { Err("git fetch failed".to_owned()) },
        move || async move {
            *advance_flag.lock().unwrap() = true;
            Ok(PlanAdvance::NotApplicable)
        },
    )
    .await;

    assert_eq!(
        outcome,
        AutonomousDeliveryOutcome::MirrorRefreshFailed {
            detail: "git fetch failed".to_owned()
        }
    );
    assert!(!*advance_called.lock().unwrap());
}

/// A plan-advance failure surfaces as its own fail-closed outcome.
#[tokio::test]
async fn plan_advance_failure_surfaces_fail_closed() {
    let outcome = autonomous_delivery_transition(
        false,
        || async { Ok(()) },
        || async {
            AutoMergeTakeOutcome::Merged {
                merge_commit: "2".repeat(40),
                sampled: false,
            }
        },
        |_commit| async { Ok(()) },
        || async { Err("run-state enqueue failed".to_owned()) },
    )
    .await;

    assert_eq!(
        outcome,
        AutonomousDeliveryOutcome::PlanAdvanceFailed {
            detail: "run-state enqueue failed".to_owned()
        }
    );
}

/// A fresh T0–T2 autonomy dispatch is enqueued under its deterministic
/// execution request id; a T3 (`AwaitingHuman`) or parked disposition
/// enqueues nothing.
#[tokio::test]
async fn apply_autonomy_step_enqueues_only_a_fresh_dispatch() {
    let run_state = memory();

    let dispatch_request = execution_request();
    let expected_key = dispatch_request.request_id.to_string();
    let advance = apply_autonomy_step(
        &run_state,
        AutonomyStep::Dispatch {
            tier: RiskTier::T1,
            request: dispatch_request,
            member_id: "MAMBO-4757-T-2".to_owned(),
            ticket_index: 2,
        },
    )
    .await
    .expect("dispatch applies");
    assert!(matches!(
        advance,
        PlanAdvance::Enqueued {
            ticket_index: 2,
            ..
        }
    ));
    let row = run_state
        .find(&expected_key)
        .await
        .expect("run-state lookup succeeds")
        .expect("next slice enqueued");
    assert_eq!(row.workflow, WorkflowKind::Execution);
    assert_eq!(row.payload["request_id"], serde_json::json!(expected_key));

    let awaiting = apply_autonomy_step(
        &run_state,
        AutonomyStep::AwaitingHuman { tier: RiskTier::T3 },
    )
    .await
    .expect("T3 is a clean awaiting-human stop");
    assert_eq!(awaiting, PlanAdvance::AwaitingHuman { tier: RiskTier::T3 });

    let parked = apply_autonomy_step(
        &run_state,
        AutonomyStep::Parked {
            decision: ClosureDecision::Complete,
        },
    )
    .await
    .expect("parked is a clean stop");
    assert_eq!(parked, PlanAdvance::Parked);

    let in_flight = run_state
        .in_flight(10)
        .await
        .expect("in-flight lookup succeeds");
    assert_eq!(in_flight.len(), 1, "only the fresh dispatch was enqueued");
    assert_eq!(in_flight[0].run_key, expected_key);
}

/// A T3 plan advance through the transition never enqueues a next slice,
/// even after a performed merge and a successful mirror refresh.
#[tokio::test]
async fn t3_plan_advance_enqueues_no_next_slice() {
    let run_state = memory();
    let state = run_state.clone();
    let outcome = autonomous_delivery_transition(
        false,
        || async { Ok(()) },
        || async {
            AutoMergeTakeOutcome::Merged {
                merge_commit: "3".repeat(40),
                sampled: false,
            }
        },
        |_commit| async { Ok(()) },
        move || async move {
            apply_autonomy_step(&state, AutonomyStep::AwaitingHuman { tier: RiskTier::T3 }).await
        },
    )
    .await;
    assert!(matches!(
        outcome,
        AutonomousDeliveryOutcome::Merged {
            advance: PlanAdvance::AwaitingHuman { tier: RiskTier::T3 },
            ..
        }
    ));
    assert!(
        run_state
            .in_flight(10)
            .await
            .expect("in-flight lookup succeeds")
            .is_empty()
    );
}

// ---------------------------------------------------------------------
// Local Git fixtures for the real checkout-mirror refresh.
// ---------------------------------------------------------------------

fn git(path: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .expect("run git fixture command");
    assert!(
        output.status.success(),
        "git {:?} in {} failed: {}",
        args,
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn init_repo(path: &Path) {
    std::fs::create_dir_all(path).expect("create repo directory");
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.email", "test@example.com"]);
    git(path, &["config", "user.name", "Test"]);
}

/// An origin bare repository, a seed working clone that owns `main`, and
/// a checkout mirror cloned from the bare repository while it lags behind
/// the merged head.
struct MirrorFixture {
    _temp: tempfile::TempDir,
    checkout_root: PathBuf,
    publish_repository: PathBuf,
    mirror: PathBuf,
    merged_head: String,
}

fn mirror_fixture() -> MirrorFixture {
    let temp = tempfile::tempdir().expect("temp dir");
    let root = temp.path();
    let publish_repository = root.join("publish.git");
    std::fs::create_dir_all(&publish_repository).expect("create bare repo");
    git(&publish_repository, &["init", "-q", "--bare"]);

    let seed = root.join("seed");
    init_repo(&seed);
    std::fs::write(seed.join("lib.txt"), "v1\n").expect("write seed file");
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "v1"]);
    git(
        &seed,
        &[
            "remote",
            "add",
            "origin",
            publish_repository.to_str().expect("utf-8 publish path"),
        ],
    );
    git(&seed, &["push", "-q", "-u", "origin", "main"]);

    let checkout_root = root.join("checkout");
    std::fs::create_dir_all(&checkout_root).expect("create checkout root");
    let mirror = checkout_root.join("product");
    git(
        root,
        &[
            "clone",
            "-q",
            "-b",
            "main",
            publish_repository.to_str().expect("utf-8 publish path"),
            mirror.to_str().expect("utf-8 mirror path"),
        ],
    );
    // A non-git sibling under the checkout root must be left untouched.
    std::fs::create_dir_all(checkout_root.join("notes")).expect("create non-git dir");

    std::fs::write(seed.join("lib.txt"), "v2\n").expect("update seed file");
    git(&seed, &["add", "."]);
    git(&seed, &["commit", "-qm", "v2"]);
    git(&seed, &["push", "-q", "origin", "main"]);
    let merged_head = git(&seed, &["rev-parse", "HEAD"]);

    MirrorFixture {
        _temp: temp,
        checkout_root,
        publish_repository,
        mirror,
        merged_head,
    }
}

/// The real mirror refresh fetches the merged head from the publication
/// repository into every clone under the checkout root and checks it out.
#[test]
fn refresh_checkout_mirrors_advances_every_clone_to_the_merged_head() {
    let fixture = mirror_fixture();
    assert_ne!(
        git(&fixture.mirror, &["rev-parse", "HEAD"]),
        fixture.merged_head
    );

    refresh_checkout_mirrors(
        &fixture.checkout_root,
        &fixture.publish_repository,
        &fixture.merged_head,
    )
    .expect("mirror refresh succeeds");

    assert_eq!(
        git(&fixture.mirror, &["rev-parse", "HEAD"]),
        fixture.merged_head
    );
    assert_eq!(
        std::fs::read_to_string(fixture.mirror.join("lib.txt")).expect("read mirror file"),
        "v2\n"
    );
}

/// A missing checkout root or malformed head is a clear failure, never a
/// silent no-op.
#[test]
fn refresh_checkout_mirrors_refuses_missing_root_and_malformed_head() {
    let fixture = mirror_fixture();
    let missing = fixture.checkout_root.join("absent");
    let error =
        refresh_checkout_mirrors(&missing, &fixture.publish_repository, &fixture.merged_head)
            .expect_err("missing checkout root refuses");
    assert!(error.contains("not a directory"), "{error}");

    let error = refresh_checkout_mirrors(
        &fixture.checkout_root,
        &fixture.publish_repository,
        "not-a-sha",
    )
    .expect_err("malformed head refuses");
    assert!(error.contains("40-hex"), "{error}");
}

/// End-to-end over the injected seam with real git and in-memory
/// run-state: a converged standalone execution publishes, merges, the
/// mirrors refresh to the merged head, and the next eligible slice is
/// enqueued.
#[tokio::test]
async fn converged_standalone_execution_publishes_merges_refreshes_and_enqueues() {
    let fixture = mirror_fixture();
    let run_state = memory();
    let state = run_state.clone();
    let next_request = execution_request();
    let next_key = next_request.request_id.to_string();
    let checkout_root = fixture.checkout_root.clone();
    let publish_repository = fixture.publish_repository.clone();
    let merged_head = fixture.merged_head.clone();

    let outcome = autonomous_delivery_transition(
        true,
        || async { Ok(()) },
        {
            let merged_head = merged_head.clone();
            move || async move {
                AutoMergeTakeOutcome::Merged {
                    merge_commit: merged_head,
                    sampled: false,
                }
            }
        },
        {
            let checkout_root = checkout_root.clone();
            let publish_repository = publish_repository.clone();
            move |commit| {
                let checkout_root = checkout_root.clone();
                let publish_repository = publish_repository.clone();
                async move {
                    refresh_checkout_mirrors(&checkout_root, &publish_repository, &commit)
                }
            }
        },
        move || async move {
            apply_autonomy_step(
                &state,
                AutonomyStep::Dispatch {
                    tier: RiskTier::T2,
                    request: next_request,
                    member_id: "MAMBO-4757-T-1".to_owned(),
                    ticket_index: 1,
                },
            )
            .await
        },
    )
    .await;

    assert!(matches!(
        outcome,
        AutonomousDeliveryOutcome::Merged {
            published: true,
            advance: PlanAdvance::Enqueued {
                ticket_index: 1,
                ..
            },
            ..
        }
    ));
    assert_eq!(git(&fixture.mirror, &["rev-parse", "HEAD"]), merged_head);
    let row = run_state
        .find(&next_key)
        .await
        .expect("run-state lookup succeeds")
        .expect("next slice enqueued");
    assert_eq!(row.workflow, WorkflowKind::Execution);
}
