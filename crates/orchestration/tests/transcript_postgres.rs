//! Database-gated tests for the SALSA-3-42 live transcript capture: the
//! production `PostgresTranscripts` store streaming redacted stdout
//! chunks from a real supervised workload into the append-only
//! `stage_transcripts` table — rows visible while the workload is still
//! running, ordered by `seq`, with write failures degrading silently.
//!
//! `#[ignore]`d per the disposable-database convention (see
//! `execution_state.rs`): each test provisions its own throwaway database
//! from `SALSA_TEST_ADMIN_DATABASE_URL`, migrates through
//! `SALSA_TEST_MIGRATE_DATABASE_URL`, writes through
//! `SALSA_TEST_WRITER_DATABASE_URL`, then drops the database.

use std::io::Cursor;
use std::str::FromStr;
use std::time::{Duration, Instant};

use orchestration::execution::transcripts::PostgresTranscripts;
use sqlx::postgres::PgConnectOptions;
use sqlx::{PgPool, Row};
use stage_runner::adapters::StageIdentityValues;
use stage_runner::execution::{DockerExecSupervisor, WorkloadSupervisor, WorkloadWait};
use stage_runner::transcript::{
    REDACTION_MASK, TranscriptRedactor, TranscriptTail, drain_with_tail,
};
use uuid::Uuid;

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

/// The writer URL against the disposable database, in the connection-URL
/// form the production store receives from the execution runtime.
fn writer_url(database: &str) -> String {
    let url = std::env::var("SALSA_TEST_WRITER_DATABASE_URL")
        .expect("explicit disposable test database URL");
    let (base, _) = url.rsplit_once('/').expect("URL has a database segment");
    format!("{base}/{database}")
}

struct Disposable {
    writer: PgPool,
    migrator: PgPool,
    maintenance: PgPool,
    database: String,
}

async fn disposable_db() -> Disposable {
    let database = format!(
        "salsa_transcript_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    );
    let maintenance = PgPool::connect_with(isolated_options(
        "SALSA_TEST_ADMIN_DATABASE_URL",
        "postgres",
    ))
    .await
    .unwrap();
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&maintenance)
        .await
        .unwrap();
    let migrator = PgPool::connect_with(isolated_options(
        "SALSA_TEST_MIGRATE_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../migrations/0003_stage_transcripts.sql"))
        .execute(&migrator)
        .await
        .unwrap();
    let writer = PgPool::connect_with(isolated_options(
        "SALSA_TEST_WRITER_DATABASE_URL",
        &database,
    ))
    .await
    .unwrap();
    Disposable {
        writer,
        migrator,
        maintenance,
        database,
    }
}

impl Disposable {
    async fn drop_database(self) {
        self.writer.close().await;
        self.migrator.close().await;
        sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", self.database))
            .execute(&self.maintenance)
            .await
            .unwrap();
        self.maintenance.close().await;
    }
}

fn identity() -> StageIdentityValues {
    StageIdentityValues {
        request_id: Uuid::now_v7().to_string(),
        stage_id: Uuid::now_v7().to_string(),
        stage_name: "code".to_owned(),
    }
}

/// AC1 end to end: a real supervised workload's stdout streams through
/// the shipping drain into `stage_transcripts` while the workload is
/// still running (observed strictly before `wait_until` returns), rows
/// ordered by a gapless `seq`, content redacted, raw bytes untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the disposable-database SALSA_TEST_*_DATABASE_URL environment"]
async fn transcript_rows_stream_while_the_workload_is_still_running() {
    let db = disposable_db().await;
    let identity = identity();
    let token = "s3cr3t-lease-token-value";

    let handle = tokio::runtime::Handle::current();
    let url = writer_url(&db.database);
    let poll_pool = db.writer.clone();
    let poll_request = identity.request_id.clone();
    let moved_identity = identity.clone();

    // The production call shape: everything below runs off the async
    // workers, exactly like the runner thread inside `block_in_place`.
    let (streamed_early, wait, raw) = tokio::task::spawn_blocking(move || {
        let mut store = PostgresTranscripts::new(handle.clone(), url);
        use stage_runner::transcript::TranscriptStore;
        let sink = store.open(&moved_identity).expect("sink opens");
        let tail = TranscriptTail::new(sink, TranscriptRedactor::new(vec![token.to_owned()]));

        // ≥ FLUSH_LINES lines immediately (forcing a flush), then a sleep
        // keeping the workload alive while we look for persisted rows.
        let script = format!(
            "i=0; while [ \"$i\" -lt 40 ]; do \
               echo \"line $i auth {token}\"; i=$((i+1)); done; sleep 4"
        );
        let argv = vec!["/bin/sh".to_owned(), "-c".to_owned(), script];
        let mut child = DockerExecSupervisor
            .start(&argv, Some(tail))
            .expect("workload starts");

        let mut streamed_early = 0_i64;
        let poll_deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < poll_deadline {
            let count: i64 = handle
                .block_on(
                    sqlx::query_scalar(
                        "SELECT count(*) FROM stage_transcripts WHERE request_id = $1",
                    )
                    .bind(&poll_request)
                    .fetch_one(&poll_pool),
                )
                .unwrap();
            if count > 0 {
                streamed_early = count;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }

        let wait = child
            .wait_until(Instant::now() + Duration::from_secs(30))
            .expect("workload waited");
        (streamed_early, wait, token.to_owned())
    })
    .await
    .unwrap();

    assert!(
        streamed_early > 0,
        "chunks must be visible while the workload is still running"
    );
    let WorkloadWait::Exited {
        success, stdout, ..
    } = wait
    else {
        panic!("workload must exit cleanly");
    };
    assert!(success);
    // The evidence path is byte-identical: raw, unredacted stdout.
    let stdout_text = String::from_utf8(stdout).unwrap();
    assert!(stdout_text.contains(&raw), "raw bytes keep the secret");
    assert!(stdout_text.contains("line 39"), "raw bytes are complete");

    // Persisted rows: gapless seq order, redacted content, full tail.
    let rows = sqlx::query(
        "SELECT seq, content FROM stage_transcripts \
         WHERE request_id = $1 AND stage_id = $2 ORDER BY seq",
    )
    .bind(&identity.request_id)
    .bind(&identity.stage_id)
    .fetch_all(&db.writer)
    .await
    .unwrap();
    assert!(!rows.is_empty());
    let mut joined = String::new();
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.get::<i64, _>("seq"), i64::try_from(index).unwrap());
        joined.push_str(row.get::<&str, _>("content"));
        joined.push('\n');
    }
    assert!(!joined.contains(&raw), "the secret never persists");
    assert!(joined.contains(REDACTION_MASK));
    assert!(joined.contains("line 0 auth"));
    assert!(joined.contains("line 39 auth"));

    // Append-only by grant: the writer role cannot delete or rewrite.
    for statement in [
        "DELETE FROM stage_transcripts",
        "UPDATE stage_transcripts SET content = 'rewritten'",
    ] {
        let error = sqlx::raw_sql(statement)
            .execute(&db.writer)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.contains("permission denied"), "{error}");
    }

    db.drop_database().await;
}

/// AC4 against the real store: with INSERT revoked, every chunk write
/// fails — the drain still returns the raw bytes unchanged, the
/// degradation latch carries the diagnostic, and zero rows persist.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the disposable-database SALSA_TEST_*_DATABASE_URL environment"]
async fn write_failures_degrade_silently_and_never_block_the_drain() {
    let db = disposable_db().await;
    sqlx::raw_sql("REVOKE INSERT ON stage_transcripts FROM factory_writer")
        .execute(&db.migrator)
        .await
        .unwrap();

    let identity = identity();
    let handle = tokio::runtime::Handle::current();
    let url = writer_url(&db.database);
    let moved_identity = identity.clone();
    let input: Vec<u8> = (0..64)
        .map(|n| format!("progress line {n}\n"))
        .collect::<String>()
        .into_bytes();
    let expected = input.clone();

    let (raw, degradation) = tokio::task::spawn_blocking(move || {
        let mut store = PostgresTranscripts::new(handle, url);
        use stage_runner::transcript::TranscriptStore;
        let sink = store.open(&moved_identity).expect("connect still succeeds");
        let tail = TranscriptTail::new(sink, TranscriptRedactor::new(Vec::new()));
        let degradation = tail.degradation();
        let raw = drain_with_tail(Cursor::new(input), Some(tail))
            .join()
            .expect("drain returns despite write failures");
        (raw, degradation)
    })
    .await
    .unwrap();

    assert_eq!(raw, expected, "the evidence path is byte-identical");
    let detail = degradation
        .lock()
        .unwrap()
        .clone()
        .expect("the degradation latch carries the first failure");
    assert!(detail.contains("write failed"), "{detail}");

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM stage_transcripts")
        .fetch_one(&db.migrator)
        .await
        .unwrap();
    assert_eq!(count, 0, "no partial rows persist");

    db.drop_database().await;
}

/// A store that cannot even connect opens no sink: capture degrades to
/// the pre-transcript behavior instead of failing the stage.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the disposable-database SALSA_TEST_*_DATABASE_URL environment"]
async fn unreachable_database_disables_capture_instead_of_failing() {
    let handle = tokio::runtime::Handle::current();
    let identity = identity();
    let sink = tokio::task::spawn_blocking(move || {
        let mut store = PostgresTranscripts::new(
            handle,
            // A port nothing listens on: connect fails fast.
            "postgresql://factory_writer:wrong@127.0.0.1:1/missing".to_owned(),
        );
        use stage_runner::transcript::TranscriptStore;
        store.open(&identity).is_some()
    })
    .await
    .unwrap();
    assert!(!sink, "no sink: the stage proceeds without capture");
}
