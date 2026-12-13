//! Database-gated tests for the MAMBO-6-01 planning-plane gateway tee:
//! the production `TranscribingGateway` wrapper writing every gateway
//! request/response pair a planning stage makes into the append-only
//! `stage_transcripts` table, keyed by `(request_id, stage_id)`, through
//! the same write path — and under the same redaction and byte budget —
//! as the SALSA-3-42 execution tee.
//!
//! `#[ignore]`d per the disposable-database convention (see
//! `transcript_postgres.rs`): each test provisions its own throwaway
//! database from `MAMBO_TEST_ADMIN_DATABASE_URL`, migrates through
//! `MAMBO_TEST_MIGRATE_DATABASE_URL`, writes through
//! `MAMBO_TEST_WRITER_DATABASE_URL`, then drops the database.

use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::{fs, process::Command};

use artifact_store::ArtifactStore;
use contracts::{Accounting, ModelInvocation, OutcomeStatus, RequestEnvelope, StageName};
use evidence::telemetry::{RequestId, RequestReference};
use orchestration::planning_transcripts::{PlanningTranscriptTee, TranscribingGateway};
use orchestration::workflow::{
    PlanningMachine, PlanningRequest, StageExecutionResponse, TrustedRuntimeConfig, execute_stage,
};
use serde_json::json;
use sqlx::postgres::PgConnectOptions;
use sqlx::{PgPool, Row};
use stage_runner::adapters::StageIdentityValues;
use stage_runner::testing::ScriptedGateway;
use stage_runner::transcript::{
    REDACTION_MASK, TRANSCRIPT_CAP_BYTES, TRUNCATION_MARKER, TranscriptRedactor,
};
use stage_runner::{GatewayInvoker as _, GatewayReply, InvocationFailure};
use tempfile::TempDir;
use uuid::Uuid;

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

/// The writer URL against the disposable database, in the connection-URL
/// form the production tee receives from the stage service.
fn writer_url(database: &str) -> String {
    let url = std::env::var("MAMBO_TEST_WRITER_DATABASE_URL")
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
        "mambo_planning_tee_{}_{}",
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
    // The planning run persists artifacts and the tee writes transcripts
    // into the same disposable database.
    for sql in [
        include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
        include_str!("../migrations/0003_stage_transcripts.sql"),
    ] {
        sqlx::raw_sql(sql).execute(&migrator).await.unwrap();
    }
    let writer = PgPool::connect_with(isolated_options(
        "MAMBO_TEST_WRITER_DATABASE_URL",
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

fn run_git<const N: usize>(path: &Path, args: [&str; N]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(args)
        .output()
        .expect("run git fixture command");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The planning fixture from `planning_workflow.rs`: a real pinned git
/// checkout plus a typed request envelope.
struct Fixture {
    checkouts: TempDir,
    pinned_sha: String,
}

impl Fixture {
    fn new() -> Self {
        let checkouts = tempfile::tempdir().expect("checkout root");
        let repo = checkouts.path().join("fixture");
        fs::create_dir_all(repo.join("src")).expect("source directory");
        fs::write(repo.join("src/lib.rs"), "pub fn fixture() {}\n").expect("source");
        run_git(&repo, ["init", "-q"]);
        run_git(&repo, ["config", "user.name", "Planning Fixture"]);
        run_git(
            &repo,
            ["config", "user.email", "planning-fixture@example.invalid"],
        );
        run_git(&repo, ["add", "."]);
        run_git(&repo, ["commit", "-qm", "fixture"]);
        let output = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["rev-parse", "HEAD"])
            .output()
            .expect("read fixture commit");
        assert!(output.status.success());
        let pinned_sha = String::from_utf8(output.stdout)
            .expect("git output utf8")
            .trim()
            .to_owned();
        Self {
            checkouts,
            pinned_sha,
        }
    }

    fn request(&self) -> PlanningRequest {
        let request: RequestEnvelope = serde_json::from_value(json!({
            "schema_version":"request-envelope.v0", "id":"01900000-0000-7000-8000-000000000611",
            "created_at":"2026-12-07T12:00:00Z", "type":"plan", "requester":{"principal":"operator","kind":"human"},
            "purpose":"Plan fixture", "targets":[{"repo":"fixture/repo","ref":"HEAD","paths":["src/lib.rs"]}],
            "outcome":"Planning package", "risk":{"tier":"T0","reversibility":"reversible"},
            "authority":{"max_credential_ttl_seconds":300}, "budgets":{"wall_time_seconds":3600,"cost_usd":20.0},
            "execution_profile":{"plane_requirements":["linux-container"]}, "rollout_profile":"plan-only"
        })).expect("typed request");
        PlanningRequest {
            request,
            target_refs: vec![format!("fixture/repo@{}", self.pinned_sha)],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
            operator_guidance: None,
        }
    }

    fn runtime(&self) -> TrustedRuntimeConfig {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        TrustedRuntimeConfig {
            checkout_root: self.checkouts.path().to_path_buf(),
            repository_root: root.clone(),
            contract_root: root.join("contracts/stages"),
            artifact_database_url: std::env::var("MAMBO_TEST_WRITER_DATABASE_URL")
                .unwrap_or_default(),
            local_publish_repository: None,
        }
    }
}

fn scripted(outputs: &[Result<&str, InvocationFailure>]) -> ScriptedGateway {
    // Successful replies carry a metered model invocation, as the landed
    // gateway's accounting does: the evidence envelope rejects a
    // probabilistic stage without one.
    let mut invocations = Vec::new();
    let responses = outputs
        .iter()
        .enumerate()
        .map(|(index, output)| match output {
            Ok(output) => {
                invocations.push(ModelInvocation {
                    provider: "scripted-provider".to_owned(),
                    model: format!("scripted-model-{index}"),
                    input_tokens: 100,
                    cached_input_tokens: Some(20),
                    output_tokens: 25,
                    cost_usd: Some(0.10),
                    accounting: Accounting::GatewayMetered,
                    imputation_method: None,
                });
                Ok(GatewayReply {
                    output: (*output).to_owned(),
                })
            }
            Err(error) => Err(error.clone()),
        })
        .collect();
    ScriptedGateway::new(responses).with_accounting(invocations)
}

fn identity(request_id: &str, stage_id: &str, stage_name: &str) -> StageIdentityValues {
    StageIdentityValues {
        request_id: request_id.to_owned(),
        stage_id: stage_id.to_owned(),
        stage_name: stage_name.to_owned(),
    }
}

fn tee(
    database_url: &str,
    identity: StageIdentityValues,
    secrets: Vec<String>,
) -> PlanningTranscriptTee {
    PlanningTranscriptTee::new(
        tokio::runtime::Handle::current(),
        database_url.to_owned(),
        identity,
        TranscriptRedactor::new(secrets),
    )
}

async fn rows(pool: &PgPool, request_id: &str, stage_id: &str) -> Vec<(i64, String)> {
    sqlx::query(
        "SELECT seq, content FROM stage_transcripts \
         WHERE request_id = $1 AND stage_id = $2 ORDER BY seq ASC",
    )
    .bind(request_id)
    .bind(stage_id)
    .fetch_all(pool)
    .await
    .expect("read transcript rows")
    .iter()
    .map(|row| (row.get::<i64, _>("seq"), row.get::<String, _>("content")))
    .collect()
}

/// AC1 — a planning run against the scripted/test gateway, driven stage
/// by stage exactly the way the stage service drives it (one tee-wrapped
/// invoker per stage), produces `stage_transcripts` rows for each invoked
/// planning stage keyed by `(request_id, stage_id)`: the labeled request
/// rows and the labeled response rows in monotonic `seq` order. A
/// stage that makes zero gateway calls (the deterministic ones) writes
/// zero rows, and the run's terminal envelope is unchanged by the tee.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the disposable-database MAMBO_TEST_*_DATABASE_URL environment"]
async fn planning_run_tees_each_stage_request_response_pair() {
    let db = disposable_db().await;
    let url = writer_url(&db.database);
    let store = ArtifactStore::new(db.writer.clone());
    let fixture = Fixture::new();
    let request = fixture.request();
    let request_id_string = request.request.id.to_string();
    let request_ref = RequestReference::new(
        RequestId::from_bytes(*request.request.id.as_bytes()).expect("UUIDv7 request id"),
        None,
    );
    // The happy-path script: product GO, architect REPORT, critique GO,
    // happy-gate GO, and a tickets decomposition conformant to the N7a
    // grammar for the fixture's derived parent ticket (`lib`, the target
    // path's file stem) so the stage passes planning-time validation.
    let tickets_output = "# lib: Decomposition\n\npreamble\n\n\
                          # lib-01: Member ticket\nbody\n\n```verdict\nREPORT\n```";
    let mut gateway = scripted(&[
        Ok("```verdict\nGO\n```"),
        Ok("```verdict\nREPORT\n```"),
        Ok("```verdict\nGO\n```"),
        Ok("```verdict\nGO\n```"),
        Ok(tickets_output),
    ]);

    let mut machine = PlanningMachine::new(request, &fixture.runtime()).expect("planning machine");
    let mut stage_ids: Vec<(StageName, String)> = Vec::new();
    while let Some(stage_request) = machine.stage_request() {
        // One tee-wrapped invoker per stage, as `landed_invoker_with_contract`
        // builds one `TranscribingGateway<LandedGatewayInvoker>` per stage.
        let stage_id = Uuid::now_v7().to_string();
        stage_ids.push((stage_request.name, stage_id.clone()));
        let mut teed = TranscribingGateway::new(
            gateway,
            tee(
                &url,
                identity(&request_id_string, &stage_id, stage_request.name.as_str()),
                Vec::new(),
            ),
        );
        let result = execute_stage(stage_request, &mut teed, None, None, &request_ref, &store)
            .await
            .expect("stage completes");
        gateway = teed.into_inner();
        machine
            .apply_response(StageExecutionResponse::Completed(result))
            .expect("machine accepts the stage result");
    }
    let envelope = machine.finish().expect("terminal envelope");
    assert_eq!(
        envelope.outcome.status,
        OutcomeStatus::Pending,
        "the tee never changes the run outcome"
    );

    let probabilistic = [
        StageName::Product,
        StageName::Architect,
        StageName::Critique,
        StageName::HappyGate,
        StageName::Tickets,
    ];
    for (name, stage_id) in &stage_ids {
        let rows = rows(&db.writer, &request_id_string, stage_id).await;
        if probabilistic.contains(name) {
            // A real staged prompt exceeds the tail's per-row chunk size,
            // so the request block may span several rows (the same
            // chunking the execution tee applies); the labeled request
            // head comes first and the labeled response follows it.
            assert_eq!(
                rows.iter().map(|(seq, _)| *seq).collect::<Vec<_>>(),
                (0..rows.len() as i64).collect::<Vec<_>>(),
                "{name:?}: monotonic seq from zero"
            );
            let label = name.as_str();
            assert!(
                rows[0]
                    .1
                    .starts_with(&format!("[{label} gateway request 1]\n")),
                "{name:?}: the first row is the labeled request head: {}",
                rows[0].1
            );
            let response_label = format!("[{label} gateway response 1]\n");
            let response_at = rows
                .iter()
                .position(|(_, content)| content.starts_with(&response_label))
                .unwrap_or_else(|| panic!("{name:?}: a labeled response row exists"));
            assert!(
                response_at > 0,
                "{name:?}: the response follows the request rows"
            );
            let response: String = rows[response_at..]
                .iter()
                .map(|(_, content)| content.as_str())
                .collect();
            assert!(
                response.contains("verdict"),
                "{name:?}: the response rows carry the gateway output"
            );
        } else {
            assert!(
                rows.is_empty(),
                "{name:?} makes no gateway call and writes zero rows"
            );
        }
    }
    // Keyed by (request_id, stage_id): exactly the five invoked planning
    // stages produced transcript keys, nothing else.
    let keys: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT stage_id) FROM stage_transcripts WHERE request_id = $1",
    )
    .bind(&request_id_string)
    .fetch_one(&db.writer)
    .await
    .expect("count transcript keys");
    assert_eq!(keys, 5);
    db.drop_database().await;
}

/// AC2 — the gateway tee gives a redactable and an over-budget payload
/// the same treatment the execution tee gives them: credential values are
/// masked before persistence, and the per-stage byte budget ends capture
/// with the one terminal truncation marker while later calls persist
/// nothing. A failed gateway call still records its request row and the
/// error detail its response row can carry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the disposable-database MAMBO_TEST_*_DATABASE_URL environment"]
async fn tee_applies_the_execution_redaction_and_byte_budget() {
    let db = disposable_db().await;
    let url = writer_url(&db.database);
    let request_id = Uuid::now_v7().to_string();

    // Redaction: the exact-value secret and a Bearer credential are
    // scrubbed from both directions before any row lands.
    let stage_id = Uuid::now_v7().to_string();
    let mut teed = TranscribingGateway::new(
        scripted(&[Ok("granted; Authorization: Bearer abc.123 accepted")]),
        tee(
            &url,
            identity(&request_id, &stage_id, "architect"),
            vec!["s3cr3t-provider-key".to_owned()],
        ),
    );
    teed.invoke("prompt holding s3cr3t-provider-key for the provider")
        .expect("scripted reply");
    let redacted = rows(&db.writer, &request_id, &stage_id).await;
    assert_eq!(redacted.len(), 2);
    assert!(
        redacted
            .iter()
            .all(|(_, content)| !content.contains("s3cr3t-provider-key")),
        "the secret value never reaches the table"
    );
    assert!(
        redacted[0].1.contains(REDACTION_MASK),
        "the request row shows the mask: {}",
        redacted[0].1
    );
    assert!(
        redacted[1].1.contains(&format!("Bearer {REDACTION_MASK}")),
        "the response row masks the Bearer credential: {}",
        redacted[1].1
    );

    // Byte budget: an over-budget response ends persistence with the one
    // terminal marker; the next call's rows are dropped, not written.
    let stage_id = Uuid::now_v7().to_string();
    let over_budget = "y".repeat(TRANSCRIPT_CAP_BYTES);
    let mut teed = TranscribingGateway::new(
        scripted(&[Ok(over_budget.as_str()), Ok("after the cap")]),
        tee(
            &url,
            identity(&request_id, &stage_id, "architect"),
            Vec::new(),
        ),
    );
    teed.invoke("first prompt").expect("scripted reply");
    teed.invoke("second prompt").expect("scripted reply");
    let capped = rows(&db.writer, &request_id, &stage_id).await;
    assert_eq!(
        capped.last().map(|(_, content)| content.as_str()),
        Some(TRUNCATION_MARKER),
        "the terminal truncation marker is the last persisted row"
    );
    assert!(
        capped
            .iter()
            .all(|(_, content)| !content.contains("after the cap")),
        "nothing persists past the cap"
    );

    // A failed gateway call still records its request row plus the error
    // detail the response row can carry.
    let stage_id = Uuid::now_v7().to_string();
    let mut teed = TranscribingGateway::new(
        scripted(&[Err(InvocationFailure::Transport(
            "provider unreachable".to_owned(),
        ))]),
        tee(
            &url,
            identity(&request_id, &stage_id, "critique"),
            Vec::new(),
        ),
    );
    let failure = teed.invoke("prompt").expect_err("scripted failure");
    assert_eq!(
        failure,
        InvocationFailure::Transport("provider unreachable".to_owned()),
        "the failure passes through the tee unchanged"
    );
    let failed = rows(&db.writer, &request_id, &stage_id).await;
    assert_eq!(failed.len(), 2);
    assert!(
        failed[0].1.starts_with("[critique gateway request 1]\n"),
        "{}",
        failed[0].1
    );
    assert!(
        failed[1].1.starts_with("[critique gateway failure 1]\n"),
        "{}",
        failed[1].1
    );
    assert!(
        failed[1].1.contains("provider unreachable"),
        "the error detail rides the response row: {}",
        failed[1].1
    );
    db.drop_database().await;
}

/// AC3 — transcript persistence failures never fail the stage: a sink
/// that cannot connect disables capture, and a mid-stage write failure
/// (INSERT revoked, the closed-pool class) degrades capture only — the
/// gateway reply is identical in every case.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the disposable-database MAMBO_TEST_*_DATABASE_URL environment"]
async fn transcript_write_failure_never_changes_the_gateway_reply() {
    // Unreachable database: capture is disabled, the reply is untouched.
    let request_id = Uuid::now_v7().to_string();
    let stage_id = Uuid::now_v7().to_string();
    let mut teed = TranscribingGateway::new(
        scripted(&[Ok("stage output")]),
        tee(
            "postgres://nobody:nothing@127.0.0.1:1/nowhere",
            identity(&request_id, &stage_id, "product"),
            Vec::new(),
        ),
    );
    assert_eq!(
        teed.invoke("prompt").expect("reply despite no capture"),
        GatewayReply {
            output: "stage output".to_owned()
        }
    );

    // Mid-stage write failure (the closed-pool class): the sink's
    // connection opens, every INSERT fails because the table is hidden,
    // the stage's gateway replies are identical and nothing persists.
    // (Hiding the table rather than revoking the INSERT grant keeps the
    // failure injection role-independent: the compose convention runs
    // every test URL as the superuser, which bypasses grants.)
    let db = disposable_db().await;
    let url = writer_url(&db.database);
    sqlx::raw_sql("ALTER TABLE stage_transcripts RENAME TO stage_transcripts_hidden")
        .execute(&db.migrator)
        .await
        .expect("hide the transcript table");
    let mut teed = TranscribingGateway::new(
        scripted(&[Ok("first"), Ok("second")]),
        tee(
            &url,
            identity(&request_id, &stage_id, "product"),
            Vec::new(),
        ),
    );
    assert_eq!(
        teed.invoke("one")
            .expect("reply despite failed write")
            .output,
        "first"
    );
    assert_eq!(
        teed.invoke("two")
            .expect("reply despite failed write")
            .output,
        "second"
    );
    sqlx::raw_sql("ALTER TABLE stage_transcripts_hidden RENAME TO stage_transcripts")
        .execute(&db.migrator)
        .await
        .expect("restore the transcript table");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM stage_transcripts")
        .fetch_one(&db.writer)
        .await
        .expect("count rows");
    assert_eq!(count, 0, "nothing was persisted");
    db.drop_database().await;
}
