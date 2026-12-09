//! MAMBO-3-47: Gate D human half against a disposable scratch database
//! (the `MAMBO_TEST_*_DATABASE_URL` convention — no test here ever touches
//! a database named `factory`).
//!
//! The harness persists a parked Gate D chain through the real durable
//! seams — `ArtifactStore::put` for the PRD, program envelope, tickets,
//! DAG manifest, and `decomposition-tree.v1` index; `EvidenceStore::append`
//! for the Gate P history and the parked decomposition terminal — then
//! drives the real `mambo` binary (a fresh process per invocation, i.e. a
//! restart by construction):
//!
//! - AC1: `mambo approve dag` reserves and consumes a digest-bound `dag`
//!   approval observable in the approvals ledger and on the evidence chain;
//! - AC2: the ratification writes the `program-authority.v1` record, and
//!   `resolve_plan_approval_on_chain` auto-grants a T0 member's plan
//!   approval from it without further operator action while a T2 member
//!   still requires a human;
//! - AC3: the first `--reject` records the rejection and dispatches exactly
//!   one rework run whose request carries the operator note (asserted
//!   against a stub ingress); the second rejection escalates instead of
//!   looping;
//! - AC4: an undeclared approver and a declared-but-ungranted approver are
//!   both refused fail-closed, by name, with nothing written;
//! - AC5: `mambo program show` renders the parked DAG (tickets, deps,
//!   tiers, budget allocations, P0 coverage) from durable records alone.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::process::{Command, Output};

use artifact_store::{ArtifactStore, Provenance as ArtifactProvenance};
use chrono::Utc;
use contracts::program_dag::{DagEdge, DagTicket, PROGRAM_DAG_SCHEMA_VERSION, ProgramDagManifest};
use contracts::{
    EVIDENCE_SCHEMA_VERSION, Economics, EvidenceConsumptionV2, EvidenceEnvelope, EvidenceOutcome,
    OutcomeStatus, PROGRAM_EVIDENCE_SCHEMA_VERSION, PolicyRecord, ProgramEvidenceEnvelope,
    ProgramStageName, ProgramStageRecord, Provenance, RiskTier, StageKind, StageName, StageRecord,
    StageVerdict, VerdictKind,
};
use evidence::EvidenceStore;
use orchestration::decomposition::{
    DAG_MANIFEST_PATH, DECOMPOSITION_TREE_SCHEMA_VERSION, DecompositionTreeIndex,
};
use orchestration::program_authority::{PlanApprovalResolution, resolve_plan_approval_on_chain};
use serde_json::{Value, json};
use sqlx::{Connection, PgConnection, PgPool, Row};
use uuid::Uuid;

const PROGRAM_ID: &str = "01900000-0000-7000-8000-000000000347";
const APPROVER: &str = "operator/mario-guerra";
/// An unreachable ingress for flows that must never dispatch.
const DEAD_INGRESS: &str = "http://127.0.0.1:9";

// ---------------------------------------------------------------------
// Scratch-database harness (after crates/mambo-cli/tests/closure_flow.rs).
// ---------------------------------------------------------------------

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

fn scratch_database_name() -> String {
    format!(
        "mambo_dag_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    )
}

/// Every migration Gate D touches: the evidence chain, the approvals
/// ledger, and the CAS artifact store.
const MIGRATIONS: &[&str] = &[
    include_str!("../../evidence/migrations/0001_evidence_store.sql"),
    include_str!("../../approvals/migrations/0001_approvals.sql"),
    include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
    include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
];

struct Scratch {
    database: String,
    writer_url: String,
}

async fn provision() -> Scratch {
    let database = scratch_database_name();
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("CREATE DATABASE {database} OWNER factory_migrate"))
        .execute(&mut admin)
        .await
        .expect("provision: create scratch database");
    admin.close().await.expect("close admin connection");
    let migrate = PgPool::connect(&guarded_url("MAMBO_TEST_MIGRATE_DATABASE_URL", &database))
        .await
        .expect("migrate pool");
    for sql in MIGRATIONS {
        sqlx::raw_sql(sql)
            .execute(&migrate)
            .await
            .expect("migrate: apply migration");
    }
    migrate.close().await;
    let writer_url = guarded_url("MAMBO_TEST_WRITER_DATABASE_URL", &database);
    Scratch {
        database,
        writer_url,
    }
}

async fn drop_scratch(scratch: &Scratch) {
    let mut admin =
        PgConnection::connect(&guarded_url("MAMBO_TEST_ADMIN_DATABASE_URL", "postgres"))
            .await
            .expect("admin connection");
    sqlx::raw_sql(&format!("DROP DATABASE {} WITH (FORCE)", scratch.database))
        .execute(&mut admin)
        .await
        .expect("cleanup: drop scratch database");
    admin.close().await.expect("close admin connection");
}

async fn fresh_pool(scratch: &Scratch) -> PgPool {
    PgPool::connect(&scratch.writer_url)
        .await
        .expect("fresh writer pool")
}

/// Spawns the real `mambo` binary — a fresh process, i.e. a restart.
fn mambo(scratch: &Scratch, args: &[&str]) -> Output {
    mambo_with_ingress(scratch, args, DEAD_INGRESS)
}

fn mambo_with_ingress(scratch: &Scratch, args: &[&str], ingress_url: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mambo"))
        .args(args)
        .env("FACTORY_WRITER_DATABASE_URL", &scratch.writer_url)
        .env("MAMBO_RESTATE_INGRESS_URL", ingress_url)
        .output()
        .expect("spawn mambo")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// A one-shot stub ingress: accepts a single HTTP request, captures its
/// request line and body, and replies 200. Returns the captured request
/// through the join handle.
fn one_shot_ingress() -> (String, std::thread::JoinHandle<(String, String)>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind stub ingress");
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept rework dispatch");
        let mut collected = Vec::new();
        let mut buffer = [0u8; 8192];
        // Read headers.
        let header_end = loop {
            if let Some(position) = collected
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
            {
                break position + 4;
            }
            match stream.read(&mut buffer) {
                Ok(0) => break collected.len(),
                Ok(read) => collected.extend_from_slice(&buffer[..read]),
                Err(_) => break collected.len(),
            }
        };
        let headers = String::from_utf8_lossy(&collected[..header_end]).into_owned();
        let request_line = headers.lines().next().unwrap_or_default().to_owned();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())?
            })
            .unwrap_or(0);
        while collected.len() < header_end + content_length {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => collected.extend_from_slice(&buffer[..read]),
                Err(_) => break,
            }
        }
        let body = String::from_utf8_lossy(&collected[header_end..]).into_owned();
        let response = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                        content-length: 2\r\n\r\n{}";
        stream.write_all(response.as_bytes()).ok();
        (request_line, body)
    });
    (url, handle)
}

// ---------------------------------------------------------------------
// Fixture: a parked Gate D chain built through the real durable seams.
// ---------------------------------------------------------------------

const TARGET_REF: &str = "fixture/repo@0123456789abcdef0123456789abcdef01234567";

fn provenance(workflow_version: &str) -> Provenance {
    Provenance {
        workflow_version: workflow_version.to_owned(),
        policy_version: "policy.v1".to_owned(),
        skill_versions: None,
        context_sources: None,
        target_refs: Some(vec![TARGET_REF.to_owned()]),
    }
}

fn economics() -> Economics {
    Economics {
        model_cost_usd: 0.25,
        imputed_cost_usd: None,
        execution_seconds: None,
        human_review_seconds: None,
        budget_utilization: 0.01,
    }
}

fn policy_record() -> PolicyRecord {
    PolicyRecord {
        risk_tier: RiskTier::T1,
        tier_raised: None,
        decisions: Vec::new(),
        exceptions: None,
    }
}

fn program_envelope_json() -> Value {
    json!({
        "schema_version": "program-request.v0",
        "id": PROGRAM_ID,
        "created_at": "2026-12-02T12:00:00Z",
        "type": "program",
        "requester": {"principal": "operator", "kind": "human"},
        "purpose": "Decompose the ratified PRD",
        "targets": [{"repo": "fixture/repo", "ref": "HEAD", "paths": ["docs/epics/epic.md"]}],
        "outcome": "A decomposition artifact tree",
        "risk": {"tier": "T1", "reversibility": "reversible"},
        "authority": {"max_credential_ttl_seconds": 300},
        "budgets": {"wall_time_seconds": 3600, "cost_usd": 40.0},
        "execution_profile": {"plane_requirements": ["linux-container"]},
        "rollout_profile": "plan-only"
    })
}

fn fixture_manifest() -> ProgramDagManifest {
    let mut p0_coverage = BTreeMap::new();
    p0_coverage.insert(
        "P0: The factory persists durable evidence.".to_owned(),
        vec!["MAMBO-839-001".to_owned(), "MAMBO-839-002".to_owned()],
    );
    p0_coverage.insert(
        "P0: Operators ratify the ticket DAG.".to_owned(),
        vec!["MAMBO-839-003".to_owned()],
    );
    ProgramDagManifest {
        schema_version: PROGRAM_DAG_SCHEMA_VERSION.to_owned(),
        ticket_namespace: "MAMBO-839".to_owned(),
        tickets: vec![
            DagTicket {
                id: "MAMBO-839-001".to_owned(),
                path: "tickets/MAMBO-839-001.md".to_owned(),
                title: "Schema plumbing".to_owned(),
                risk_tier: RiskTier::T0,
                budget_usd: 4.0,
            },
            DagTicket {
                id: "MAMBO-839-002".to_owned(),
                path: "tickets/MAMBO-839-002.md".to_owned(),
                title: "Writer wiring".to_owned(),
                risk_tier: RiskTier::T1,
                budget_usd: 6.0,
            },
            DagTicket {
                id: "MAMBO-839-003".to_owned(),
                path: "tickets/MAMBO-839-003.md".to_owned(),
                title: "Operator cutover".to_owned(),
                risk_tier: RiskTier::T2,
                budget_usd: 10.0,
            },
        ],
        edges: vec![
            DagEdge {
                from: "MAMBO-839-002".to_owned(),
                to: "MAMBO-839-001".to_owned(),
            },
            DagEdge {
                from: "MAMBO-839-003".to_owned(),
                to: "MAMBO-839-002".to_owned(),
            },
        ],
        p0_coverage,
    }
}

fn intake_classify_stage(program_ref: &str) -> ProgramStageRecord {
    let at = Utc::now();
    ProgramStageRecord {
        stage_id: Uuid::now_v7(),
        name: ProgramStageName::IntakeClassify,
        kind: StageKind::Deterministic,
        verdict_kind: VerdictKind::ReportOnly,
        verdict: StageVerdict::Report,
        defects: None,
        started_at: at,
        ended_at: at,
        attempts: 1,
        format_repairs: None,
        execution_plane: None,
        artifacts: Some(vec![program_ref.to_owned()]),
        pre_invocation_failure: None,
        model_invocations: None,
    }
}

fn tickets_stage(tree_ref: &str) -> StageRecord {
    let at = Utc::now();
    StageRecord {
        stage_id: Uuid::now_v7(),
        name: StageName::Tickets,
        kind: StageKind::Probabilistic,
        verdict_kind: VerdictKind::PassFail,
        verdict: StageVerdict::Pass,
        defects: None,
        started_at: at,
        ended_at: at,
        attempts: 1,
        format_repairs: None,
        execution_plane: None,
        artifacts: Some(vec![tree_ref.to_owned()]),
        pre_invocation_failure: None,
        model_invocations: Some(vec![contracts::ModelInvocation {
            provider: "fixture".to_owned(),
            model: "scripted".to_owned(),
            input_tokens: 10,
            cached_input_tokens: None,
            output_tokens: 10,
            cost_usd: Some(0.25),
            accounting: contracts::Accounting::GatewayMetered,
            imputation_method: None,
        }]),
    }
}

/// The Gate P history record: the program envelope's durable submission
/// copy on its intake-classify stage, plus the consumed `prd` approval.
fn gate_p_record(program_ref: &str, prd_ref: &str) -> ProgramEvidenceEnvelope {
    ProgramEvidenceEnvelope {
        schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: Uuid::parse_str(PROGRAM_ID).unwrap(),
        provenance: provenance("program-prd.v1"),
        stages: vec![intake_classify_stage(program_ref)],
        compensations: None,
        checks: None,
        policy: policy_record(),
        economics: economics(),
        approvals: None,
        consumptions: Some(vec![EvidenceConsumptionV2 {
            approval_id: Uuid::now_v7(),
            gate: "prd".to_owned(),
            approved_digest: prd_ref.to_owned(),
            consumer_key: format!("program:{PROGRAM_ID}:prd-ratification"),
            consumed_at: Utc::now(),
        }]),
        decisions: None,
        release: None,
        outcome: EvidenceOutcome {
            status: OutcomeStatus::Pending,
            acceptance_basis: None,
            measures: None,
            escalation: None,
        },
    }
}

/// The parked decomposition terminal: a passing tickets stage whose first
/// artifact is the validated `decomposition-tree.v1` index digest.
fn parked_terminal(tree_ref: &str) -> EvidenceEnvelope {
    EvidenceEnvelope {
        schema_version: EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: Uuid::parse_str(PROGRAM_ID).unwrap(),
        provenance: provenance("program-decomposition.v1"),
        stages: vec![tickets_stage(tree_ref)],
        compensations: None,
        checks: None,
        policy: policy_record(),
        economics: economics(),
        decisions: None,
        release: None,
        outcome: EvidenceOutcome {
            status: OutcomeStatus::Pending,
            acceptance_basis: None,
            measures: None,
            escalation: None,
        },
    }
}

struct Parked {
    prd_ref: String,
    tree_ref: String,
}

/// Persists the whole parked Gate D chain through the real stores: PRD,
/// program envelope, tickets, manifest, and tree index into CAS; the Gate
/// P history and the parked decomposition terminal onto the evidence
/// chain.
async fn park_fixture_program(pool: &PgPool) -> Parked {
    let artifacts = ArtifactStore::new(pool.clone());
    let prd_ref = artifacts
        .put(
            b"# PRD: fixture widget\n\n- P0: The factory persists durable evidence.\n",
            "text/markdown",
            ArtifactProvenance::Factory,
        )
        .await
        .expect("ratified PRD persists");
    let program_ref = artifacts
        .put(
            serde_json::to_vec(&program_envelope_json())
                .expect("program envelope serializes")
                .as_slice(),
            "application/json",
            ArtifactProvenance::Factory,
        )
        .await
        .expect("program envelope persists");
    let manifest = fixture_manifest();
    let mut files = BTreeMap::new();
    for ticket in &manifest.tickets {
        let body = format!("# {} {}\n\nFixture ticket body.\n", ticket.id, ticket.title);
        let ticket_ref = artifacts
            .put(
                body.as_bytes(),
                "text/markdown",
                ArtifactProvenance::Factory,
            )
            .await
            .expect("ticket persists");
        files.insert(ticket.path.clone(), ticket_ref);
    }
    let manifest_ref = artifacts
        .put(
            serde_json::to_vec(&manifest)
                .expect("manifest serializes")
                .as_slice(),
            "application/json",
            ArtifactProvenance::Factory,
        )
        .await
        .expect("manifest persists");
    files.insert(DAG_MANIFEST_PATH.to_owned(), manifest_ref);
    let index = DecompositionTreeIndex {
        schema_version: DECOMPOSITION_TREE_SCHEMA_VERSION.to_owned(),
        files,
    };
    let tree_ref = artifacts
        .put(
            serde_json::to_vec(&index)
                .expect("tree index serializes")
                .as_slice(),
            "application/json",
            ArtifactProvenance::Factory,
        )
        .await
        .expect("tree index persists");

    let evidence = EvidenceStore::new(pool.clone());
    evidence
        .append(
            &serde_json::to_vec(&gate_p_record(&program_ref, &prd_ref))
                .expect("gate p record serializes"),
        )
        .await
        .expect("gate p history appends");
    evidence
        .append(&serde_json::to_vec(&parked_terminal(&tree_ref)).expect("terminal serializes"))
        .await
        .expect("parked terminal appends");
    Parked { prd_ref, tree_ref }
}

/// Appends another parked decomposition terminal — the rework run's result
/// — so a second ratification decision becomes eligible.
async fn park_rework_terminal(pool: &PgPool, tree_ref: &str) {
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&parked_terminal(tree_ref)).expect("terminal serializes"))
        .await
        .expect("rework terminal appends");
}

async fn evidence_record_count(pool: &PgPool) -> i64 {
    sqlx::query("SELECT count(*) FROM evidence_records")
        .fetch_one(pool)
        .await
        .expect("evidence count")
        .get::<i64, _>(0)
}

// ---------------------------------------------------------------------
// AC1 + AC2: ratification reserves, consumes, and fans out authority.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn ratification_reserves_consumes_and_records_program_authority() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let parked = park_fixture_program(&pool).await;

    let output = mambo(
        &scratch,
        &["approve", "dag", PROGRAM_ID, "--approver", APPROVER],
    );
    assert!(
        output.status.success(),
        "approve dag failed: {}",
        stderr_of(&output)
    );
    let stdout = stdout_of(&output);
    assert!(
        stdout.contains(&format!("dag digest: {}", parked.tree_ref)),
        "the located digest is the tree-index digest: {stdout}"
    );
    assert!(stdout.contains("ratified dag"), "{stdout}");

    // AC1: the approvals ledger row is digest-bound, gate `dag`, consumed.
    let row =
        sqlx::query("SELECT gate, approved_digest, approver, state, consumer_key FROM approvals")
            .fetch_one(&pool)
            .await
            .expect("one approvals row");
    assert_eq!(row.get::<String, _>("gate"), "dag");
    assert_eq!(row.get::<String, _>("approved_digest"), parked.tree_ref);
    assert_eq!(row.get::<String, _>("approver"), APPROVER);
    assert_eq!(row.get::<String, _>("state"), "consumed");
    assert_eq!(
        row.get::<Option<String>, _>("consumer_key").as_deref(),
        Some(format!("program:{PROGRAM_ID}:dag-ratification").as_str())
    );

    // AC1: the grant, consumption narration, and authority records are on
    // the chain; AC2: the authority artifact enumerates members and tiers.
    let evidence = EvidenceStore::new(pool.clone());
    let artifacts = ArtifactStore::new(pool.clone());
    let authority =
        orchestration::program_authority::load_chain_authority(&evidence, &artifacts, PROGRAM_ID)
            .await
            .expect("authority loads")
            .expect("authority is recorded");
    assert_eq!(authority.approver, APPROVER);
    assert_eq!(authority.approved_digest, parked.tree_ref);
    assert_eq!(authority.members.len(), 3);
    let tiers: Vec<(String, RiskTier)> = authority
        .members
        .iter()
        .map(|member| (member.id.clone(), member.risk_tier))
        .collect();
    assert_eq!(
        tiers,
        vec![
            ("MAMBO-839-001".to_owned(), RiskTier::T0),
            ("MAMBO-839-002".to_owned(), RiskTier::T1),
            ("MAMBO-839-003".to_owned(), RiskTier::T2),
        ]
    );

    // AC2: a T0 member's plan approval resolves from the ratification with
    // no further operator action; a T2 member still requires a human.
    let resolution =
        resolve_plan_approval_on_chain(&evidence, &artifacts, PROGRAM_ID, "MAMBO-839-001")
            .await
            .expect("T0 resolution");
    match resolution {
        PlanApprovalResolution::AutoGranted {
            member_tier,
            approver,
            approved_digest,
            ..
        } => {
            assert_eq!(member_tier, RiskTier::T0);
            assert_eq!(approver, APPROVER);
            assert_eq!(approved_digest, parked.tree_ref);
        }
        other => panic!("T0 member must auto-grant from the authority: {other:?}"),
    }
    let resolution =
        resolve_plan_approval_on_chain(&evidence, &artifacts, PROGRAM_ID, "MAMBO-839-003")
            .await
            .expect("T2 resolution");
    assert_eq!(
        resolution,
        PlanApprovalResolution::HumanRequired {
            member_tier: RiskTier::T2
        },
        "T2 members never auto-grant from the DAG ratification"
    );

    // Ratification is terminal: a second approve refuses fail-closed.
    let repeat = mambo(
        &scratch,
        &["approve", "dag", PROGRAM_ID, "--approver", APPROVER],
    );
    assert!(
        !repeat.status.success(),
        "a ratified program must not ratify again"
    );

    // AC5 coda: `program show` now reports the ratified state.
    let show = mambo(&scratch, &["program", "show", PROGRAM_ID, "--json"]);
    assert!(show.status.success(), "{}", stderr_of(&show));
    let detail: Value = serde_json::from_slice(&show.stdout).expect("show emits JSON");
    assert_eq!(detail["ratified"], json!(true));

    pool.close().await;
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// AC3: one noted rework run, then escalation.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn rejection_buys_one_noted_rework_run_then_escalates() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let parked = park_fixture_program(&pool).await;

    // std-only scratch note file (the ticket permits no new dependencies,
    // so no tempfile crate here).
    let note_path = std::env::temp_dir().join(format!(
        "mambo-dag-note-{}-{}.md",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    let note = "Split MAMBO-839-002 into schema and wiring tickets.";
    std::fs::write(&note_path, note).expect("note file");

    // First rejection: recorded, and exactly one rework run dispatched
    // carrying the note and the recovered PRD digest.
    let (ingress, capture) = one_shot_ingress();
    let output = mambo_with_ingress(
        &scratch,
        &[
            "approve",
            "dag",
            PROGRAM_ID,
            "--approver",
            APPROVER,
            "--reject",
            "--note-file",
            note_path.to_str().unwrap(),
        ],
        &ingress,
    );
    assert!(
        output.status.success(),
        "reject dag failed: {}",
        stderr_of(&output)
    );
    let stdout = stdout_of(&output);
    assert!(
        stdout.contains("--decomposition-retry-1 dispatched"),
        "{stdout}"
    );
    let (request_line, body) = capture.join().expect("dispatch captured");
    assert!(
        request_line.starts_with(&format!(
            "POST /ProgramDecompositionWorkflow/{PROGRAM_ID}--decomposition-retry-1/run/send"
        )),
        "the rework run is keyed for exactly one retry: {request_line}"
    );
    let dispatched: Value = serde_json::from_str(&body).expect("dispatch body is JSON");
    assert_eq!(
        dispatched["request"]["rejection_note"],
        json!(note),
        "the operator note rides the rework request into the tickets stage input"
    );
    assert_eq!(dispatched["request"]["prd_ref"], json!(parked.prd_ref));
    assert_eq!(dispatched["request"]["target_refs"], json!([TARGET_REF]));
    assert_eq!(
        dispatched["request"]["request"]["id"],
        json!(PROGRAM_ID),
        "the dispatch starts from the recovered program envelope"
    );

    // No approval was reserved by a rejection.
    let approvals_count = sqlx::query("SELECT count(*) FROM approvals")
        .fetch_one(&pool)
        .await
        .expect("approvals count")
        .get::<i64, _>(0);
    assert_eq!(approvals_count, 0, "rejection reserves nothing");

    // The rework run parks again; a second rejection escalates instead of
    // looping (no ingress is needed — nothing may dispatch).
    park_rework_terminal(&pool, &parked.tree_ref).await;
    let second = mambo(
        &scratch,
        &[
            "approve",
            "dag",
            PROGRAM_ID,
            "--approver",
            APPROVER,
            "--reject",
            "--note-file",
            note_path.to_str().unwrap(),
        ],
    );
    assert!(
        second.status.success(),
        "second rejection must record the escalation: {}",
        stderr_of(&second)
    );
    let stdout = stdout_of(&second);
    assert!(
        stdout.contains("escalated to the operator"),
        "the second rejection escalates, never loops: {stdout}"
    );
    assert!(stdout.contains("dag-ratification"), "{stdout}");

    std::fs::remove_file(&note_path).ok();
    pool.close().await;
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// AC4: fail-closed identity refusals, by name.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn undeclared_and_ungranted_approvers_are_refused_fail_closed() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    park_fixture_program(&pool).await;
    let records_before = evidence_record_count(&pool).await;

    // An undeclared principal is refused by the declaration rule.
    let output = mambo(
        &scratch,
        &[
            "approve",
            "dag",
            PROGRAM_ID,
            "--approver",
            "operator/nobody",
        ],
    );
    assert!(!output.status.success(), "undeclared approver must refuse");
    assert!(
        stderr_of(&output).contains("principal_not_declared"),
        "the refusal names the rule: {}",
        stderr_of(&output)
    );

    // A declared agent without the approve grant is refused by the grant
    // rule (config/identity.v1.toml declares agent/builder without it).
    let output = mambo(
        &scratch,
        &["approve", "dag", PROGRAM_ID, "--approver", "agent/builder"],
    );
    assert!(!output.status.success(), "ungranted approver must refuse");
    assert!(
        stderr_of(&output).contains("action_not_granted"),
        "the refusal names the rule: {}",
        stderr_of(&output)
    );

    // Fail-closed means nothing was written: no approvals row, no new
    // evidence record.
    let approvals_count = sqlx::query("SELECT count(*) FROM approvals")
        .fetch_one(&pool)
        .await
        .expect("approvals count")
        .get::<i64, _>(0);
    assert_eq!(approvals_count, 0);
    assert_eq!(evidence_record_count(&pool).await, records_before);

    pool.close().await;
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// AC5: `mambo program show` renders the parked DAG for review.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn program_show_renders_the_parked_dag() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let parked = park_fixture_program(&pool).await;

    let output = mambo(&scratch, &["program", "show", PROGRAM_ID]);
    assert!(
        output.status.success(),
        "program show failed: {}",
        stderr_of(&output)
    );
    let stdout = stdout_of(&output);
    for needle in [
        // Tickets with tiers, budget allocations, paths, titles.
        "MAMBO-839-001",
        "Schema plumbing",
        "T0",
        "$4.00",
        "MAMBO-839-002",
        "Writer wiring",
        "T1",
        "$6.00",
        "MAMBO-839-003",
        "Operator cutover",
        "T2",
        "$10.00",
        "tickets/MAMBO-839-003.md",
        // Dependency edges and P0 coverage.
        "MAMBO-839-002 -> MAMBO-839-001",
        "MAMBO-839-003 -> MAMBO-839-002",
        "P0: Operators ratify the ticket DAG.",
    ] {
        assert!(stdout.contains(needle), "missing {needle:?} in:\n{stdout}");
    }
    assert!(
        stdout.contains("awaiting Gate D ratification"),
        "an unratified program says so: {stdout}"
    );

    let json_output = mambo(&scratch, &["program", "show", PROGRAM_ID, "--json"]);
    assert!(json_output.status.success(), "{}", stderr_of(&json_output));
    let detail: Value = serde_json::from_slice(&json_output.stdout).expect("show emits JSON");
    assert_eq!(detail["program_id"], json!(PROGRAM_ID));
    assert_eq!(detail["tree_digest"], json!(parked.tree_ref));
    assert_eq!(detail["ratified"], json!(false));
    assert_eq!(
        detail["manifest"]["tickets"].as_array().map(Vec::len),
        Some(3)
    );

    pool.close().await;
    drop_scratch(&scratch).await;
}
