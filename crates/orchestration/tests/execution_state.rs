//! Database-gated integration tests for the durable execution state
//! (SALSA-2-11, E-SALSA-2-11-04/05): operation dispatch/completion
//! lifecycle and atomic request-scoped idempotency claims against a real
//! PostgreSQL role topology.
//!
//! These tests are `#[ignore]`d: they require a disposable PostgreSQL
//! instance and explicit opt-in environment:
//!   - `MAMBO_TEST_ADMIN_DATABASE_URL`, `MAMBO_TEST_MIGRATE_DATABASE_URL`,
//!     and `MAMBO_TEST_WRITER_DATABASE_URL` pointing at a disposable
//!     PostgreSQL with the factory role topology (infra/compose).
//!
//! Each test creates its own throwaway database (owner `factory_migrate`),
//! runs the `0001_execution_state.sql` migration, exercises the repository
//! through the writer role, and drops the database.

use std::str::FromStr;

use orchestration::execution::persistence::{
    ClaimError, ClaimResult, CompletionDisposition, DispatchState, ExecutionStateRepo,
    OperationOutput, PendingClaim,
};
use sqlx::PgPool;
use sqlx::postgres::PgConnectOptions;
use uuid::Uuid;

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

/// A disposable database carrying the execution-state schema, plus the
/// admin pool needed to drop it afterwards.
struct Disposable {
    repo: ExecutionStateRepo,
    writer: PgPool,
    maintenance: PgPool,
    database: String,
}

async fn disposable_repo() -> Disposable {
    // A v7 uuid suffix keeps concurrently created test databases unique
    // even when their creation timestamps collide.
    let database = format!(
        "mambo_exec_state_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    );
    let maintenance = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();
    let migrator = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0001_execution_state.sql"))
        .execute(&migrator)
        .await
        .unwrap();
    migrator.close().await;
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    Disposable {
        repo: ExecutionStateRepo::new(writer.clone()),
        writer,
        maintenance,
        database,
    }
}

impl Disposable {
    async fn drop_database(self) {
        self.writer.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.maintenance)
            .await
            .unwrap();
        self.maintenance.close().await;
    }
}

/// A store-shaped digest (`sha256:` + 64 hex), matching the
/// `execution_claims` CHECK constraint.
fn digest(byte: u8) -> String {
    let hex: String = [byte; 32]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256:{hex}")
}

/// The identical `(request_id, stage_name, attempt)` dispatched twice is
/// in-doubt (never redispatched), and once completed it replays the stored
/// outcome instead of inserting.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn duplicate_dispatch_is_in_doubt_then_replays_the_completed_outcome() {
    let disposable = disposable_repo().await;
    let repo = &disposable.repo;
    let request_id = Uuid::now_v7();
    let stage_id = Uuid::now_v7();

    let first = repo
        .insert_dispatched(request_id, "code", 1, stage_id, &[digest(0x11)])
        .await
        .unwrap();
    assert_eq!(first, DispatchState::Dispatched { stage_id });

    // A second dispatch of the same operation boundary is in-doubt and
    // returns the ORIGINAL stage id, not the retry's.
    let second = repo
        .insert_dispatched(request_id, "code", 1, Uuid::now_v7(), &[digest(0x11)])
        .await
        .unwrap();
    assert_eq!(second, DispatchState::InDoubt { stage_id });

    repo.complete_operation(
        request_id,
        "code",
        1,
        "report",
        CompletionDisposition::Completed,
        &[OperationOutput {
            name: "patch.v1".to_owned(),
            digest: digest(0x22),
        }],
        &[PendingClaim {
            key: "request:code:patch.v1:attempt:1".to_owned(),
            digest: digest(0x22),
        }],
    )
    .await
    .unwrap();

    let third = repo
        .insert_dispatched(request_id, "code", 1, Uuid::now_v7(), &[digest(0x11)])
        .await
        .unwrap();
    match third {
        DispatchState::AlreadyCompleted(completed) => {
            assert_eq!(completed.stage_id, stage_id);
            assert_eq!(completed.verdict, "report");
            assert_eq!(completed.disposition, CompletionDisposition::Completed);
            assert_eq!(completed.outputs.len(), 1);
            assert_eq!(completed.outputs[0].digest, digest(0x22));
        }
        other => panic!("expected AlreadyCompleted, got {other:?}"),
    }
    disposable.drop_database().await;
}

/// Completion and its claims commit in ONE transaction: a claim digest
/// mismatch aborts the whole completion and the operation stays
/// dispatched (no partial state).
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn claim_mismatch_aborts_the_whole_completion_transaction() {
    let disposable = disposable_repo().await;
    let repo = &disposable.repo;
    let request_id = Uuid::now_v7();

    // Bind the key up front with the true digest.
    let bound = repo
        .claim(request_id, "request:test:findings:attempt:1", &digest(0xaa))
        .await
        .unwrap();
    assert_eq!(
        bound,
        ClaimResult::Claimed {
            digest: digest(0xaa)
        }
    );

    repo.insert_dispatched(request_id, "test", 1, Uuid::now_v7(), &[digest(0x33)])
        .await
        .unwrap();
    let error = repo
        .complete_operation(
            request_id,
            "test",
            1,
            "pass",
            CompletionDisposition::Completed,
            &[OperationOutput {
                name: "test-report.v2".to_owned(),
                digest: digest(0x44),
            }],
            &[PendingClaim {
                // Same key, DIFFERENT digest: fail-closed mismatch.
                key: "request:test:findings:attempt:1".to_owned(),
                digest: digest(0xbb),
            }],
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("claim mismatch"));

    // The aborted transaction left the operation dispatched, not
    // completed: no partial completion state is observable.
    let completed = repo
        .completed_operation(request_id, "test", 1)
        .await
        .unwrap();
    assert!(completed.is_none(), "mismatch must abort the completion");
    // And the original claim digest is untouched.
    let stored = repo
        .claimed_digest(request_id, "request:test:findings:attempt:1")
        .await
        .unwrap();
    assert_eq!(stored, Some(digest(0xaa)));
    disposable.drop_database().await;
}

/// Claims are immutable per `(request_id, key)` but independent across
/// requests, even under the same contract-style key literal.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn claims_replay_identically_and_are_scoped_per_request() {
    let disposable = disposable_repo().await;
    let repo = &disposable.repo;
    let request_a = Uuid::now_v7();
    let request_b = Uuid::now_v7();
    let key = "request:result-tree:v1";

    let first = repo.claim(request_a, key, &digest(0x55)).await.unwrap();
    assert_eq!(
        first,
        ClaimResult::Claimed {
            digest: digest(0x55)
        }
    );

    // Identical triple replays the stored binding.
    let replay = repo.claim(request_a, key, &digest(0x55)).await.unwrap();
    assert_eq!(
        replay,
        ClaimResult::Replayed {
            digest: digest(0x55)
        }
    );

    // Same request, same key, different digest: typed mismatch.
    let mismatch = repo.claim(request_a, key, &digest(0x66)).await.unwrap_err();
    match mismatch {
        ClaimError::DigestMismatch {
            existing_digest,
            attempted_digest,
            ..
        } => {
            assert_eq!(existing_digest, digest(0x55));
            assert_eq!(attempted_digest, digest(0x66));
        }
        other => panic!("expected DigestMismatch, got {other:?}"),
    }

    // A DIFFERENT request claims the same key literal independently.
    let other = repo.claim(request_b, key, &digest(0x66)).await.unwrap();
    assert_eq!(
        other,
        ClaimResult::Claimed {
            digest: digest(0x66)
        }
    );
    disposable.drop_database().await;
}

/// `cleanup_failed` is a COMPLETED disposition: valid primary work whose
/// cleanup failed replays as completed (escalation material), never as an
/// in-doubt operation. Identical completion replay is also idempotent.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn cleanup_failed_completion_replays_as_completed_not_in_doubt() {
    let disposable = disposable_repo().await;
    let repo = &disposable.repo;
    let request_id = Uuid::now_v7();
    let stage_id = Uuid::now_v7();

    repo.insert_dispatched(request_id, "test", 2, stage_id, &[digest(0x77)])
        .await
        .unwrap();
    let outputs = [OperationOutput {
        name: "test-report.v2".to_owned(),
        digest: digest(0x88),
    }];
    let complete = || {
        repo.complete_operation(
            request_id,
            "test",
            2,
            "pass",
            CompletionDisposition::CleanupFailed,
            &outputs,
            &[],
        )
    };
    complete().await.unwrap();
    // Replaying the identical completion is idempotent, not an error.
    complete().await.unwrap();

    let replay = repo
        .insert_dispatched(request_id, "test", 2, Uuid::now_v7(), &[digest(0x77)])
        .await
        .unwrap();
    match replay {
        DispatchState::AlreadyCompleted(completed) => {
            assert_eq!(completed.disposition, CompletionDisposition::CleanupFailed);
            assert_eq!(completed.verdict, "pass");
        }
        other => panic!("cleanup_failed must replay as completed, got {other:?}"),
    }
    disposable.drop_database().await;
}

/// The writer role can insert and select but has no UPDATE/DELETE grant on
/// `execution_claims`: immutability is enforced by the database itself,
/// not just by repository discipline.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn the_writer_role_cannot_rewrite_or_delete_claims() {
    let disposable = disposable_repo().await;
    let request_id = Uuid::now_v7();
    disposable
        .repo
        .claim(request_id, "request:result-tree:v1", &digest(0x99))
        .await
        .unwrap();

    let update = sqlx::query("UPDATE execution_claims SET digest = $1")
        .bind(digest(0xcc))
        .execute(&disposable.writer)
        .await;
    assert!(update.is_err(), "UPDATE on execution_claims must be denied");
    let delete = sqlx::raw_sql("DELETE FROM execution_claims")
        .execute(&disposable.writer)
        .await;
    assert!(delete.is_err(), "DELETE on execution_claims must be denied");
    disposable.drop_database().await;
}

/// SALSA-2-13 (ticket N9.4): the final completed operation is anchored on
/// the exact `(request_id, result_tree_digest)` pair — never "latest by
/// recency". Zero matches and multiple matches both fail closed.
#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (MAMBO_TEST_*_DATABASE_URL)"]
async fn the_final_operation_lookup_is_digest_anchored_and_unique() {
    let disposable = disposable_repo().await;
    let repo = &disposable.repo;
    let request_id = Uuid::now_v7();
    let tree = digest(0x41);

    // No completed operation claims the digest yet: fail closed.
    let missing = repo
        .completed_operation_for_output_digest(request_id, &tree)
        .await;
    assert!(missing.is_err(), "zero matches must refuse: {missing:?}");

    // One earlier operation with a *different* output digest is never
    // selected, no matter how recent it is.
    repo.insert_dispatched(request_id, "code", 1, Uuid::now_v7(), &[digest(0x01)])
        .await
        .unwrap();
    repo.complete_operation(
        request_id,
        "code",
        1,
        "report",
        CompletionDisposition::Completed,
        &[OperationOutput {
            name: "patch.v1".to_owned(),
            digest: digest(0x42),
        }],
        &[],
    )
    .await
    .unwrap();
    repo.insert_dispatched(request_id, "test", 1, Uuid::now_v7(), &[digest(0x02)])
        .await
        .unwrap();
    repo.complete_operation(
        request_id,
        "test",
        1,
        "pass",
        CompletionDisposition::Completed,
        &[OperationOutput {
            name: "result-tree.v1".to_owned(),
            digest: tree.clone(),
        }],
        &[],
    )
    .await
    .unwrap();

    let found = repo
        .completed_operation_for_output_digest(request_id, &tree)
        .await
        .unwrap();
    assert_eq!(found.stage_name, "test");
    assert_eq!(found.attempt, 1);
    assert_eq!(found.input_digest_set, vec![digest(0x02)]);
    assert_eq!(found.operation.verdict, "pass");

    // Another request claiming the same digest never leaks across the
    // request boundary.
    let other_request = Uuid::now_v7();
    let cross = repo
        .completed_operation_for_output_digest(other_request, &tree)
        .await;
    assert!(cross.is_err(), "requests are isolated: {cross:?}");

    // A second completed operation of the same request carrying the same
    // digest makes the lookup ambiguous: fail closed, never pick one.
    repo.insert_dispatched(request_id, "test", 2, Uuid::now_v7(), &[digest(0x03)])
        .await
        .unwrap();
    repo.complete_operation(
        request_id,
        "test",
        2,
        "pass",
        CompletionDisposition::Completed,
        &[OperationOutput {
            name: "result-tree.v1".to_owned(),
            digest: tree.clone(),
        }],
        &[],
    )
    .await
    .unwrap();
    let ambiguous = repo
        .completed_operation_for_output_digest(request_id, &tree)
        .await;
    assert!(ambiguous.is_err(), "two matches must refuse: {ambiguous:?}");

    disposable.drop_database().await;
}
