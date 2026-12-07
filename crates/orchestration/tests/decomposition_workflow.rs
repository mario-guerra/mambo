//! Decomposition-run integration tests (SALSA-3-35): the scripted-gateway
//! twin of `planning_workflow.rs`, driving `run_decomposition_local`
//! against a disposable PostgreSQL store. AC2 is proven byte-for-byte: the
//! emitted ticket artifacts are fetched back from CAS and re-linted with
//! the frozen rule table, and the DAG manifest is re-validated.

use artifact_store::{Artifact, ArtifactStore};
use contracts::{
    Accounting, EvidenceEnvelope, ModelInvocation, OutcomeStatus, ProgramRequestEnvelope, RiskTier,
    StageName, StageVerdict, program_dag, ticket_lint,
};
use orchestration::decomposition::{
    DECOMPOSITION_LINT_GATE, DECOMPOSITION_TREE_SCHEMA_VERSION, DecompositionRequest,
    DecompositionTreeIndex, run_decomposition_local,
};
use orchestration::workflow::TrustedRuntimeConfig;
use serde_json::json;
use sqlx::{PgPool, postgres::PgConnectOptions};
use stage_runner::{GatewayReply, InvocationFailure, testing::ScriptedGateway};
use std::{
    fs,
    path::PathBuf,
    str::FromStr,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;

fn isolated_options(environment: &str, database: &str) -> PgConnectOptions {
    let url = std::env::var(environment).expect("explicit disposable test database URL");
    PgConnectOptions::from_str(&url).unwrap().database(database)
}

/// A per-test PostgreSQL database created and dropped by the test itself,
/// following the artifact-store conformance convention. The live `factory`
/// database is never touched.
struct DisposableStore {
    database: String,
    writer: PgPool,
    store: ArtifactStore,
}
impl DisposableStore {
    async fn create() -> Self {
        // SystemTime alone is not unique across parallel tests on coarse-clock
        // hosts, so a process-wide counter disambiguates concurrent creates.
        static DISAMBIGUATOR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let ordinal = DISAMBIGUATOR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let database = format!(
            "mambo_decomposition_test_{}_{}_{}",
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
        sqlx::raw_sql(include_str!(
            "../../artifact-store/migrations/0001_artifact_store.sql"
        ))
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
        let store = ArtifactStore::new(writer.clone());
        Self {
            database,
            writer,
            store,
        }
    }

    async fn get(&self, reference: &str) -> Artifact {
        self.store
            .get(reference)
            .await
            .expect("store read")
            .unwrap_or_else(|| panic!("artifact {reference} is persisted"))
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
        sqlx::raw_sql(&format!("DROP DATABASE {database} WITH (FORCE)"))
            .execute(&maintenance)
            .await
            .unwrap();
        maintenance.close().await;
    }
}

/// Program id fixed so the derived ticket namespace is stable: the last
/// four id bytes are 0x00000311 = 785, so the namespace is `MAMBO-785`.
const PROGRAM_ID: &str = "01900000-0000-7000-8000-000000000311";
const NAMESPACE: &str = "MAMBO-785";
/// The ratified PRD's single P0 requirement line, byte-exact.
const P0_LINE: &str = "- P0: the fixture widget must exist (binary: command exits zero).";

fn ratified_prd() -> String {
    format!("# PRD: Fixture widget\n\n## Requirements\n\n{P0_LINE}\n- P1: nice-to-have polish.\n")
}

fn conforming_ticket(ordinal: u32, depends: &str) -> String {
    format!(
        "# {NAMESPACE}-{ordinal:02} — Fixture work item {ordinal}\n\n\
         **Sprint:** 9 / W9 · **Priority:** P0 · **Effort:** S · **Status:** PROPOSED\n\n\
         **Depends on:** {depends}.\n\n\
         **Spec basis:** architecture spec, Component Boundaries.\n\n\
         ## 1. Why\n\nThe epic requires it.\n\n\
         ## 2. Required change\n\nChange `crates/widget/src/lib.rs:1`.\n\n\
         ## 3. Acceptance criteria\n\n- [ ] One binary criterion.\n\n\
         ## 4. Out of scope\n\nEverything else.\n\n\
         ## 5. Permitted new dependencies\n\nNone.\n\n\
         ## 6. Live seams\n\nNone. The fixture widget stubs no external boundary.\n"
    )
}

fn conforming_manifest() -> String {
    json!({
        "schema_version": "program-dag.v0",
        "ticket_namespace": NAMESPACE,
        "tickets": [
            {
                "id": format!("{NAMESPACE}-01"),
                "path": format!("tickets/{NAMESPACE}-01.md"),
                "title": "Fixture work item 1",
                "risk_tier": "T1",
                "budget_usd": 2.0
            },
            {
                "id": format!("{NAMESPACE}-02"),
                "path": format!("tickets/{NAMESPACE}-02.md"),
                "title": "Fixture work item 2",
                "risk_tier": "T1",
                "budget_usd": 1.5
            }
        ],
        "edges": [{"from": format!("{NAMESPACE}-02"), "to": format!("{NAMESPACE}-01")}],
        "p0_coverage": {P0_LINE: [format!("{NAMESPACE}-01")]}
    })
    .to_string()
}

/// A fully conforming decomposition emission: verdict fence plus the
/// complete file-block tree (two tickets and the DAG manifest).
fn conforming_tree_output() -> String {
    format!(
        "```verdict\nREPORT\n```\n\
         ===FILE: tickets/{NAMESPACE}-01.md===\n{}===END FILE===\n\
         ===FILE: tickets/{NAMESPACE}-02.md===\n{}===END FILE===\n\
         ===FILE: program-dag.json===\n{}\n===END FILE===\n",
        conforming_ticket(1, "none"),
        conforming_ticket(2, &format!("{NAMESPACE}-01")),
        conforming_manifest()
    )
}

/// A lint-hostile emission: the first ticket drops its acceptance-criteria
/// checkbox, so the frozen rule table refuses it in-stage.
fn hostile_tree_output() -> String {
    conforming_tree_output().replace("- [ ] One binary criterion.", "No checkbox here.")
}

struct Fixture {
    checkouts: TempDir,
}
impl Fixture {
    fn new() -> Self {
        let checkouts = tempfile::tempdir().expect("checkout root");
        fs::create_dir_all(checkouts.path().join("fixture/src")).expect("source directory");
        fs::write(
            checkouts.path().join("fixture/src/lib.rs"),
            "pub fn fixture() {}\n",
        )
        .expect("source");
        fs::create_dir_all(checkouts.path().join("fixture/docs/epics")).expect("epic directory");
        fs::write(
            checkouts.path().join("fixture/docs/epics/epic.md"),
            "# Epic: fixture widget\n\nBuild the fixture widget.\n",
        )
        .expect("epic brief");
        Self { checkouts }
    }
    fn program(&self) -> ProgramRequestEnvelope {
        serde_json::from_value(json!({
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
        }))
        .expect("typed program envelope")
    }
    fn request(&self, prd_ref: &str, prior_model_spend_usd: f64) -> DecompositionRequest {
        DecompositionRequest {
            request: self.program(),
            target_refs: vec!["fixture/repo@0123456789abcdef".to_owned()],
            checkout_ref: "fixture".to_owned(),
            context_budget_bytes: 1_000_000,
            prd_ref: prd_ref.to_owned(),
            prior_model_spend_usd,
        }
    }
    fn runtime(&self) -> TrustedRuntimeConfig {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        TrustedRuntimeConfig {
            checkout_root: self.checkouts.path().to_path_buf(),
            repository_root: root.clone(),
            contract_root: root.join("contracts/stages"),
            // run_decomposition_local receives the store directly; the URL
            // field is only consumed by the serving entry point.
            artifact_database_url: std::env::var("MAMBO_TEST_WRITER_DATABASE_URL")
                .unwrap_or_default(),
        }
    }
    fn gateway(outputs: &[Result<String, InvocationFailure>]) -> ScriptedGateway {
        let mut invocations = Vec::new();
        let responses = outputs
            .iter()
            .enumerate()
            .map(|(index, output)| match output {
                Ok(output) => {
                    invocations.push(invocation(index));
                    Ok(GatewayReply {
                        output: output.clone(),
                    })
                }
                Err(error) => Err(error.clone()),
            })
            .collect();
        ScriptedGateway::new(responses).with_accounting(invocations)
    }
    async fn run(
        &self,
        store: &ArtifactStore,
        prior_model_spend_usd: f64,
        outputs: &[Result<String, InvocationFailure>],
    ) -> Result<EvidenceEnvelope, orchestration::workflow::PlanningError> {
        let prd_ref = store
            .put(
                ratified_prd().as_bytes(),
                "text/markdown",
                artifact_store::Provenance::Factory,
            )
            .await
            .expect("ratified PRD persists");
        run_decomposition_local(
            self.request(&prd_ref, prior_model_spend_usd),
            &self.runtime(),
            &mut Self::gateway(outputs),
            None,
            store,
        )
        .await
    }
}

fn invocation(index: usize) -> ModelInvocation {
    ModelInvocation {
        provider: "scripted-provider".to_owned(),
        model: format!("scripted-model-{index}"),
        input_tokens: 100,
        cached_input_tokens: Some(20),
        output_tokens: 25,
        cost_usd: Some(0.10),
        accounting: Accounting::GatewayMetered,
        imputation_method: None,
    }
}
fn ok(output: String) -> Result<String, InvocationFailure> {
    Ok(output)
}
fn verdict(value: &str) -> Result<String, InvocationFailure> {
    Ok(format!("```verdict\n{value}\n```"))
}
fn sequence(envelope: &EvidenceEnvelope) -> Vec<StageName> {
    envelope.stages.iter().map(|s| s.name).collect()
}

/// AC2: the happy path walks seed, snapshot, architecture, critique GO,
/// decomposition; terminates Pending; and every emitted ticket, fetched
/// back byte-for-byte from CAS through the tree index, passes the frozen
/// ticket linter with zero violations while the manifest passes the DAG
/// validation against the PRD's P0 lines.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn decomposition_artifacts_relint_clean_byte_for_byte() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            1.0,
            &[
                verdict("REPORT"),
                verdict("GO"),
                ok(conforming_tree_output()),
            ],
        )
        .await
        .expect("workflow");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    assert_eq!(
        sequence(&envelope),
        [
            StageName::IntakeClassify,
            StageName::ContextSnapshot,
            StageName::Architect,
            StageName::Critique,
            StageName::Tickets,
        ]
    );
    let critique = &envelope.stages[3];
    assert_eq!(critique.verdict, StageVerdict::Go);
    assert_eq!(envelope.policy.risk_tier, RiskTier::T0);

    // AC5: this run accounts its own three $0.10 invocations while the
    // utilization covers the chain's prior $1.00 under the $40 envelope.
    assert!((envelope.economics.model_cost_usd - 0.30).abs() < 1e-9);
    assert!((envelope.economics.budget_utilization - (1.30 / 40.0)).abs() < 1e-9);
    assert!(envelope.policy.exceptions.is_none());

    // Byte-for-byte: fetch the tree index, then every file, from CAS.
    let tickets_stage = envelope.stages.last().expect("tickets stage");
    let tree_ref = tickets_stage
        .artifacts
        .as_deref()
        .and_then(|refs| refs.first())
        .expect("tree index reference recorded first");
    let index: DecompositionTreeIndex =
        serde_json::from_slice(&db.get(tree_ref).await.content).expect("typed tree index");
    assert_eq!(index.schema_version, DECOMPOSITION_TREE_SCHEMA_VERSION);
    assert_eq!(index.files.len(), 3);
    let mut manifest = None;
    for (path, reference) in &index.files {
        let bytes = db.get(reference).await.content;
        if path == "program-dag.json" {
            manifest = Some(
                serde_json::from_slice::<program_dag::ProgramDagManifest>(&bytes)
                    .expect("typed manifest"),
            );
            continue;
        }
        assert!(path.starts_with("tickets/"), "unexpected tree path {path}");
        let content = String::from_utf8(bytes).expect("ticket is UTF-8");
        assert_eq!(
            ticket_lint::lint_ticket(&content),
            Vec::new(),
            "persisted ticket {path} must re-lint clean"
        );
    }
    let manifest = manifest.expect("manifest persisted in the tree");
    assert_eq!(
        program_dag::validate_dag(&manifest, 40.0, &[P0_LINE.to_owned()]),
        Vec::new(),
        "persisted manifest must re-validate clean"
    );
    // Every recorded stage artifact resolves (index first, then files).
    assert_eq!(
        tickets_stage.artifacts.as_deref().map(<[String]>::len),
        Some(4)
    );
    db.teardown().await;
}

/// AC4 (corrected path): a lint-hostile first emission is reworked inside
/// the stage and the corrected second emission lands; the single tickets
/// record aggregates both attempts and both invocations, and the terminal
/// outcome is Pending with no escalation.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn hostile_emission_is_corrected_in_stage() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            0.0,
            &[
                verdict("REPORT"),
                verdict("GO"),
                ok(hostile_tree_output()),
                ok(conforming_tree_output()),
            ],
        )
        .await
        .expect("workflow");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Pending);
    let tickets_stage = envelope.stages.last().expect("tickets stage");
    assert_eq!(tickets_stage.name, StageName::Tickets);
    assert_eq!(tickets_stage.attempts, 2);
    assert_eq!(
        tickets_stage
            .model_invocations
            .as_deref()
            .map(<[ModelInvocation]>::len),
        Some(2)
    );
    // Both invocations are attributed to this run's cost.
    assert!((envelope.economics.model_cost_usd - 0.40).abs() < 1e-9);
    db.teardown().await;
}

/// AC4 (exhaustion path): three hostile emissions exhaust the bounded
/// self-lint loop; the run escalates under the decomposition-lint gate
/// with the surviving violations and emits no tree artifact.
#[tokio::test]
#[ignore = "requires explicit disposable PostgreSQL credentials; never targets the factory database"]
async fn hostile_emissions_exhaust_and_escalate() {
    let db = DisposableStore::create().await;
    let envelope = Fixture::new()
        .run(
            &db.store,
            0.0,
            &[
                verdict("REPORT"),
                verdict("GO"),
                ok(hostile_tree_output()),
                ok(hostile_tree_output()),
                ok(hostile_tree_output()),
            ],
        )
        .await
        .expect("workflow");
    assert_eq!(envelope.outcome.status, OutcomeStatus::Escalated);
    let escalation = envelope.outcome.escalation.as_ref().expect("escalation");
    assert_eq!(escalation.gate, DECOMPOSITION_LINT_GATE);
    assert_eq!(escalation.iterations, 3);
    assert!(
        escalation
            .defects
            .iter()
            .any(|defect| defect.contains("TKT")),
        "the frozen rule id survives into the escalation defects: {:?}",
        escalation.defects
    );
    let tickets_stage = envelope.stages.last().expect("tickets stage");
    assert_eq!(tickets_stage.name, StageName::Tickets);
    assert_eq!(tickets_stage.attempts, 3);
    assert_eq!(
        tickets_stage.artifacts.as_deref().map(<[String]>::len),
        Some(0),
        "nothing refusable reaches the artifact record"
    );
    db.teardown().await;
}
