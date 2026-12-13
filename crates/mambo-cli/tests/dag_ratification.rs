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
//! - AC3: the first `--reject` records the rejection and enqueues exactly
//!   one rework run whose request carries the operator note (asserted
//!   against the run-state row); the second rejection escalates instead of
//!   looping;
//! - AC4: an undeclared approver and a declared-but-ungranted approver are
//!   both refused fail-closed, by name, with nothing written;
//! - AC5: `mambo program show` renders the parked DAG (tickets, deps,
//!   tiers, budget allocations, P0 coverage) from durable records alone.
//!
//! MAMBO-3-48 extends the same harness with a temporary local publication
//! target (a bare repository seeded with one `main` commit, named by
//! `MAMBO_LOCAL_PUBLISH_REPO`): ratification publishes the ratified ticket
//! files into `docs/tickets/<program-id>/` in a factory-authored commit
//! whose digests match the ratified artifact; `mambo program publish`
//! re-drives an interrupted publication onto the identical commit; and a
//! missing publication target refuses ratification before any write.

use std::collections::BTreeMap;
use std::process::{Command, Output};

use artifact_store::{ArtifactStore, Provenance as ArtifactProvenance};
use chrono::Utc;
use contracts::program_dag::{DagEdge, DagTicket, PROGRAM_DAG_SCHEMA_VERSION, ProgramDagManifest};
use contracts::{
    EVIDENCE_SCHEMA_VERSION, Economics, EscalationRecord, EvidenceConsumptionV2, EvidenceEnvelope,
    EvidenceOutcome, OutcomeStatus, PROGRAM_EVIDENCE_SCHEMA_VERSION, PolicyRecord,
    ProgramEvidenceEnvelope, ProgramStageName, ProgramStageRecord, Provenance, RiskTier, StageKind,
    StageName, StageRecord, StageVerdict, VerdictKind,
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
    include_str!("../../run-state/migrations/0001_run_state.sql"),
];

struct Scratch {
    database: String,
    writer_url: String,
    /// The MAMBO-3-48 local publication target: a temporary bare
    /// repository seeded with one `main` commit, exactly the ADR-0010
    /// local path an operator points `MAMBO_LOCAL_PUBLISH_REPO` at.
    publish_root: std::path::PathBuf,
    publish_repo: std::path::PathBuf,
    publish_base: String,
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
    let publish_root = workdir("publish");
    let (publish_repo, publish_base) = seeded_publish_target(&publish_root);
    Scratch {
        database,
        writer_url,
        publish_root,
        publish_repo,
        publish_base,
    }
}

/// A unique scratch directory under Cargo's integration-test tmp root.
fn workdir(label: &str) -> std::path::PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "dag_{label}_{}_{}",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    std::fs::create_dir_all(&dir).expect("scratch directory");
    dir
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "seed")
        .env("GIT_AUTHOR_EMAIL", "seed@example.invalid")
        .env("GIT_COMMITTER_NAME", "seed")
        .env("GIT_COMMITTER_EMAIL", "seed@example.invalid")
        .output()
        .expect("spawn git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Reads `<rev>` out of the bare publication target.
fn target_git(scratch: &Scratch, args: &[&str]) -> String {
    let repository = scratch.publish_repo.to_str().expect("utf-8 target path");
    let mut full = vec!["--git-dir", repository];
    full.extend_from_slice(args);
    git(&scratch.publish_repo, &full)
}

/// Seeds the bare local publication target with a `main` commit and
/// returns `(bare path, base sha)`.
fn seeded_publish_target(root: &std::path::Path) -> (std::path::PathBuf, String) {
    let bare = root.join("publish.git");
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).expect("seed directory");
    git(root, &["init", "-q", "--bare", bare.to_str().unwrap()]);
    git(&seed, &["init", "-q", "--initial-branch=main"]);
    std::fs::write(seed.join("README.md"), "# operator repository\n").expect("seed file");
    git(&seed, &["add", "-A"]);
    git(&seed, &["commit", "-q", "-m", "seed"]);
    git(
        &seed,
        &["push", "-q", bare.to_str().unwrap(), "HEAD:refs/heads/main"],
    );
    git(
        root,
        &[
            "--git-dir",
            bare.to_str().unwrap(),
            "symbolic-ref",
            "HEAD",
            "refs/heads/main",
        ],
    );
    let base = git(&seed, &["rev-parse", "HEAD"]);
    (bare, base)
}

async fn drop_scratch(scratch: &Scratch) {
    std::fs::remove_dir_all(&scratch.publish_root).ok();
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
    Command::new(env!("CARGO_BIN_EXE_mambo"))
        .args(args)
        .env("FACTORY_WRITER_DATABASE_URL", &scratch.writer_url)
        // MAMBO-3-48: ratification publishes, so every invocation carries
        // the temporary local publication target.
        .env("MAMBO_LOCAL_PUBLISH_REPO", &scratch.publish_repo)
        .output()
        .expect("spawn mambo")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr_of(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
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
    park_program(
        pool,
        "# PRD: fixture widget\n\n- P0: The factory persists durable evidence.\n",
        |ticket| format!("# {} {}\n\nFixture ticket body.\n", ticket.id, ticket.title),
        parked_terminal,
    )
    .await
}

/// The same durable Gate P history, but the decomposition terminal
/// ESCALATED at the critique gate — nothing parked, no DAG to ratify.
async fn escalated_fixture_program(pool: &PgPool) -> Parked {
    park_program(
        pool,
        "# PRD: fixture widget\n\n- P0: The factory persists durable evidence.\n",
        |ticket| format!("# {} {}\n\nFixture ticket body.\n", ticket.id, ticket.title),
        escalated_terminal,
    )
    .await
}

/// A decomposition terminal that escalated at the critique gate after the
/// bounded revise loop plateaued — the fixture for the escalation-resolve
/// rework path.
fn escalated_terminal(tree_ref: &str) -> EvidenceEnvelope {
    let mut terminal = parked_terminal(tree_ref);
    terminal.outcome = EvidenceOutcome {
        status: OutcomeStatus::Escalated,
        acceptance_basis: None,
        measures: None,
        escalation: Some(EscalationRecord {
            gate: "critique".to_owned(),
            iterations: 4,
            defects: vec!["formal models prove invariants by construction".to_owned()],
        }),
    };
    terminal
}

/// The same parked chain, but the ratified requirements document names
/// invariants and every ticket stamps the ones it upholds (MAMBO-3-66).
async fn park_stamped_program(pool: &PgPool) -> Parked {
    park_program(
        pool,
        STAMPED_PRD,
        |ticket| {
            let stamp = if ticket.id == "MAMBO-839-003" {
                "INV-2"
            } else {
                "INV-1"
            };
            format!(
                "# {} {}\n\nInvariants:\n- {stamp}\n\nFixture ticket body.\n",
                ticket.id, ticket.title
            )
        },
        parked_terminal,
    )
    .await
}

/// A ratified requirements document naming two invariants whose `(from:)`
/// references resolve to its own P0 line (MAMBO-3-62 shape).
const STAMPED_PRD: &str = "# PRD: fixture widget\n\n\
     - P0: The factory persists durable evidence.\n\n\
     Named invariants:\n\
     - INV-1: Evidence is never dropped. (from: P0: The factory persists durable evidence.)\n\
     - INV-2: The plan is never ratified unseen. \
     (from: P0: The factory persists durable evidence.)\n";

async fn park_program(
    pool: &PgPool,
    prd: &str,
    ticket_body: impl Fn(&DagTicket) -> String,
    terminal: impl Fn(&str) -> EvidenceEnvelope,
) -> Parked {
    let artifacts = ArtifactStore::new(pool.clone());
    let prd_ref = artifacts
        .put(prd.as_bytes(), "text/markdown", ArtifactProvenance::Factory)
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
        let body = ticket_body(ticket);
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
        .append(&serde_json::to_vec(&terminal(&tree_ref)).expect("terminal serializes"))
        .await
        .expect("decomposition terminal appends");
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

    // First rejection: recorded, and exactly one rework run enqueued for
    // the run-state engine, carrying the note and the recovered PRD digest.
    let output = mambo(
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
        output.status.success(),
        "reject dag failed: {}",
        stderr_of(&output)
    );
    let stdout = stdout_of(&output);
    assert!(
        stdout.contains("--decomposition-retry-1 dispatched to the run-state engine"),
        "{stdout}"
    );
    let rework = run_state::RunStateStore::Postgres(pool.clone())
        .find(&format!("{PROGRAM_ID}--decomposition-retry-1"))
        .await
        .expect("run-state read")
        .expect("the rework run is keyed for exactly one retry");
    assert_eq!(
        rework.workflow,
        run_state::WorkflowKind::ProgramDecomposition,
        "the rework run re-enters at the decomposition stage"
    );
    let dispatched = rework.payload;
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
    // looping (nothing may dispatch).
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
// A critique-gate decomposition escalation parks no DAG: rejecting it via
// `mambo escalation resolve` dispatches the same one bounded rework run a
// Gate D rejection would, with the disposition threaded as the note; an
// accept has nothing to resume and fails closed; and a crash between the
// resolution append and the enqueue is recoverable by re-running the
// identical resolve.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn rejected_decomposition_escalation_dispatches_the_bounded_rework() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    let escalated = escalated_fixture_program(&pool).await;

    let disposition_path = std::env::temp_dir().join(format!(
        "mambo-decomp-disposition-{}-{}.md",
        std::process::id(),
        Uuid::now_v7().simple()
    ));
    let disposition =
        "# Disposition\n\nModel the violating inputs; prove the behavior rejects them.\n";
    std::fs::write(&disposition_path, disposition).expect("disposition file");
    let records_before = evidence_record_count(&pool).await;

    // Accept has nothing to resume: refused fail-closed, nothing written.
    let accepted = mambo(
        &scratch,
        &[
            "escalation",
            "resolve",
            PROGRAM_ID,
            "--decision",
            "accept",
            "--approver",
            APPROVER,
            "--disposition-file",
            disposition_path.to_str().unwrap(),
            "--summary",
            "the generated models are acceptable as-is",
        ],
    );
    assert!(
        !accepted.status.success(),
        "accepting an escalated decomposition terminal must fail closed"
    );
    assert!(
        stderr_of(&accepted).contains("nothing to resume"),
        "{}",
        stderr_of(&accepted)
    );
    assert_eq!(evidence_record_count(&pool).await, records_before);

    // Reject records the resolution and dispatches the one bounded rework.
    let reject_args = [
        "escalation",
        "resolve",
        PROGRAM_ID,
        "--decision",
        "reject",
        "--approver",
        APPROVER,
        "--disposition-file",
        disposition_path.to_str().unwrap(),
        "--summary",
        "the formal models prove their invariants by construction",
    ];
    let output = mambo(&scratch, &reject_args);
    assert!(
        output.status.success(),
        "reject resolve failed: {}",
        stderr_of(&output)
    );
    let stdout = stdout_of(&output);
    assert!(
        stdout.contains("--decomposition-retry-1"),
        "the rework dispatch is named: {stdout}"
    );
    assert_eq!(evidence_record_count(&pool).await, records_before + 1);
    let rework_key = format!("{PROGRAM_ID}--decomposition-retry-1");
    let rework = run_state::RunStateStore::Postgres(pool.clone())
        .find(&rework_key)
        .await
        .expect("run-state read")
        .expect("the rework run is enqueued");
    assert_eq!(
        rework.workflow,
        run_state::WorkflowKind::ProgramDecomposition
    );
    assert_eq!(
        rework.payload["request"]["rejection_note"],
        json!(disposition),
        "the disposition rides the rework request as the rejection note"
    );
    assert_eq!(
        rework.payload["request"]["prd_ref"],
        json!(escalated.prd_ref)
    );
    assert_eq!(
        rework.payload["request"]["target_refs"],
        json!([TARGET_REF])
    );
    assert_eq!(
        rework.payload["request"]["request"]["id"],
        json!(PROGRAM_ID),
        "the dispatch starts from the recovered program envelope"
    );

    // Crash-window recovery: the resolution was appended but the enqueue
    // died. Re-running the identical resolve re-dispatches idempotently
    // and appends no further evidence.
    sqlx::query("DELETE FROM run_state WHERE run_key = $1")
        .bind(&rework_key)
        .execute(&pool)
        .await
        .expect("simulate the lost enqueue");
    let rerun = mambo(&scratch, &reject_args);
    assert!(
        rerun.status.success(),
        "crash-window re-run failed: {}",
        stderr_of(&rerun)
    );
    assert!(
        stdout_of(&rerun).contains("--decomposition-retry-1"),
        "{}",
        stdout_of(&rerun)
    );
    assert_eq!(evidence_record_count(&pool).await, records_before + 1);
    assert!(
        run_state::RunStateStore::Postgres(pool.clone())
            .find(&rework_key)
            .await
            .expect("run-state read")
            .is_some(),
        "the rework run is re-enqueued"
    );

    // The rework run escalates again: the one bounded run is spent. A
    // further reject still records its accountable resolution (the
    // escalation closes) but dispatches nothing, and says so.
    EvidenceStore::new(pool.clone())
        .append(
            &serde_json::to_vec(&escalated_terminal(&escalated.tree_ref))
                .expect("terminal serializes"),
        )
        .await
        .expect("second escalation appends");
    let exhausted = mambo(&scratch, &reject_args);
    assert!(
        exhausted.status.success(),
        "rework-exhausted reject failed: {}",
        stderr_of(&exhausted)
    );
    let stdout = stdout_of(&exhausted);
    assert!(
        stdout.contains("already spent") && stdout.contains("resubmit the program"),
        "{stdout}"
    );
    assert_eq!(evidence_record_count(&pool).await, records_before + 3);

    std::fs::remove_file(&disposition_path).ok();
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
        stdout.contains("awaiting plan review (Gate D)"),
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
    // MAMBO-3-66 AC3 (review surface): a program whose requirements
    // document names no invariants renders the stated skip and claims no
    // coverage.
    assert!(
        stdout.contains("invariant coverage:")
            && stdout.contains("(not applicable: the requirements document declares no"),
        "an unstamped program states the skip: {stdout}"
    );
    assert_eq!(
        detail["invariant_coverage"]["status"],
        json!("not_applicable")
    );

    pool.close().await;
    drop_scratch(&scratch).await;
}

/// MAMBO-3-66 AC1 (review surface, live): a parked plan whose tickets
/// stamp the requirements document's named invariants renders the
/// coverage map — invariant id to the tickets upholding it — in both the
/// human and the machine output of `mambo program show`, read back
/// through the digest-verifying artifact store.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn program_show_renders_the_invariant_coverage_map() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    park_stamped_program(&pool).await;

    let output = mambo(&scratch, &["program", "show", PROGRAM_ID]);
    assert!(
        output.status.success(),
        "program show failed: {}",
        stderr_of(&output)
    );
    let stdout = stdout_of(&output);
    for needle in [
        "invariant coverage:",
        "INV-1 -> MAMBO-839-001, MAMBO-839-002",
        "INV-2 -> MAMBO-839-003",
    ] {
        assert!(stdout.contains(needle), "missing {needle:?} in:\n{stdout}");
    }

    let json_output = mambo(&scratch, &["program", "show", PROGRAM_ID, "--json"]);
    assert!(json_output.status.success(), "{}", stderr_of(&json_output));
    let detail: Value = serde_json::from_slice(&json_output.stdout).expect("show emits JSON");
    assert_eq!(
        detail["invariant_coverage"],
        json!({
            "status": "mapped",
            "entries": [
                {"id": "INV-1", "tickets": ["MAMBO-839-001", "MAMBO-839-002"]},
                {"id": "INV-2", "tickets": ["MAMBO-839-003"]},
            ],
            "unknown": [],
        })
    );

    pool.close().await;
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// MAMBO-3-48 AC1: ratification publishes the ratified ticket files into
// docs/tickets/<program-id>/ of the local publication target, in a
// factory-authored commit whose file digests match the ratified artifact.
// ---------------------------------------------------------------------

/// The ratified ticket bytes the fixture corpus pins, keyed by the file
/// name they publish under.
fn fixture_ticket_digests() -> BTreeMap<String, String> {
    fixture_manifest()
        .tickets
        .iter()
        .map(|ticket| {
            let body = format!("# {} {}\n\nFixture ticket body.\n", ticket.id, ticket.title);
            let name = ticket.path.rsplit('/').next().expect("ticket file name");
            (name.to_owned(), artifact_store::digest(body.as_bytes()))
        })
        .collect()
}

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn ratification_publishes_ratified_tickets_with_matching_digests() {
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
    let published_dir = format!("docs/tickets/{PROGRAM_ID}");
    assert!(
        stdout.contains("published 3 ticket(s)") && stdout.contains(&published_dir),
        "ratification reports the publication: {stdout}"
    );

    // The publication branch exists on the operator's target, parented on
    // their own base, leaving `main` untouched.
    let branch = format!("mambo/{PROGRAM_ID}");
    let head = target_git(&scratch, &["rev-parse", &format!("refs/heads/{branch}")]);
    assert_eq!(
        target_git(&scratch, &["rev-parse", "refs/heads/main"]),
        scratch.publish_base,
        "the operator's main is never touched"
    );
    assert_eq!(
        target_git(
            &scratch,
            &["rev-list", &format!("{}..{head}", scratch.publish_base)]
        ),
        head,
        "exactly one publication commit on top of the base"
    );

    // Factory authorship (ADR-0010 local target identity).
    let identity = target_git(
        &scratch,
        &["show", "-s", "--format=%an%n%ae%n%cn%n%ce", &head],
    );
    assert_eq!(
        identity.lines().collect::<Vec<_>>(),
        vec![
            "mambo-factory",
            "mambo-factory@localhost",
            "mambo-factory",
            "mambo-factory@localhost"
        ],
        "the publication commit is factory-authored"
    );
    let message = target_git(&scratch, &["show", "-s", "--format=%B", &head]);
    assert!(
        message.contains(&format!("MAMBO program publication {PROGRAM_ID}"))
            && message.contains(&format!("ratified-tree {}", parked.tree_ref)),
        "the commit pins the ratified tree: {message}"
    );

    // AC1: every ticket appears under docs/tickets/<program-id>/ and its
    // published bytes hash to the ratified artifact digest.
    let listing = target_git(&scratch, &["ls-tree", "-r", "--name-only", &head]);
    let published: Vec<&str> = listing
        .lines()
        .filter(|path| path.starts_with(&format!("{published_dir}/")))
        .collect();
    let expected = fixture_ticket_digests();
    assert_eq!(published.len(), expected.len(), "{listing}");
    let artifacts = ArtifactStore::new(pool.clone());
    for (name, ratified_digest) in &expected {
        let path = format!("{published_dir}/{name}");
        assert!(published.contains(&path.as_str()), "{listing}");
        let blob = target_git(&scratch, &["cat-file", "blob", &format!("{head}:{path}")]);
        // `target_git` trims the trailing newline the ticket body ends on.
        let bytes = format!("{blob}\n").into_bytes();
        assert_eq!(
            &artifact_store::digest(&bytes),
            ratified_digest,
            "published {path} equals the ratified artifact byte for byte"
        );
        assert!(
            artifacts
                .get(ratified_digest)
                .await
                .expect("ratified ticket reads")
                .is_some_and(|artifact| artifact.content == bytes),
            "the ratified artifact store holds exactly the published bytes"
        );
    }

    // The publication is evidence-linked to the program chain.
    let records = EvidenceStore::new(pool.clone())
        .get_by_request_id(PROGRAM_ID)
        .await
        .expect("chain reads");
    let measures: Vec<String> = records
        .iter()
        .filter_map(|record| {
            serde_json::from_slice::<Value>(&record.envelope)
                .ok()?
                .get("outcome")?
                .get("measures")?
                .as_array()
                .map(|measures| {
                    measures
                        .iter()
                        .filter_map(|measure| measure.as_str().map(str::to_owned))
                        .collect::<Vec<_>>()
                })
        })
        .flatten()
        .collect();
    assert!(
        measures.contains(&format!("program-publication commit {head}")),
        "the chain records the publication commit: {measures:?}"
    );
    assert!(
        measures.contains(&format!("program-publication branch {branch}")),
        "{measures:?}"
    );
    assert!(
        measures.contains(&format!(
            "program-publication ratified-tree {}",
            parked.tree_ref
        )),
        "{measures:?}"
    );
    for (name, ratified_digest) in &expected {
        assert!(
            measures.contains(&format!(
                "program-publication file {published_dir}/{name} {ratified_digest}"
            )),
            "every published file is narrated with its digest: {measures:?}"
        );
    }

    pool.close().await;
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// MAMBO-3-48 AC3: re-driving publication after a simulated partial
// publish converges on the identical commit, never a duplicate.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn publication_replay_converges_on_the_identical_commit() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    park_fixture_program(&pool).await;

    let ratify = mambo(
        &scratch,
        &["approve", "dag", PROGRAM_ID, "--approver", APPROVER],
    );
    assert!(
        ratify.status.success(),
        "approve dag failed: {}",
        stderr_of(&ratify)
    );
    let branch = format!("mambo/{PROGRAM_ID}");
    let head = target_git(&scratch, &["rev-parse", &format!("refs/heads/{branch}")]);
    let records_after_ratification = evidence_record_count(&pool).await;

    // The crash window before the ref update: the publication was derived
    // but never landed. Re-driving rebuilds it from durable state alone.
    target_git(
        &scratch,
        &["update-ref", "-d", &format!("refs/heads/{branch}")],
    );
    let replay = mambo(&scratch, &["program", "publish", PROGRAM_ID]);
    assert!(
        replay.status.success(),
        "program publish failed: {}",
        stderr_of(&replay)
    );
    assert_eq!(
        target_git(&scratch, &["rev-parse", &format!("refs/heads/{branch}")]),
        head,
        "the re-driven publication is the identical commit"
    );
    assert!(
        stdout_of(&replay).contains("already on the chain"),
        "the narration is already durable: {}",
        stdout_of(&replay)
    );

    // The crash window after the ref update: the branch is adopted, not
    // duplicated, and nothing new is narrated.
    let again = mambo(&scratch, &["program", "publish", PROGRAM_ID]);
    assert!(again.status.success(), "{}", stderr_of(&again));
    assert_eq!(
        target_git(&scratch, &["rev-parse", &format!("refs/heads/{branch}")]),
        head
    );
    assert_eq!(
        target_git(
            &scratch,
            &["rev-list", &format!("{}..{head}", scratch.publish_base)]
        ),
        head,
        "never a duplicate publication commit"
    );
    assert_eq!(
        evidence_record_count(&pool).await,
        records_after_ratification,
        "a converged replay appends no second publication record"
    );

    pool.close().await;
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// MAMBO-3-48: ratification publishes, so a missing publication target
// refuses the whole command before anything is reserved.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn ratification_without_a_publication_target_refuses_closed() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    park_fixture_program(&pool).await;
    let records_before = evidence_record_count(&pool).await;

    let output = Command::new(env!("CARGO_BIN_EXE_mambo"))
        .args(["approve", "dag", PROGRAM_ID, "--approver", APPROVER])
        .env("FACTORY_WRITER_DATABASE_URL", &scratch.writer_url)
        .env_remove("MAMBO_LOCAL_PUBLISH_REPO")
        .output()
        .expect("spawn mambo");
    assert!(
        !output.status.success(),
        "ratification without a publication target must refuse"
    );
    assert!(
        stderr_of(&output).contains("MAMBO_LOCAL_PUBLISH_REPO"),
        "the refusal names the missing target: {}",
        stderr_of(&output)
    );
    assert_eq!(
        sqlx::query("SELECT count(*) FROM approvals")
            .fetch_one(&pool)
            .await
            .expect("approvals count")
            .get::<i64, _>(0),
        0,
        "nothing is reserved"
    );
    assert_eq!(
        evidence_record_count(&pool).await,
        records_before,
        "nothing is written"
    );

    pool.close().await;
    drop_scratch(&scratch).await;
}

// ---------------------------------------------------------------------
// MAMBO-3-48 AC2: a mutated artifact byte between ratification and
// publish is refused fail closed, with nothing published.
// ---------------------------------------------------------------------

#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn a_mutated_ticket_artifact_refuses_the_publication_fail_closed() {
    let scratch = provision().await;
    let pool = fresh_pool(&scratch).await;
    park_fixture_program(&pool).await;

    let ratify = mambo(
        &scratch,
        &["approve", "dag", PROGRAM_ID, "--approver", APPROVER],
    );
    assert!(
        ratify.status.success(),
        "approve dag failed: {}",
        stderr_of(&ratify)
    );
    let branch = format!("mambo/{PROGRAM_ID}");
    // The crash window before the ref update: the publication has not
    // landed yet, so the replay is what must refuse.
    target_git(
        &scratch,
        &["update-ref", "-d", &format!("refs/heads/{branch}")],
    );

    // Mutate one ratified ticket's stored bytes under its pinned digest —
    // the tamper AC2 names. Only the owning role can do this; the factory
    // writer holds no UPDATE grant at all.
    let ticket_digest = fixture_ticket_digests()
        .remove("MAMBO-839-002.md")
        .expect("fixture ticket digest");
    let owner = PgPool::connect(&guarded_url(
        "MAMBO_TEST_MIGRATE_DATABASE_URL",
        &scratch.database,
    ))
    .await
    .expect("owner pool");
    sqlx::query("UPDATE artifacts SET content = $1 WHERE digest = $2")
        .bind(b"# MAMBO-839-002 Writer wiring\n\nTampered body.\n".to_vec())
        .bind(&ticket_digest)
        .execute(&owner)
        .await
        .expect("tamper the stored ticket");
    owner.close().await;

    let publish = mambo(&scratch, &["program", "publish", PROGRAM_ID]);
    assert!(
        !publish.status.success(),
        "mutated ratified bytes must never publish: {}",
        stdout_of(&publish)
    );
    assert!(
        stderr_of(&publish).contains("program publish failed"),
        "the refusal is explicit: {}",
        stderr_of(&publish)
    );
    let refs = target_git(&scratch, &["for-each-ref", "--format=%(refname)"]);
    assert_eq!(
        refs, "refs/heads/main",
        "fail closed: no publication branch exists"
    );

    pool.close().await;
    drop_scratch(&scratch).await;
}
