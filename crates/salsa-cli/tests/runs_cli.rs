//! `salsa runs` CLI conformance (SALSA-3-17): offline argument/environment
//! behavior plus gated end-to-end output contracts against a disposable
//! scratch database (the `SALSA_TEST_*_DATABASE_URL` convention — no test
//! here ever touches a database named `factory`).

use std::process::{Command, Output};

use evidence::EvidenceStore;
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use uuid::Uuid;

fn salsa(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_salsa"));
    command.args(args);
    command
}

// ---------------------------------------------------------------------
// Offline conformance — no database required, never ignored.
// ---------------------------------------------------------------------

#[test]
fn invalid_queue_value_is_a_usage_error() {
    let output = salsa(&["runs", "--queue", "nonsense"])
        .output()
        .expect("spawn salsa");
    assert_eq!(output.status.code(), Some(2), "clap usage error exits 2");
    let stderr = String::from_utf8_lossy(&output.stderr);
    for valid in [
        "in-flight",
        "awaiting-ratification",
        "escalated",
        "terminal",
    ] {
        assert!(stderr.contains(valid), "usage must list {valid}: {stderr}");
    }
}

#[test]
fn missing_database_url_fails_closed() {
    let output = salsa(&["runs"])
        .env_remove("FACTORY_WRITER_DATABASE_URL")
        .output()
        .expect("spawn salsa");
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty(), "no stdout on failure");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "runs failed: FACTORY_WRITER_DATABASE_URL is not set\n"
    );
}

// ---------------------------------------------------------------------
// Disposable scratch-database harness (SALSA_TEST_*_DATABASE_URL
// convention, after crates/model-gateway/tests/ledger_postgres.rs).
// ---------------------------------------------------------------------

/// E3-06: fail closed on any `factory` target before any connection.
fn ensure_not_factory(database: &str, source: &str) -> Result<(), String> {
    if database.eq_ignore_ascii_case("factory") {
        Err(format!(
            "refusing to touch the `factory` database (named by {source}): \
             DB-backed tests must target a disposable scratch database"
        ))
    } else {
        Ok(())
    }
}

fn scratch_database_name() -> String {
    format!(
        "salsa_runs_cli_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

fn retarget(url: &str, source: &str, database: &str) -> Result<String, String> {
    ensure_not_factory(database, "the harness retarget name")?;
    let (prefix, tail) = url
        .rsplit_once('/')
        .ok_or_else(|| format!("{source} must hold a PostgreSQL URL with a database path"))?;
    let (dbname, query) = match tail.split_once('?') {
        Some((dbname, query)) => (dbname, Some(query)),
        None => (tail, None),
    };
    ensure_not_factory(dbname, source)?;
    Ok(match query {
        Some(query) => format!("{prefix}/{database}?{query}"),
        None => format!("{prefix}/{database}"),
    })
}

fn guarded_url(environment: &str, database: &str) -> String {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    match retarget(&url, environment, database) {
        Ok(url) => url,
        Err(message) => panic!("{message}"),
    }
}

#[test]
fn factory_database_is_rejected_before_any_connection() {
    assert!(ensure_not_factory("factory", "a test").is_err());
    assert!(ensure_not_factory("FACTORY", "a test").is_err());
    let url = "postgres://user:secret@localhost:5432/factory";
    let error = retarget(url, "SALSA_TEST_WRITER_DATABASE_URL", "postgres").unwrap_err();
    assert!(error.contains("factory"), "{error}");
    assert!(!error.contains("secret"), "credentials leaked: {error}");
    assert!(retarget("postgres://u:p@h:1/postgres", "a test", "factory").is_err());
}

/// Seeds a fixed two-run scenario and hands the test the writer URL the
/// spawned CLI should run against; drops the scratch database afterwards
/// and asserts zero residue.
async fn with_seeded_scratch_db(test: impl FnOnce(String) + Send + 'static) {
    let database = scratch_database_name();
    let mut admin =
        PgConnection::connect(&guarded_url("SALSA_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    let migrate_url = guarded_url("SALSA_TEST_MIGRATE_DATABASE_URL", &database);
    let writer_url = guarded_url("SALSA_TEST_WRITER_DATABASE_URL", &database);

    let outcome = tokio::task::spawn_blocking(move || {
        let runtime = tokio::runtime::Runtime::new().expect("seed runtime");
        runtime.block_on(async {
            let migrate = PgPool::connect(&migrate_url).await.expect("migrate pool");
            for sql in [
                include_str!("../../evidence/migrations/0001_evidence_store.sql"),
                include_str!("../../intake/migrations/0001_intake_records.sql"),
                include_str!("../../approvals/migrations/0001_approvals.sql"),
                include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
            ] {
                sqlx::raw_sql(sql)
                    .execute(&migrate)
                    .await
                    .expect("migrate: apply migration");
            }
            let writer = PgPool::connect(&writer_url).await.expect("writer pool");
            seed(&migrate, &writer).await;
            migrate.close().await;
            writer.close().await;
        });
        drop(runtime);
        test(writer_url);
    })
    .await;

    sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .execute(&mut admin)
        .await
        .unwrap_or_else(|error| panic!("cleanup: drop scratch database {database}: {error}"));
    let residue: i64 =
        sqlx::query_scalar("SELECT COUNT(*)::bigint FROM pg_database WHERE datname = $1")
            .bind(&database)
            .fetch_one(&mut admin)
            .await
            .expect("residue-check: query pg_database");
    assert_eq!(residue, 0, "scratch database {database} left behind");
    if let Err(error) = outcome {
        match error.try_into_panic() {
            Ok(payload) => std::panic::resume_unwind(payload),
            Err(error) => panic!("test task failed: {error}"),
        }
    }
}

const PLANNING_RUN: &str = "019b0000-0000-7000-8000-000000000001";
const CONVERGED_RUN: &str = "019b0000-0000-7000-8000-000000000002";
/// Fixed activity instants so the rendered timestamps are byte-stable.
const PLANNING_EPOCH: f64 = 1_766_992_800.0; // 2025-12-29T07:20:00Z
const CONVERGED_EPOCH: f64 = 1_766_992_812.245_123; // 2025-12-29T07:20:12.245123Z

async fn seed(migrate: &PgPool, writer: &PgPool) {
    // Newest activity first ⇒ the converged run lists before the planning run.
    sqlx::query(
        "INSERT INTO intake_records (request_id, ticket_digest, requester_principal, \
         submitted_at, risk_tier, target_refs, policy_rule, policy_decision, disposition, \
         admitted_at) VALUES ($1::uuid, $2, 'operator/mario', to_timestamp($3), 'T1', \
         '[]'::jsonb, 'risk-tiers.v0', 'auto-proceed', 'admitted', to_timestamp($3))",
    )
    .bind(PLANNING_RUN)
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind(PLANNING_EPOCH)
    .execute(migrate)
    .await
    .expect("seed: intake record");

    let envelope = serde_json::to_vec(&json!({
        "schema_version": "evidence-envelope.v0",
        "request_id": CONVERGED_RUN,
        "provenance": { "workflow_version": "test", "policy_version": "test" },
        "stages": [],
        "policy": { "risk_tier": "T2", "decisions": [] },
        "economics": { "model_cost_usd": 0.0, "budget_utilization": 0.0 },
        "outcome": { "status": "pending" },
    }))
    .expect("serializable fixture");
    let (seq, _hash) = EvidenceStore::new(writer.clone())
        .append(&envelope)
        .await
        .expect("seed: append envelope");
    sqlx::query("UPDATE evidence_records SET inserted_at = to_timestamp($1) WHERE seq = $2")
        .bind(CONVERGED_EPOCH)
        .bind(seq)
        .execute(migrate)
        .await
        .expect("seed: pin inserted_at");

    // One attribution row naming a stage no envelope carries: `runs show`
    // must surface it as an unattributed-stage-spend event, and `runs
    // spend` groups it under `unknown` (no declared_ticket_path column in
    // this schema generation).
    sqlx::query(
        "INSERT INTO model_gateway_attribution (request_id, stage_id, provider, model, \
         input_tokens, cached_input_tokens, output_tokens, cost_usd, accounting_class, \
         routing_table_version) \
         VALUES ($1, 'orphan-stage', 'test-provider', 'test-model', 100, NULL, 50, 0.75, \
         'gateway-metered', 'v0')",
    )
    .bind(CONVERGED_RUN)
    .execute(migrate)
    .await
    .expect("seed: attribution row");
}

fn run_against(writer_url: &str, args: &[&str]) -> Output {
    salsa(args)
        .env("FACTORY_WRITER_DATABASE_URL", writer_url)
        .output()
        .expect("spawn salsa")
}

// ---------------------------------------------------------------------
// Gated end-to-end conformance — disposable PostgreSQL required.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn runs_renders_plain_json_filtered_and_empty_outputs() {
    with_seeded_scratch_db(|writer_url| {
        // Plain: one key=value line per run, newest activity first.
        let output = run_against(&writer_url, &["runs"]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty(), "no stderr on success");
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(
            stdout,
            format!(
                "request_id={CONVERGED_RUN} workflow_type=plan ticket_path=unknown \
                 risk_tier=T2 queue=awaiting-ratification sub_status=converged \
                 first_activity_at=2025-12-29T07:20:12.245123Z \
                 last_activity_at=2025-12-29T07:20:12.245123Z evidence_record_count=1\n\
                 request_id={PLANNING_RUN} workflow_type=unknown ticket_path=unknown \
                 risk_tier=T1 queue=in-flight sub_status=planning \
                 first_activity_at=2025-12-29T07:20:00Z \
                 last_activity_at=2025-12-29T07:20:00Z evidence_record_count=0\n"
            )
        );

        // JSON: exactly one compact array line, one trailing newline, no
        // diagnostics on stdout, frozen key order.
        let output = run_against(&writer_url, &["runs", "--json"]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty(), "no stderr on success");
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(
            stdout,
            format!(
                "[{{\"request_id\":\"{CONVERGED_RUN}\",\"workflow_type\":\"plan\",\
                 \"ticket_path\":\"unknown\",\"risk_tier\":\"T2\",\
                 \"queue\":\"awaiting-ratification\",\"sub_status\":\"converged\",\
                 \"first_activity_at\":\"2025-12-29T07:20:12.245123Z\",\
                 \"last_activity_at\":\"2025-12-29T07:20:12.245123Z\",\
                 \"evidence_record_count\":1}},\
                 {{\"request_id\":\"{PLANNING_RUN}\",\"workflow_type\":\"unknown\",\
                 \"ticket_path\":\"unknown\",\"risk_tier\":\"T1\",\
                 \"queue\":\"in-flight\",\"sub_status\":\"planning\",\
                 \"first_activity_at\":\"2025-12-29T07:20:00Z\",\
                 \"last_activity_at\":\"2025-12-29T07:20:00Z\",\
                 \"evidence_record_count\":0}}]\n"
            )
        );

        // Queue filter: library order restricted to the queue.
        let output = run_against(&writer_url, &["runs", "--queue", "in-flight"]);
        assert_eq!(output.status.code(), Some(0));
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(stdout.lines().count(), 1);
        assert!(stdout.contains(PLANNING_RUN), "{stdout}");
        assert!(!stdout.contains(CONVERGED_RUN), "{stdout}");

        // Empty result: plain prints nothing, JSON prints the empty array;
        // both exit 0.
        let output = run_against(&writer_url, &["runs", "--queue", "terminal"]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stdout.is_empty());
        let output = run_against(&writer_url, &["runs", "--queue", "terminal", "--json"]);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(output.stdout, b"[]\n");
    })
    .await;
}

// ---------------------------------------------------------------------
// SALSA-3-18: `runs show` / `runs spend` offline conformance.
// ---------------------------------------------------------------------

#[test]
fn show_without_a_request_id_is_a_usage_error() {
    let output = salsa(&["runs", "show"]).output().expect("spawn salsa");
    assert_eq!(output.status.code(), Some(2), "clap usage error exits 2");
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr).to_lowercase();
    assert!(stderr.contains("request"), "{stderr}");
}

#[test]
fn show_with_an_invalid_uuid_is_a_usage_error() {
    let output = salsa(&["runs", "show", "not-a-uuid"])
        .output()
        .expect("spawn salsa");
    assert_eq!(output.status.code(), Some(2), "clap value error exits 2");
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr).to_lowercase();
    assert!(stderr.contains("invalid value"), "{stderr}");
}

#[test]
fn spend_rejects_the_parent_queue_flag() {
    // `--queue` belongs to the bare `runs` listing; subcommands must not
    // inherit it (frozen §8.1: args conflict with subcommands).
    let output = salsa(&["runs", "spend", "--queue", "in-flight"])
        .output()
        .expect("spawn salsa");
    assert_eq!(output.status.code(), Some(2), "clap usage error exits 2");
    assert!(output.stdout.is_empty());
}

#[test]
fn show_and_spend_fail_closed_without_a_database_url() {
    for args in [
        &["runs", "show", "019b0000-0000-7000-8000-000000000001"][..],
        &["runs", "spend"][..],
    ] {
        let output = salsa(args)
            .env_remove("FACTORY_WRITER_DATABASE_URL")
            .output()
            .expect("spawn salsa");
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        assert!(output.stdout.is_empty(), "no stdout on failure");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            "runs failed: FACTORY_WRITER_DATABASE_URL is not set\n"
        );
    }
}

#[test]
fn runs_help_lists_the_nested_subcommands_and_keeps_the_parent_flags() {
    let output = salsa(&["runs", "--help"]).output().expect("spawn salsa");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    for expected in ["show", "spend", "--queue", "--json"] {
        assert!(stdout.contains(expected), "help must list {expected}");
    }
}

#[test]
fn parent_queue_and_json_flags_still_parse_without_a_subcommand() {
    // Frozen 3-17 surface: flag parsing succeeds (the exit-1 environment
    // failure proves we reached the runs command, not a clap error).
    let output = salsa(&["runs", "--queue", "in-flight", "--json"])
        .env_remove("FACTORY_WRITER_DATABASE_URL")
        .output()
        .expect("spawn salsa");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "runs failed: FACTORY_WRITER_DATABASE_URL is not set\n"
    );
}

// ---------------------------------------------------------------------
// SALSA-3-18: gated end-to-end output contracts.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn show_renders_frozen_plain_and_json_outputs() {
    with_seeded_scratch_db(|writer_url| {
        let output = run_against(&writer_url, &["runs", "show", CONVERGED_RUN]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty(), "no stderr on success");
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(
            stdout,
            format!(
                "request_id={CONVERGED_RUN} workflow_type=plan ticket_path=unknown \
                 risk_tier=T2 queue=awaiting-ratification sub_status=converged \
                 first_activity_at=2025-12-29T07:20:12.245123Z \
                 last_activity_at=2025-12-29T07:20:12.245123Z evidence_record_count=1\n\
                 event=unattributed-stage-spend at=2025-12-29T07:20:12.245123Z \
                 spend_usd=0.75 input_tokens=100 cached_input_tokens=0 output_tokens=50 \
                 invocations=1 stage_id=orphan-stage\n\
                 total cost_usd=0.75 input_tokens=100 cached_input_tokens=0 \
                 output_tokens=50 invocations=1\n"
            )
        );

        let output = run_against(&writer_url, &["runs", "show", CONVERGED_RUN, "--json"]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty(), "no stderr on success");
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(
            stdout,
            format!(
                "{{\"summary\":{{\"request_id\":\"{CONVERGED_RUN}\",\
                 \"workflow_type\":\"plan\",\"ticket_path\":\"unknown\",\
                 \"risk_tier\":\"T2\",\"queue\":\"awaiting-ratification\",\
                 \"sub_status\":\"converged\",\
                 \"first_activity_at\":\"2025-12-29T07:20:12.245123Z\",\
                 \"last_activity_at\":\"2025-12-29T07:20:12.245123Z\",\
                 \"evidence_record_count\":1}},\
                 \"events\":[{{\"kind\":\"unattributed-stage-spend\",\
                 \"at\":\"2025-12-29T07:20:12.245123Z\",\
                 \"stage_id\":\"orphan-stage\",\
                 \"spend\":{{\"cost_usd\":0.75,\"input_tokens\":100,\
                 \"cached_input_tokens\":0,\"output_tokens\":50,\
                 \"invocations\":1}}}}],\
                 \"spend\":{{\"cost_usd\":0.75,\"input_tokens\":100,\
                 \"cached_input_tokens\":0,\"output_tokens\":50,\
                 \"invocations\":1}}}}\n"
            )
        );

        // Not in the run universe: exit 2, empty stdout, fixed stderr line.
        let missing = "019b0000-0000-7000-8000-00000000ffff";
        let output = run_against(&writer_url, &["runs", "show", missing]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!("runs failed: request not found: {missing}\n")
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL (SALSA_TEST_*_DATABASE_URL)"]
async fn spend_renders_frozen_plain_and_json_outputs() {
    with_seeded_scratch_db(|writer_url| {
        let output = run_against(&writer_url, &["runs", "spend"]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty(), "no stderr on success");
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(
            stdout,
            format!(
                "group cost_usd=0.75 input_tokens=100 cached_input_tokens=0 \
                 output_tokens=50 invocations=1 ticket=unknown\n  \
                 request cost_usd=0.75 input_tokens=100 cached_input_tokens=0 \
                 output_tokens=50 invocations=1 request_id={CONVERGED_RUN}\n\
                 total cost_usd=0.75 input_tokens=100 cached_input_tokens=0 \
                 output_tokens=50 invocations=1\n"
            )
        );

        let output = run_against(&writer_url, &["runs", "spend", "--json"]);
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty(), "no stderr on success");
        let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
        assert_eq!(
            stdout,
            format!(
                "{{\"groups\":[{{\"ticket_path\":\"unknown\",\
                 \"totals\":{{\"cost_usd\":0.75,\"input_tokens\":100,\
                 \"cached_input_tokens\":0,\"output_tokens\":50,\
                 \"invocations\":1}},\
                 \"requests\":[{{\"request_id\":\"{CONVERGED_RUN}\",\
                 \"totals\":{{\"cost_usd\":0.75,\"input_tokens\":100,\
                 \"cached_input_tokens\":0,\"output_tokens\":50,\
                 \"invocations\":1}}}}]}}],\
                 \"total\":{{\"cost_usd\":0.75,\"input_tokens\":100,\
                 \"cached_input_tokens\":0,\"output_tokens\":50,\
                 \"invocations\":1}}}}\n"
            )
        );
    })
    .await;
}
