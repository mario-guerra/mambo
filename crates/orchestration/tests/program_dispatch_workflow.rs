//! SALSA-3-37 program-dispatch integration tests against a disposable
//! PostgreSQL store (the `MAMBO_TEST_*_DATABASE_URL` convention — no test
//! here ever touches a database named `factory`).
//!
//! These drive the real durable seams the dispatch reads and writes:
//! `ArtifactStore::put` for the program envelope, DAG manifest, tree index
//! and `program-authority.v1` record; `EvidenceStore::append` for the
//! program chain; and `program_dispatch::driver::program_dispatch_step`
//! for the derivation itself. Nothing here is mocked — the driver reads
//! back exactly what an operator's chain holds.
//!
//! The live unattended run (AC1) needs a running Restate deployment, model
//! gateway, and merge target; it is the operator's acceptance, not a
//! lane's. What is provable here — and is proven — is that every
//! derivation the live run would make comes from durable records alone:
//!
//! - AC2: the ready set is derived from evidence; two independent steps
//!   (separate processes, by construction of the derivation's purity)
//!   produce identical state; no dependent dispatches before its
//!   dependency carries a merge record;
//! - AC3: a T0 member auto-dispatches on the Gate D authority with no
//!   operator action in between;
//! - AC5: a member whose budget would breach the epic envelope parks the
//!   program with a narrated escalation *before* the dispatch;
//! - AC6: a narrated in-flight member suppresses every other dispatch, so
//!   at most one member execution is ever in flight;
//! - §2.6: `pause` holds the program before its next dispatch and `resume`
//!   releases it, both as evidence records.

use std::collections::BTreeMap;
use std::str::FromStr;
use std::time::{SystemTime, UNIX_EPOCH};

use artifact_store::{ArtifactStore, Provenance as ArtifactProvenance};
use chrono::Utc;
use contracts::program_dag::{DagEdge, DagTicket, PROGRAM_DAG_SCHEMA_VERSION, ProgramDagManifest};
use contracts::{
    Economics, EvidenceOutcome, OutcomeStatus, PROGRAM_EVIDENCE_SCHEMA_VERSION, PolicyRecord,
    ProgramEvidenceEnvelope, ProgramStageName, ProgramStageRecord, Provenance, RiskTier, StageKind,
    StageVerdict, VerdictKind,
};
use evidence::EvidenceStore;
use orchestration::decomposition::{
    DAG_MANIFEST_PATH, DECOMPOSITION_TREE_SCHEMA_VERSION, DecompositionTreeIndex,
};
use orchestration::program_authority::{ProgramAuthority, authority_measure};
use orchestration::program_dispatch::driver::{
    DispatchState, SessionGrantOutcome, program_dispatch_step, program_queue_view,
    record_amend_edge, record_control, record_session_grant,
};
use orchestration::program_dispatch::facts::assemble_program_dispatch_facts;
use orchestration::program_dispatch::feature_sessions::{
    EdgeAmendment, EdgeAmendmentAction, SessionCheckpoint, SessionClauseState,
    parse_session_checkpoint,
};
use orchestration::program_dispatch::{
    DispatchControl, derive_member_planning_request_id, lineage_measure,
};
use serde_json::{Value, json};
use sqlx::{PgPool, postgres::PgConnectOptions};
use uuid::Uuid;

const PROGRAM_ID: &str = "01900000-0000-7000-8000-000000000337";
const APPROVER: &str = "operator/fixture";

// ---------------------------------------------------------------------------
// Disposable store harness (the decomposition_workflow.rs convention).
// ---------------------------------------------------------------------------

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

struct DisposableStore {
    database: String,
    writer: PgPool,
    store: ArtifactStore,
}

impl DisposableStore {
    async fn create() -> Self {
        static DISAMBIGUATOR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let ordinal = DISAMBIGUATOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let database = format!(
            "mambo_dispatch_test_{}_{}_{}",
            std::process::id(),
            suffix,
            ordinal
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
        maintenance.close().await;
        let migrator = PgPool::connect_with(isolated_options(
            "MAMBO_TEST_MIGRATE_DATABASE_URL",
            &database,
        ))
        .await
        .unwrap();
        for sql in [
            include_str!("../../artifact-store/migrations/0001_artifact_store.sql"),
            include_str!("../../artifact-store/migrations/0002_operator_provenance.sql"),
            include_str!("../../evidence/migrations/0001_evidence_store.sql"),
            include_str!("../../approvals/migrations/0001_approvals.sql"),
            include_str!("../../intake/migrations/0001_intake_records.sql"),
            include_str!("../../intake/migrations/0002_declared_ticket_path.sql"),
            include_str!("../../model-gateway/migrations/0001_model_attribution.sql"),
        ] {
            sqlx::raw_sql(sql).execute(&migrator).await.unwrap();
        }
        migrator.close().await;
        let writer = PgPool::connect_with(isolated_options(
            "MAMBO_TEST_WRITER_DATABASE_URL",
            &database,
        ))
        .await
        .unwrap();
        let store = ArtifactStore::new(writer.clone());
        Self {
            database,
            writer,
            store,
        }
    }

    async fn teardown(self) {
        let Self {
            database,
            writer,
            store,
        } = self;
        drop(store);
        writer.close().await;
        let maintenance = PgPool::connect_with(isolated_options(
            "MAMBO_TEST_ADMIN_DATABASE_URL",
            "postgres",
        ))
        .await
        .unwrap();
        sqlx::raw_sql(&format!("DROP DATABASE IF EXISTS {database} WITH (FORCE)"))
            .execute(&maintenance)
            .await
            .unwrap();
        maintenance.close().await;
    }
}

// ---------------------------------------------------------------------------
// Fixture: a ratified four-member program chain.
// ---------------------------------------------------------------------------

/// B and C depend on A; D is an independent subtree. This is the ticket's
/// own AC4 shape, and the shape every ordering assertion below reads.
fn fixture_manifest(budget_usd: f64) -> ProgramDagManifest {
    let mut p0_coverage = BTreeMap::new();
    p0_coverage.insert(
        "P0: The program walks its own DAG.".to_owned(),
        vec!["FIX-337-A".to_owned()],
    );
    let ticket = |id: &str, tier: RiskTier| DagTicket {
        id: id.to_owned(),
        path: format!("tickets/{id}.md"),
        title: format!("Fixture {id}"),
        risk_tier: tier,
        budget_usd,
    };
    ProgramDagManifest {
        schema_version: PROGRAM_DAG_SCHEMA_VERSION.to_owned(),
        ticket_namespace: "FIX-337".to_owned(),
        tickets: vec![
            ticket("FIX-337-A", RiskTier::T0),
            ticket("FIX-337-B", RiskTier::T0),
            ticket("FIX-337-C", RiskTier::T0),
            ticket("FIX-337-D", RiskTier::T1),
        ],
        edges: vec![
            DagEdge {
                from: "FIX-337-B".to_owned(),
                to: "FIX-337-A".to_owned(),
            },
            DagEdge {
                from: "FIX-337-C".to_owned(),
                to: "FIX-337-A".to_owned(),
            },
        ],
        p0_coverage,
    }
}

fn program_envelope_json(envelope_budget_usd: f64) -> Value {
    json!({
        "schema_version": "program-request.v0",
        "id": PROGRAM_ID,
        "created_at": "2026-12-02T12:00:00Z",
        "type": "program",
        "requester": {"principal": "operator", "kind": "human"},
        "purpose": "Walk the ratified DAG",
        "targets": [{"repo": "fixture/repo", "ref": "HEAD", "paths": ["docs/epics/epic.md"]}],
        "outcome": "Every member ticket merged",
        "risk": {"tier": "T1", "reversibility": "reversible"},
        "authority": {"max_credential_ttl_seconds": 300},
        "budgets": {"wall_time_seconds": 3600, "cost_usd": envelope_budget_usd},
        "execution_profile": {"plane_requirements": ["linux-container"]},
        "rollout_profile": "plan-only"
    })
}

fn provenance() -> Provenance {
    Provenance {
        workflow_version: "program-prd.v1".to_owned(),
        policy_version: "policy.v1".to_owned(),
        skill_versions: None,
        context_sources: None,
        target_refs: Some(vec!["fixture/repo@HEAD".to_owned()]),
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

fn economics() -> Economics {
    Economics {
        model_cost_usd: 0.0,
        imputed_cost_usd: None,
        execution_seconds: None,
        human_review_seconds: None,
        budget_utilization: 0.0,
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

fn program_record(
    stages: Vec<ProgramStageRecord>,
    measures: Option<Vec<String>>,
) -> ProgramEvidenceEnvelope {
    ProgramEvidenceEnvelope {
        schema_version: PROGRAM_EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: Uuid::parse_str(PROGRAM_ID).unwrap(),
        provenance: provenance(),
        stages,
        compensations: None,
        checks: None,
        policy: policy_record(),
        economics: economics(),
        approvals: None,
        consumptions: None,
        decisions: None,
        release: None,
        outcome: EvidenceOutcome {
            status: OutcomeStatus::Pending,
            acceptance_basis: None,
            measures,
            escalation: None,
        },
    }
}

async fn append(pool: &PgPool, envelope: &ProgramEvidenceEnvelope) {
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(envelope).expect("envelope serializes"))
        .await
        .expect("evidence appends");
}

/// Persists a ratified program chain: the Gate P history record carrying
/// the program envelope on its intake-classify stage, and the Gate D
/// ratification record binding a `program-authority.v1` artifact built
/// from the manifest the approved tree index pins plus the publication
/// narration that lets dispatch pin members to their published tickets.
async fn ratified_program(pool: &PgPool, envelope_budget_usd: f64, member_budget_usd: f64) -> Uuid {
    let artifacts = ArtifactStore::new(pool.clone());
    let put = |value: Vec<u8>| {
        let artifacts = artifacts.clone();
        async move {
            artifacts
                .put(&value, "application/json", ArtifactProvenance::Factory)
                .await
                .expect("artifact persists")
        }
    };
    let program_ref =
        put(serde_json::to_vec(&program_envelope_json(envelope_budget_usd)).expect("serializes"))
            .await;
    let manifest = fixture_manifest(member_budget_usd);
    let manifest_ref = put(serde_json::to_vec(&manifest).expect("serializes")).await;
    let mut files = BTreeMap::new();
    files.insert(DAG_MANIFEST_PATH.to_owned(), manifest_ref);
    let index = DecompositionTreeIndex {
        schema_version: DECOMPOSITION_TREE_SCHEMA_VERSION.to_owned(),
        files,
    };
    let tree_ref = put(serde_json::to_vec(&index).expect("serializes")).await;
    let program_id = Uuid::parse_str(PROGRAM_ID).unwrap();
    let authority = ProgramAuthority::from_ratified_manifest(
        &manifest,
        program_id,
        APPROVER,
        &Uuid::now_v7().to_string(),
        &tree_ref,
    );
    let authority_ref = put(serde_json::to_vec(&authority).expect("serializes")).await;

    append(
        pool,
        &program_record(vec![intake_classify_stage(&program_ref)], None),
    )
    .await;
    let mut gate_d_measures = vec![
        authority_measure(&authority_ref),
        format!("program-publication commit {}", "a".repeat(40)),
        "program-publication branch mambo/FIX-337".to_owned(),
    ];
    gate_d_measures.extend(manifest.tickets.iter().map(|ticket| {
        format!(
            "program-publication file {} sha256:{}",
            ticket.path,
            ticket.id.to_ascii_lowercase()
        )
    }));
    append(pool, &program_record(Vec::new(), Some(gate_d_measures))).await;
    program_id
}

/// Narrates a member lineage onto the program chain exactly as the driver
/// does when it dispatches, without running the member's pipeline.
async fn narrate_lineage(pool: &PgPool, program_id: Uuid, member_id: &str, attempt: u32) -> Uuid {
    let planning_request_id = derive_member_planning_request_id(program_id, member_id, attempt);
    append(
        pool,
        &program_record(
            Vec::new(),
            Some(vec![lineage_measure(
                member_id,
                attempt,
                planning_request_id,
            )]),
        ),
    )
    .await;
    planning_request_id
}

// ---------------------------------------------------------------------------
// Tests.
// ---------------------------------------------------------------------------

/// AC2 + AC3: the first derivation on a freshly ratified program dispatches
/// the build-order root on the Gate D authority alone, with no operator
/// action between ratification and dispatch, and the submission it hands
/// the plan workflow is keyed by the derived member planning id and joined
/// back to the program by `requester.parent_request_id`.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn the_root_member_auto_dispatches_from_the_ratified_authority() {
    let harness = DisposableStore::create().await;
    let program_id = ratified_program(&harness.writer, 100.0, 5.0).await;

    let step = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("derivation succeeds");

    assert_eq!(step.state, DispatchState::Dispatch);
    assert_eq!(step.member_id.as_deref(), Some("FIX-337-A"));
    let expected = derive_member_planning_request_id(program_id, "FIX-337-A", 0);
    assert_eq!(step.planning_request_id, Some(expected));
    let submission = step.submission.expect("a dispatch carries its submission");
    assert_eq!(submission.request.request.id, expected);
    assert_eq!(
        submission.request.request.requester.parent_request_id,
        Some(program_id),
        "the member plan joins back to its program"
    );
    assert_eq!(
        submission.request.request.budgets.cost_usd, 5.0,
        "the member carries its ratified allocation"
    );
    harness.teardown().await;
}

/// AC2: a crash between narrating a dispatch and the plan workflow
/// actually starting must not produce a second lineage. The restarted
/// driver re-derives from the chain, lands on the SAME member under the
/// SAME derived planning id, and re-offers the identical submission — so
/// Restate's keyed attach converges instead of double-planning.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn a_restart_converges_on_the_same_lineage_instead_of_a_second_one() {
    let harness = DisposableStore::create().await;
    let program_id = ratified_program(&harness.writer, 100.0, 5.0).await;

    let first = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("first derivation");
    assert_eq!(first.state, DispatchState::Dispatch);

    // The process dies here; a new one derives from evidence alone.
    let second = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("derivation after a restart");

    assert_eq!(second.state, DispatchState::Await);
    assert_eq!(second.member_id, first.member_id);
    assert_eq!(second.planning_request_id, first.planning_request_id);
    let resubmission = second
        .submission
        .expect("a member narrated but never planned is re-offered under the same key");
    assert_eq!(
        resubmission.request.request.id,
        first
            .planning_request_id
            .expect("the first step dispatched")
    );

    let view = program_queue_view(&harness.writer, &harness.store, program_id)
        .await
        .expect("queue view");
    assert_eq!(
        view.statuses
            .iter()
            .filter(|(_, status)| status == "in-flight")
            .count(),
        1,
        "the restart created no second lineage: {:?}",
        view.statuses
    );
    harness.teardown().await;
}

/// AC2 + AC6: once the root member is narrated in flight, no other member
/// dispatches — not its dependents (which have no merge record to unblock
/// them) and not the independent subtree (which the serial invariant
/// holds). The step awaits instead.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn an_in_flight_member_suppresses_every_other_dispatch() {
    let harness = DisposableStore::create().await;
    let program_id = ratified_program(&harness.writer, 100.0, 5.0).await;
    let planning_request_id = narrate_lineage(&harness.writer, program_id, "FIX-337-A", 0).await;

    let step = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("derivation succeeds");

    assert_eq!(step.state, DispatchState::Await);
    assert_eq!(step.member_id.as_deref(), Some("FIX-337-A"));
    assert_eq!(step.planning_request_id, Some(planning_request_id));

    let view = program_queue_view(&harness.writer, &harness.store, program_id)
        .await
        .expect("queue view");
    assert_eq!(
        view.in_flight,
        vec![("FIX-337-A".to_owned(), planning_request_id)]
    );
    assert!(
        view.blocked.contains(&"FIX-337-B".to_owned())
            && view.blocked.contains(&"FIX-337-C".to_owned()),
        "dependents stay blocked until A carries a merge record: {:?}",
        view.blocked
    );
    assert!(
        view.ready.contains(&"FIX-337-D".to_owned()),
        "the independent subtree is ready, just not dispatched while A is live"
    );
    harness.teardown().await;
}

/// AC5: a member whose allocation would breach the epic envelope parks the
/// program with a narrated escalation BEFORE the dispatch, and no
/// submission is produced. Re-deriving converges on the same park rather
/// than growing the chain.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn an_envelope_breach_parks_before_the_offending_dispatch() {
    let harness = DisposableStore::create().await;
    // Every member allocation alone exceeds the epic envelope.
    let program_id = ratified_program(&harness.writer, 1.0, 5.0).await;

    let step = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("derivation succeeds");

    assert_eq!(step.state, DispatchState::Parked);
    assert!(step.submission.is_none(), "nothing may be dispatched");
    assert!(
        step.detail.contains("FIX-337-A") && step.detail.contains("envelope"),
        "the park names the member and the breach: {}",
        step.detail
    );
    let seq = step.evidence_seq.expect("the park is narrated");

    let repeat = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("re-derivation succeeds");
    assert_eq!(repeat.state, DispatchState::Parked);
    assert_eq!(
        repeat.evidence_seq,
        Some(seq),
        "polling a parked program must not grow its chain"
    );
    harness.teardown().await;
}

/// §2.6: pause holds the program before its next dispatch and resume
/// releases it. Both are evidence records, so the hold survives anything
/// that is holding it.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn pause_holds_the_next_dispatch_and_resume_releases_it() {
    let harness = DisposableStore::create().await;
    let program_id = ratified_program(&harness.writer, 100.0, 5.0).await;

    let (_, effective) = record_control(
        &harness.writer,
        &harness.store,
        program_id,
        DispatchControl::Pause,
    )
    .await
    .expect("pause records");
    assert!(effective, "the first pause changes the program's state");

    let paused = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("derivation succeeds");
    assert_eq!(paused.state, DispatchState::Paused);
    assert!(paused.submission.is_none());
    assert!(
        program_queue_view(&harness.writer, &harness.store, program_id)
            .await
            .expect("queue view")
            .paused
    );

    let (_, effective) = record_control(
        &harness.writer,
        &harness.store,
        program_id,
        DispatchControl::Resume,
    )
    .await
    .expect("resume records");
    assert!(effective, "the resume releases a held program");

    let resumed = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("derivation succeeds");
    assert_eq!(resumed.state, DispatchState::Dispatch);
    assert_eq!(resumed.member_id.as_deref(), Some("FIX-337-A"));
    harness.teardown().await;
}

/// An un-ratified program has no authority to dispatch from, and the
/// driver refuses by name rather than inventing one.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn an_unratified_program_refuses_to_dispatch() {
    let harness = DisposableStore::create().await;
    let artifacts = ArtifactStore::new(harness.writer.clone());
    let program_ref = artifacts
        .put(
            &serde_json::to_vec(&program_envelope_json(100.0)).expect("serializes"),
            "application/json",
            ArtifactProvenance::Factory,
        )
        .await
        .expect("artifact persists");
    append(
        &harness.writer,
        &program_record(vec![intake_classify_stage(&program_ref)], None),
    )
    .await;
    let program_id = Uuid::parse_str(PROGRAM_ID).unwrap();

    let error = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect_err("an un-ratified program cannot dispatch");
    assert!(
        error.contains("ratified"),
        "the refusal names the missing ratification: {error}"
    );
    harness.teardown().await;
}

/// Appends an escalated planning terminal onto a member's own chain, which
/// is what the per-ticket pipeline writes when a member's gate parks.
async fn escalate_member(pool: &PgPool, planning_request_id: Uuid, gate: &str) {
    let at = Utc::now();
    let envelope = contracts::EvidenceEnvelope {
        schema_version: contracts::EVIDENCE_SCHEMA_VERSION.to_owned(),
        request_id: planning_request_id,
        provenance: provenance(),
        stages: vec![contracts::StageRecord {
            stage_id: Uuid::now_v7(),
            name: contracts::StageName::HappyGate,
            kind: StageKind::Deterministic,
            verdict_kind: VerdictKind::PassFail,
            verdict: StageVerdict::Fail,
            defects: Some(vec!["fixture defect".to_owned()]),
            started_at: at,
            ended_at: at,
            attempts: 1,
            format_repairs: None,
            execution_plane: None,
            artifacts: None,
            pre_invocation_failure: None,
            model_invocations: None,
        }],
        compensations: None,
        checks: None,
        policy: policy_record(),
        economics: economics(),
        decisions: None,
        release: None,
        outcome: EvidenceOutcome {
            status: OutcomeStatus::Escalated,
            acceptance_basis: None,
            measures: None,
            escalation: Some(contracts::EscalationRecord {
                gate: gate.to_owned(),
                iterations: 1,
                defects: vec!["fixture defect".to_owned()],
            }),
        },
    };
    EvidenceStore::new(pool.clone())
        .append(&serde_json::to_vec(&envelope).expect("envelope serializes"))
        .await
        .expect("member escalation appends");
}

/// AC4: a member's escalation is contained to its own subtree. B and C
/// depend on the escalated A and stay blocked behind it; the independent
/// subtree D keeps moving, and the program does NOT park.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn an_escalated_member_contains_its_dependents_while_d_proceeds() {
    let harness = DisposableStore::create().await;
    let program_id = ratified_program(&harness.writer, 100.0, 5.0).await;
    let plan_a = narrate_lineage(&harness.writer, program_id, "FIX-337-A", 0).await;
    escalate_member(&harness.writer, plan_a, "happy-gate").await;

    let step = program_dispatch_step(&harness.writer, &harness.store, program_id)
        .await
        .expect("derivation succeeds");

    assert_eq!(
        step.state,
        DispatchState::Dispatch,
        "an escalation in one subtree must not stop an independent one"
    );
    assert_eq!(step.member_id.as_deref(), Some("FIX-337-D"));

    let view = program_queue_view(&harness.writer, &harness.store, program_id)
        .await
        .expect("queue view");
    let status = |member: &str| {
        view.statuses
            .iter()
            .find(|(id, _)| id == member)
            .map(|(_, status)| status.clone())
            .unwrap_or_default()
    };
    assert_eq!(status("FIX-337-A"), "escalated");
    assert!(
        view.blocked.contains(&"FIX-337-B".to_owned())
            && view.blocked.contains(&"FIX-337-C".to_owned()),
        "the escalated member's dependents are contained: {:?}",
        view.blocked
    );
    assert_eq!(
        view.in_flight
            .iter()
            .map(|(member, _)| member.as_str())
            .collect::<Vec<_>>(),
        vec!["FIX-337-D"],
        "the independent subtree is what moved"
    );
    harness.teardown().await;
}

fn fixture_checkpoint() -> SessionCheckpoint {
    SessionCheckpoint {
        publication_branch: "mambo/FIX-337-A/take-1".to_owned(),
        continuity_ledger_digest: "sha256:fixtureledger".to_owned(),
        clauses: vec![
            SessionClauseState {
                clause: "root-builds".to_owned(),
                state: "met".to_owned(),
            },
            SessionClauseState {
                clause: "root-tested".to_owned(),
                state: "unmet".to_owned(),
            },
        ],
    }
}

/// MAMBO-V2-05 AC2 (grant half, through the real chain): within the
/// program-ratified ceiling the engine grants and records the session
/// sub-envelope raise — an evidence record carrying the grant measure and
/// the standing-authority approval entry — WITHOUT parking, and the next
/// facts assembly reads the raise back into the member's sub-envelope.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn a_session_grant_inside_the_ceiling_records_a_raise_without_parking() {
    let harness = DisposableStore::create().await;
    let program_id = ratified_program(&harness.writer, 200.0, 5.0).await;

    let outcome = record_session_grant(
        &harness.writer,
        &harness.store,
        program_id,
        "FIX-337-A",
        25.0,
        &fixture_checkpoint(),
    )
    .await
    .expect("grant lane derives");
    let SessionGrantOutcome::Granted {
        new_sub_envelope_usd,
        ..
    } = outcome
    else {
        panic!("a raise inside the ceiling must grant, got {outcome:?}");
    };
    assert!((new_sub_envelope_usd - 30.0).abs() < f64::EPSILON);

    let records = EvidenceStore::new(harness.writer.clone())
        .get_by_request_id(&program_id.to_string())
        .await
        .expect("chain reads");
    let newest: ProgramEvidenceEnvelope =
        serde_json::from_slice(&records.last().expect("grant record").envelope)
            .expect("program-evidence shaped");
    assert_eq!(newest.outcome.status, OutcomeStatus::Accepted, "no park");
    assert!(newest.outcome.escalation.is_none(), "no park");
    let approvals = newest.approvals.expect("grant carries an approval entry");
    let grant = approvals
        .iter()
        .find(|approval| approval.gate == "session-sub-envelope")
        .expect("the standing-authority grant approval");
    assert_eq!(grant.approver, APPROVER);

    let context = assemble_program_dispatch_facts(&harness.writer, &harness.store, program_id)
        .await
        .expect("facts assemble");
    assert!(
        (context.facts.session_sub_envelope_usd("FIX-337-A") - 30.0).abs() < f64::EPSILON,
        "the recorded raise reads back into the sub-envelope"
    );
    harness.teardown().await;
}

/// MAMBO-V2-05 AC2 (ceiling half, through the real chain): a raise the
/// program-ratified ceiling cannot cover parks the session, and the park
/// record carries the publication branch, the continuity ledger, and the
/// per-clause state.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn a_ceiling_raise_parks_with_the_checkpoint_preserved() {
    let harness = DisposableStore::create().await;
    let program_id = ratified_program(&harness.writer, 200.0, 5.0).await;
    let checkpoint = fixture_checkpoint();

    let outcome = record_session_grant(
        &harness.writer,
        &harness.store,
        program_id,
        "FIX-337-A",
        500.0,
        &checkpoint,
    )
    .await
    .expect("grant lane derives");
    assert!(
        matches!(outcome, SessionGrantOutcome::ParkedAtCeiling { .. }),
        "a raise past the ceiling parks, got {outcome:?}"
    );

    let records = EvidenceStore::new(harness.writer.clone())
        .get_by_request_id(&program_id.to_string())
        .await
        .expect("chain reads");
    let newest: ProgramEvidenceEnvelope =
        serde_json::from_slice(&records.last().expect("park record").envelope)
            .expect("program-evidence shaped");
    assert_eq!(newest.outcome.status, OutcomeStatus::Escalated);
    assert!(newest.outcome.escalation.is_some(), "a park escalates");
    let measures = newest.outcome.measures.expect("park measures");
    assert!(
        measures
            .iter()
            .any(|measure| measure.contains("session-ceiling")),
        "the park names its code: {measures:?}"
    );
    let preserved = parse_session_checkpoint("FIX-337-A", &measures)
        .expect("the park record carries the checkpoint");
    assert_eq!(preserved, checkpoint);
    harness.teardown().await;
}

/// MAMBO-V2-05 AC3 (through the real chain): `amend-edge` on a parked
/// program round-trips as an operator-verb evidence record — the recorded
/// measure folds into the edges the next facts assembly derives from,
/// without touching the ratified manifest.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn amend_edge_round_trips_as_an_evidence_record_on_a_parked_program() {
    let harness = DisposableStore::create().await;
    // Envelope smaller than the first member's budget: the program parks
    // on the budget envelope, which makes it amend-edge eligible.
    let program_id = ratified_program(&harness.writer, 1.0, 5.0).await;

    let amendment = EdgeAmendment {
        action: EdgeAmendmentAction::Add,
        from: "FIX-337-D".to_owned(),
        to: "FIX-337-A".to_owned(),
    };
    let (seq, remaining) = record_amend_edge(
        &harness.writer,
        &harness.store,
        program_id,
        amendment.clone(),
    )
    .await
    .expect("amend-edge records");
    assert!(
        remaining.is_none(),
        "no feature tickets, so no seam conflict"
    );

    let records = EvidenceStore::new(harness.writer.clone())
        .get_by_request_id(&program_id.to_string())
        .await
        .expect("chain reads");
    let recorded = records
        .iter()
        .find(|record| record.seq == seq)
        .expect("the amendment's evidence record");
    let envelope: ProgramEvidenceEnvelope =
        serde_json::from_slice(&recorded.envelope).expect("program-evidence shaped");
    let measures = envelope.outcome.measures.expect("amendment measure");
    let round_tripped = measures
        .iter()
        .find_map(|measure| EdgeAmendment::parse(measure))
        .expect("the measure parses back");
    assert_eq!(round_tripped, amendment);

    let context = assemble_program_dispatch_facts(&harness.writer, &harness.store, program_id)
        .await
        .expect("facts assemble");
    assert!(
        context
            .facts
            .edges
            .iter()
            .any(|edge| edge.from == "FIX-337-D" && edge.to == "FIX-337-A"),
        "the recorded amendment folds into the derived edges"
    );
    harness.teardown().await;
}
